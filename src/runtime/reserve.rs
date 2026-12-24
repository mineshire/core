use super::*;
use std::collections::HashSet;

static HELD: LazyLock<Mutex<HashSet<String>>> = LazyLock::new(|| Mutex::new(HashSet::new()));

#[derive(Debug)]
pub struct Reserved(String);

impl Drop for Reserved {
    fn drop(&mut self) {
        HELD.lock().unwrap_or_else(|p| p.into_inner()).remove(&self.0);
    }
}

pub(super) fn reserved(id: &str) -> bool {
    HELD.lock().unwrap_or_else(|p| p.into_inner()).contains(id)
}

pub fn reserve(id: &str) -> Result<Reserved, String> {
    let slot = Runtime::global().slot(id);
    let live = slot.live.lock().unwrap_or_else(|p| p.into_inner());
    if live.status != Status::Stopped {
        return Err("Stop the server first.".into());
    }
    if !HELD.lock().unwrap_or_else(|p| p.into_inner()).insert(id.to_string()) {
        return Err("This server’s files are already being changed. Try again when that is done.".into());
    }
    Ok(Reserved(id.to_string()))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_reserved_server_can_not_be_started_or_reserved_twice() {
        let id = format!("reserve-test-{}", std::process::id());
        let dir = paths::server_dir(&id);
        std::fs::create_dir_all(&dir).unwrap();
        let meta: ServerMeta = serde_json::from_value(serde_json::json!({
            "id": id, "name": "R", "provider": "bedrock", "providerName": "Bedrock", "edition": "bedrock", "version": "1",
            "createdAt": 0, "port": 19132, "maxPlayers": 1, "memoryGb": 1.0, "jvmArgs": [],
            "launch": { "kind": "native", "exe": "gone" }, "restartOnCrash": false,
        }))
        .unwrap();
        meta::write(&meta).unwrap();
        let kept = reserve(&id).unwrap();
        assert!(reserve(&id).is_err());
        assert!(crate::rt::block_on(start(id.clone())).unwrap_err().contains("being changed"));
        drop(kept);
        assert!(crate::rt::block_on(start(id.clone())).unwrap_err().contains("missing"));
        drop(reserve(&id).unwrap());
        std::fs::remove_dir_all(dir).unwrap();
    }

    #[test]
    fn an_endless_line_reaches_the_console_in_pieces() {
        let id = format!("long-line-test-{}", std::process::id());
        let slot = Runtime::default().slot(&id);
        let meta: ServerMeta = serde_json::from_value(serde_json::json!({
            "id": id, "name": "R", "provider": "paper", "providerName": "Paper", "edition": "java", "version": "1",
            "createdAt": 0, "port": 25565, "maxPlayers": 1, "memoryGb": 1.0, "jvmArgs": [],
            "launch": { "kind": "java", "args": ["nogui"] }, "restartOnCrash": false,
        }))
        .unwrap();
        spawn_reader(slot.clone(), meta, std::io::Cursor::new(vec![b'x'; 40_000]));
        let deadline = Instant::now() + Duration::from_secs(5);
        while slot.written() < 3 && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(10));
        }
        assert_eq!(slot.logs().iter().map(String::len).collect::<Vec<_>>(), [16_384, 16_384, 7_232]);
    }
}
