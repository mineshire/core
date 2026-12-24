use serde::Serialize;
use std::collections::HashSet;
use std::sync::atomic::{AtomicBool, AtomicUsize};
use std::sync::{LazyLock, Mutex};

use super::*;
use crate::paths;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(super) struct Update<'a> {
    pub(super) id: u64,
    pub(super) label: &'a str,
    pub(super) host: &'a str,
    pub(super) received: u64,
    pub(super) total: u64,
    pub(super) state: &'a str,
    pub(super) error: Option<&'a str>,
    pub(super) server: Option<&'a str>,
    pub(super) unit: &'a str,
    pub(super) group: Option<u64>,
}

pub(super) fn server_of(dest: &Path) -> Option<String> {
    let inside = dest.strip_prefix(paths::servers_dir()).ok()?;
    Some(inside.components().next()?.as_os_str().to_string_lossy().into_owned())
}

pub struct Batch {
    id: u64,
    label: String,
    server: Option<String>,
    total: u64,
}

impl Batch {
    pub fn start(label: &str, dir: &Path, total: usize) -> Batch {
        let batch = Batch { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), label: label.to_string(), server: server_of(dir), total: total as u64 };
        batch.say(0, "running", None);
        batch
    }

    fn say(&self, done: u64, state: &str, error: Option<&str>) {
        report(Update { id: self.id, label: &self.label, host: "", received: done, total: self.total, state, error, server: self.server.as_deref(), unit: "files", group: None });
    }

    pub fn step(&self, done: usize) {
        self.say(done as u64, "running", None);
    }

    pub fn id(&self) -> u64 {
        self.id
    }

    pub fn end(&self, result: &Result<(), String>) {
        match result {
            Ok(()) => self.say(self.total, "done", None),
            Err(e) if e == CANCELLED => self.say(0, "cancelled", Some(e)),
            Err(e) => self.say(0, "failed", Some(e)),
        }
    }
}

pub struct Report {
    id: u64,
    label: String,
    host: String,
    server: Option<String>,
}

impl Report {
    pub fn start(label: &str, host: &str, server: Option<&str>) -> Report {
        let report = Report { id: NEXT_ID.fetch_add(1, Ordering::Relaxed), label: label.to_string(), host: host.to_string(), server: server.map(str::to_string) };
        report.say(0, 0, "running", None);
        report
    }

    fn say(&self, received: u64, total: u64, state: &str, error: Option<&str>) {
        report(Update { id: self.id, label: &self.label, host: &self.host, received, total, state, error, server: self.server.as_deref(), unit: "bytes", group: None });
    }

    pub fn progress(&self, received: u64, total: u64) {
        self.say(received, total, "running", None);
    }

    pub fn finish(&self, result: &Result<u64, String>) {
        match result {
            Ok(size) => self.say(*size, *size, "done", None),
            Err(error) => self.say(0, 0, "failed", Some(error)),
        }
    }
}

static LEAVING: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

pub const CANCELLED: &str = "The server was deleted, so this download was stopped.";

pub fn server_leaving(id: &str) {
    LEAVING.lock().unwrap_or_else(|p| p.into_inner()).insert(id.to_string());
}

pub fn server_staying(id: &str) {
    LEAVING.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
}

pub(crate) fn target_gone(dest: &Path) -> bool {
    match server_of(dest) {
        Some(id) => LEAVING.lock().unwrap_or_else(|p| p.into_inner()).contains(&id) || !paths::server_dir(&id).exists(),
        None => false,
    }
}

pub struct Counter(AtomicUsize);

pub struct Guard<'a>(&'a Counter);

impl Counter {
    pub const fn new() -> Counter {
        Counter(AtomicUsize::new(0))
    }

    pub fn enter(&self) -> Guard<'_> {
        self.0.fetch_add(1, Ordering::SeqCst);
        Guard(self)
    }

    pub fn count(&self) -> usize {
        self.0.load(Ordering::SeqCst)
    }
}

impl Drop for Guard<'_> {
    fn drop(&mut self) {
        self.0 .0.fetch_sub(1, Ordering::SeqCst);
    }
}

static ABORT: AtomicBool = AtomicBool::new(false);
static IN_FLIGHT: Counter = Counter::new();
static PROTECTED: Counter = Counter::new();

pub fn working() -> Guard<'static> {
    IN_FLIGHT.enter()
}

pub fn protected() -> Guard<'static> {
    PROTECTED.enter()
}

pub fn abort_all() {
    ABORT.store(true, Ordering::SeqCst);
}

pub(super) fn busy(counter: &Counter) -> bool {
    counter.count() > 0
}

pub fn applying() -> bool {
    busy(&PROTECTED)
}

#[cfg(test)]
pub(super) fn reset_abort() {
    ABORT.store(false, Ordering::SeqCst);
}

pub(super) fn aborted() -> bool {
    ABORT.load(Ordering::SeqCst)
}

async fn wait_until_none(counter: &Counter, limit: Duration) {
    let start = Instant::now();
    while counter.count() > 0 && start.elapsed() < limit {
        tokio::time::sleep(Duration::from_millis(50)).await;
    }
}

pub fn busy_now() -> bool {
    busy(&IN_FLIGHT) || busy(&PROTECTED)
}

pub async fn cancel_and_wait(limit: Duration) {
    abort_all();
    wait_until_none(&IN_FLIGHT, limit).await;
}

pub async fn wait_protected(limit: Duration) {
    wait_until_none(&PROTECTED, limit).await;
}

pub(super) fn partial(dest: &Path) -> std::path::PathBuf {
    let mut name = dest.file_name().unwrap_or_default().to_os_string();
    name.push(".part");
    dest.with_file_name(name)
}

pub(super) fn report(update: Update) {
    crate::events::emit("download://update", &update);
}
