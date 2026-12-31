use serde::Serialize;
use std::collections::{HashMap, VecDeque};
use std::io::{BufRead, BufReader, Read, Write};
use std::process::{ChildStdin, Command, Stdio};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use super::meta::{self, Launch, ServerMeta};
use super::tps::Meter;
use super::{java, monitor, paths, process};

mod adopt;
mod empty;
mod reserve;
pub mod sandbox;
mod start;
mod stop;

pub use adopt::adopt;
pub use empty::stop_when_empty;
pub use start::{start, LONGEST_WAIT};
pub use reserve::{copying, reserve, wait_until_free, Copying, Reserved};
pub use stop::{close, kill, stop, stop_all};

const MAX_LOG_LINES: usize = 3000;
const MAX_LINE: u64 = 16 * 1024;

#[derive(Serialize, Clone, Copy, PartialEq, Eq, Debug)]
#[serde(rename_all = "lowercase")]
pub enum Status {
    Stopped,
    Starting,
    Running,
    Stopping,
}

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Live {
    pub id: String,
    pub status: Status,
    pub players: Vec<String>,
    pub started_at: u64,
    pub crashed: bool,
    pub stop_when_empty: Option<u32>,
}

pub struct Slot {
    pub live: Mutex<Live>,
    pub pid: Mutex<u32>,
    stdin: Mutex<Option<ChildStdin>>,
    logs: Mutex<VecDeque<String>>,
    written: AtomicU64,
    stop_requested: Mutex<bool>,
    crashes: Mutex<Vec<Instant>>,
    tps: Mutex<Meter>,
}

#[derive(Default, Clone)]
pub struct Runtime {
    slots: Arc<Mutex<HashMap<String, Arc<Slot>>>>,
}

static GLOBAL: LazyLock<Runtime> = LazyLock::new(Runtime::default);

impl Runtime {
    pub fn global() -> Runtime {
        GLOBAL.clone()
    }

    pub fn slot(&self, id: &str) -> Arc<Slot> {
        let mut slots = self.slots.lock().unwrap_or_else(|p| p.into_inner());
        slots
            .entry(id.to_string())
            .or_insert_with(|| {
                Arc::new(Slot {
                    live: Mutex::new(Live {
                        id: id.to_string(),
                        status: Status::Stopped,
                        players: vec![],
                        started_at: 0,
                        crashed: false,
                        stop_when_empty: None,
                    }),
                    pid: Mutex::new(0),
                    stdin: Mutex::new(None),
                    logs: Mutex::new(VecDeque::new()),
                    written: AtomicU64::new(0),
                    stop_requested: Mutex::new(false),
                    crashes: Mutex::new(vec![]),
                    tps: Mutex::new(Meter::default()),
                })
            })
            .clone()
    }

    pub fn find(&self, id: &str) -> Option<Arc<Slot>> {
        self.slots.lock().unwrap_or_else(|p| p.into_inner()).get(id).cloned()
    }

    pub fn states(&self) -> Vec<Live> {
        self.slots
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .values()
            .map(|s| s.live.lock().unwrap_or_else(|p| p.into_inner()).clone())
            .collect()
    }

    pub fn forget(&self, id: &str) {
        self.slots.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
    }
}

pub fn now_ms() -> u64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map_or(0, |d| d.as_millis() as u64)
}

impl Slot {
    pub fn status(&self) -> Status {
        self.live.lock().unwrap_or_else(|p| p.into_inner()).status
    }

    pub fn update(&self, change: impl FnOnce(&mut Live)) {
        let snapshot = {
            let mut live = self.live.lock().unwrap_or_else(|p| p.into_inner());
            change(&mut live);
            live.clone()
        };
        crate::events::emit("server://state", &snapshot);
    }

