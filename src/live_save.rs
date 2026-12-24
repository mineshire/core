use regex::Regex;
use std::collections::HashMap;
use std::sync::{Arc, LazyLock, Mutex};
use std::time::{Duration, Instant};

use crate::runtime::{Runtime, Slot, Status};

const SAVE_WAIT: Duration = Duration::from_secs(120);

static HOLDERS: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

static SAVED: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\]:\s*Saved the (game|world)\s*$").unwrap());

pub struct Paused {
    slot: Arc<Slot>,
    server_id: String,
}

impl Paused {
    fn hold(slot: Arc<Slot>, server_id: &str) -> (Self, bool) {
        let mut holders = HOLDERS.lock().unwrap_or_else(|p| p.into_inner());
        let count = holders.entry(server_id.to_string()).or_insert(0);
        *count += 1;
        (Paused { slot, server_id: server_id.to_string() }, *count == 1)
    }
}

impl Drop for Paused {
    fn drop(&mut self) {
        let mut holders = HOLDERS.lock().unwrap_or_else(|p| p.into_inner());
        let last = match holders.get_mut(&self.server_id) {
            Some(count) if *count > 1 => {
                *count -= 1;
                false
            }
            _ => {
                holders.remove(&self.server_id);
                true
            }
        };
        if last {
            let _ = self.slot.write_line("save-on");
        }
    }
}

pub fn saved(line: &str) -> bool {
    SAVED.is_match(line)
}

pub fn pause(server_id: &str) -> Result<Option<Paused>, String> {
    let slot = Runtime::global().slot(server_id);
    match slot.status() {
        Status::Stopped => return Ok(None),
        Status::Running => {}
        _ => return Err("Wait until the server has finished starting or stopping, then back it up.".into()),
    }
    if crate::meta::read(server_id)?.edition != "java" {
        return Err("Stop a Bedrock server before backing it up.".into());
    }
    let mut cursor = slot.written();
    let (paused, first) = Paused::hold(slot.clone(), server_id);
    if first {
        slot.write_line("save-off")?;
    }
    slot.write_line("save-all flush")?;
    let deadline = Instant::now() + SAVE_WAIT;
    let mut flushed = false;
    while Instant::now() < deadline {
        let (lines, written) = slot.logs_after(cursor);
        cursor = written;
        flushed = flushed || lines.iter().any(|line| saved(line));
        match slot.status() {
            Status::Stopped => return Ok(None),
            Status::Running if flushed => return Ok(Some(paused)),
            _ => std::thread::sleep(Duration::from_millis(250)),
        }
    }
    Err("The server didn’t finish saving within two minutes, so nothing was backed up.".into())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_save_line_is_read_from_every_log_format_but_not_from_chat() {
        assert!(saved("[12:00:00 INFO]: Saved the game"));
        assert!(saved("[12:00:00] [Server thread/INFO]: Saved the game"));
        assert!(saved("[12:00:00] [Server thread/INFO] [minecraft/MinecraftServer]: Saved the game"));
        assert!(saved("[12:00:00] [Server thread/INFO]: Saved the world"));
        assert!(!saved("[12:00:00 INFO]: Saving the game (this may take a moment!)"));
        assert!(!saved("[12:00:00 INFO]: <Steve> Saved the game"));
        assert!(!saved("[12:00:00 INFO]: Automatic saving is now disabled"));
    }

    #[test]
    fn saving_comes_back_only_when_the_last_backup_is_done() {
        let slot = Runtime::global().slot("live-save-test-holders");
        let (one, first) = Paused::hold(slot.clone(), "live-save-test-holders");
        let (two, second) = Paused::hold(slot, "live-save-test-holders");
        assert!(first && !second);
        drop(one);
        assert_eq!(HOLDERS.lock().unwrap().get("live-save-test-holders"), Some(&1));
        drop(two);
        assert!(!HOLDERS.lock().unwrap().contains_key("live-save-test-holders"));
    }

    #[test]
    fn a_stopped_server_needs_no_pause() {
        assert!(pause("live-save-test-stopped").unwrap().is_none());
    }
}
