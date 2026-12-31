#[cfg(target_os = "linux")]
use super::*;

#[cfg(target_os = "linux")]
fn running_in(dir: &std::path::Path) -> Option<u32> {
    let own = std::process::id();
    let want = dir.canonicalize().ok()?;
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
        if pid == own {
            return None;
        }
        let cwd = std::fs::read_link(entry.path().join("cwd")).ok()?;
        if cwd != want {
            return None;
        }
        let command = std::fs::read(entry.path().join("cmdline")).ok()?;
        let first = command.split(|b| *b == 0).next().unwrap_or_default();
        let name = String::from_utf8_lossy(first);
        (name.contains("java") || name.contains("bedrock_server")).then_some(pid)
    })
}

#[cfg(target_os = "linux")]
pub fn adopt() -> usize {
    let mut found = 0;
    for meta in meta::list() {
        let Some(pid) = running_in(&paths::server_dir(&meta.id)) else { continue };
        let slot = Runtime::global().slot(&meta.id);
        if slot.status() != Status::Stopped {
            continue;
        }
        *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) = pid;
        slot.update(|live| {
            live.status = Status::Running;
            live.started_at = now_ms();
            live.crashed = false;
        });
        slot.line(&meta, "[Mineshire] Reeve restarted and found this server still running. Its earlier console lines are gone, and commands can’t be sent until the server is restarted.".into());
        crate::performance::record::begin(&meta);
        crate::performance::record::note(&meta.id, "ready", "");
        *slot.meter() = Meter::begin(&meta);
        monitor::watch_usage(slot.clone(), meta.id.clone(), pid);
        let (slot, id) = (slot.clone(), meta.id.clone());
        std::thread::spawn(move || {
            while std::path::Path::new(&format!("/proc/{pid}")).exists() {
                std::thread::sleep(Duration::from_secs(2));
            }
            *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) = 0;
            crate::performance::record::end(&id, false);
            slot.update(|live| {
                live.status = Status::Stopped;
                live.players.clear();
                live.started_at = 0;
            });
            crate::events::emit("server://usage", &serde_json::json!({ "id": id, "cpu": 0, "memoryBytes": 0 }));
        });
        found += 1;
    }
    found
}

#[cfg(not(target_os = "linux"))]
pub fn adopt() -> usize {
    0
}