    pub fn write_line(&self, text: &str) -> Result<(), String> {
        let mut guard = self.stdin.lock().unwrap_or_else(|p| p.into_inner());
        let stdin = guard.as_mut().ok_or("The server isn’t running.")?;
        let clean = text.replace(['\r', '\n'], " ");
        writeln!(stdin, "{clean}")
            .and_then(|_| stdin.flush())
            .map_err(|e| e.to_string())
    }

    pub fn written(&self) -> u64 {
        self.written.load(Ordering::Relaxed)
    }

    pub fn logs(&self) -> Vec<String> {
        self.logs.lock().unwrap_or_else(|p| p.into_inner()).iter().cloned().collect()
    }

    pub fn logs_after(&self, seen: u64) -> (Vec<String>, u64) {
        let logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        let written = self.written.load(Ordering::Relaxed);
        let fresh = written.checked_sub(seen).map_or(logs.len(), |count| logs.len().min(usize::try_from(count).unwrap_or(usize::MAX)));
        (logs.iter().skip(logs.len() - fresh).cloned().collect(), written)
    }

    fn keep(&self, line: String) {
        let mut logs = self.logs.lock().unwrap_or_else(|p| p.into_inner());
        if logs.len() >= MAX_LOG_LINES {
            logs.pop_front();
        }
        logs.push_back(line);
        self.written.fetch_add(1, Ordering::Relaxed);
    }

    pub fn measure_tps(&self) -> Option<f32> {
        let empty = {
            let live = self.live.lock().unwrap_or_else(|p| p.into_inner());
            if live.status != Status::Running {
                return None;
            }
            live.players.is_empty()
        };
        let now = Instant::now();
        let question = self.meter().due(now, empty);
        if question.is_some_and(|q| self.write_line(q).is_err()) {
            self.meter().unasked();
        }
        self.meter().value(now)
    }

    fn meter(&self) -> std::sync::MutexGuard<'_, Meter> {
        self.tps.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub fn line(self: &Arc<Self>, meta: &ServerMeta, line: String) {
        if self.meter().takes(&line, Instant::now()) {
            return;
        }
        self.keep(line.clone());
        crate::events::emit("server://log", &serde_json::json!({ "id": meta.id, "line": line }));
        monitor::react(self, meta, &line);
    }
}

fn spawn_reader(slot: Arc<Slot>, meta: ServerMeta, source: impl Read + Send + 'static) {
    std::thread::spawn(move || {
        let mut reader = BufReader::new(source);
        let mut buffer = Vec::new();
        while matches!((&mut reader).take(MAX_LINE).read_until(b'\n', &mut buffer), Ok(n) if n > 0) {
            let text = String::from_utf8_lossy(&buffer).trim_end().to_string();
            buffer.clear();
            slot.line(&meta, text);
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn write(slot: &Slot, from: usize, to: usize) {
        for number in from..=to {
            slot.keep(number.to_string());
        }
    }

    #[test]
    fn new_lines_keep_coming_after_the_buffer_is_full() {
        let slot = Runtime::default().slot("full");
        write(&slot, 1, MAX_LOG_LINES + 500);
        let (first, seen) = slot.logs_after(0);
        assert_eq!(first.len(), MAX_LOG_LINES);
        write(&slot, 1, 2);
        let (fresh, seen) = slot.logs_after(seen);
        assert_eq!(fresh, ["1", "2"]);
        assert!(slot.logs_after(seen).0.is_empty());
    }

    #[test]
    fn a_new_run_that_cleared_the_buffer_is_followed_from_its_first_line() {
        let slot = Runtime::default().slot("again");
        write(&slot, 1, 5);
        let (_, seen) = slot.logs_after(0);
        slot.logs.lock().unwrap().clear();
        write(&slot, 6, 7);
        assert_eq!(slot.logs_after(seen).0, ["6", "7"]);
    }

    #[test]
    fn a_count_from_before_a_restart_of_reeve_shows_everything_kept() {
        let slot = Runtime::default().slot("restarted");
        write(&slot, 1, 3);
        assert_eq!(slot.logs_after(900).0, ["1", "2", "3"]);
    }
}
