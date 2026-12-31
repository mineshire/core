use super::*;
use std::collections::HashMap;

const CHANGING: usize = usize::MAX;
const FREE_CHECK: Duration = Duration::from_secs(2);

static HELD: LazyLock<Mutex<HashMap<String, usize>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn held() -> std::sync::MutexGuard<'static, HashMap<String, usize>> {
    HELD.lock().unwrap_or_else(|p| p.into_inner())
}

#[derive(Debug)]
pub struct Reserved(String);

impl Drop for Reserved {
    fn drop(&mut self) {
        held().remove(&self.0);
    }
}

#[derive(Debug)]
pub struct Copying(String);

impl Drop for Copying {
    fn drop(&mut self) {
        let mut held = held();
        match held.get_mut(&self.0) {
            Some(count) if *count > 1 => *count -= 1,
            _ => {
                held.remove(&self.0);
            }
        }
    }
}

pub(super) fn why_held(id: &str) -> Option<&'static str> {
    held().get(id).map(|count| {
        if *count == CHANGING {
            "This server’s files are being changed right now. Start it when that is done."
        } else {
            "This server’s files are being copied right now. Start it when the backup or copy is done."
        }
    })
}

pub fn reserve(id: &str) -> Result<Reserved, String> {
    let slot = Runtime::global().slot(id);
    let live = slot.live.lock().unwrap_or_else(|p| p.into_inner());
    if live.status != Status::Stopped {
        return Err("Stop the server first.".into());
    }
    let mut held = held();
    match held.get(id) {
        Some(&CHANGING) => return Err("This server’s files are already being changed. Try again when that is done.".into()),
        Some(_) => return Err("This server’s files are being copied. Try again when the backup or copy is done.".into()),
        None => held.insert(id.to_string(), CHANGING),
    };
    Ok(Reserved(id.to_string()))
}

pub fn copying(id: &str) -> Result<Copying, String> {
    let slot = Runtime::global().slot(id);
    let live = slot.live.lock().unwrap_or_else(|p| p.into_inner());
    if live.status != Status::Stopped {
        return Err("Stop the server first.".into());
    }
    let mut held = held();
    let count = held.entry(id.to_string()).or_insert(0);
    if *count == CHANGING {
        return Err("This server’s files are being changed. Try again when that is done.".into());
    }
    *count += 1;
    Ok(Copying(id.to_string()))
}

pub fn wait_until_free(id: &str, most: Duration) {
    let deadline = Instant::now() + most;
    while (crate::cloud::busy(id) || why_held(id).is_some()) && Instant::now() < deadline {
        std::thread::sleep(FREE_CHECK);
    }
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

        let (first, second) = (copying(&id).unwrap(), copying(&id).unwrap());
        drop(first);
        assert!(reserve(&id).is_err());
        assert!(crate::rt::block_on(start(id.clone())).unwrap_err().contains("being copied"));
        let waiting = {
            let id = id.clone();
            std::thread::spawn(move || wait_until_free(&id, Duration::from_secs(30)))
        };
        std::thread::sleep(Duration::from_millis(100));
        assert!(!waiting.is_finished());
        drop(second);
        waiting.join().unwrap();
        let kept = reserve(&id).unwrap();
        assert!(copying(&id).is_err());
        drop(kept);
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
