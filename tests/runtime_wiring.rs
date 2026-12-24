#![cfg(unix)]

use mineshire_core::events::{self, Announcer, Emitter, ServerEvent};
use mineshire_core::runtime::{self, Runtime, Status};
use mineshire_core::{meta, paths};
use std::os::unix::fs::PermissionsExt;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Clone, Default)]
struct Seen {
    events: Arc<Mutex<Vec<(String, serde_json::Value)>>>,
    announced: Arc<Mutex<Vec<(ServerEvent, String)>>>,
}

impl Emitter for Seen {
    fn emit(&self, event: &str, payload: serde_json::Value) {
        self.events.lock().unwrap().push((event.to_string(), payload));
    }
}

impl Announcer for Seen {
    fn announce(&self, event: ServerEvent, _id: &str, name: &str) {
        self.announced.lock().unwrap().push((event, name.to_string()));
    }
}

fn wait_for(what: &str, mut done: impl FnMut() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while Instant::now() < deadline {
        if done() {
            return;
        }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("timed out waiting for {what}");
}

fn fake_server(id: &str, script: &str) {
    let dir = paths::server_dir(id);
    std::fs::create_dir_all(&dir).unwrap();
    let exe = dir.join("fake");
    std::fs::write(&exe, script).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    let record: meta::ServerMeta = serde_json::from_value(serde_json::json!({
        "id": id, "name": "Wiring", "provider": "paper", "providerName": "Paper", "edition": "java",
        "version": "1.21.4", "createdAt": 0, "port": 25565, "maxPlayers": 20, "memoryGb": 1.0,
        "jvmArgs": [], "launch": { "kind": "native", "exe": "fake" }, "javaMajor": null, "restartOnCrash": false
    }))
    .unwrap();
    meta::write(&record).unwrap();
}

#[test]
fn a_server_starts_reports_and_stops_without_a_window() {
    let data = std::env::temp_dir().join(format!("mineshire-wiring-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("XDG_DATA_HOME", &data);

    let seen = Seen::default();
    events::init(seen.clone());
    events::init_announcer(seen.clone());

    fake_server(
        "wiring-ok",
        "#!/bin/sh\necho 'Done (1.0s)! For help, type \"help\"'\nwhile read line; do echo \"got $line\"; [ \"$line\" = stop ] && exit 0; done\n",
    );
    fake_server("wiring-crash", "#!/bin/sh\necho hello\nexit 3\n");

    let slot = Runtime::global().slot("wiring-ok");
    mineshire_core::rt::block_on(runtime::start("wiring-ok".into())).unwrap();
    wait_for("running", || slot.status() == Status::Running);
    assert!(slot.logs().iter().any(|l| l.contains("Done (")));

    slot.write_line("list").unwrap();
    wait_for("console answer", || slot.logs().iter().any(|l| l == "got list"));

    runtime::stop("wiring-ok").unwrap();
    wait_for("stopped", || slot.status() == Status::Stopped);

    let crashing = Runtime::global().slot("wiring-crash");
    mineshire_core::rt::block_on(runtime::start("wiring-crash".into())).unwrap();
    wait_for("crash noticed", || crashing.live.lock().unwrap().crashed);

    wait_for("announcements", || seen.announced.lock().unwrap().len() >= 3);
    let announced = seen.announced.lock().unwrap().clone();
    assert!(announced.contains(&(ServerEvent::Ready, "Wiring".into())));
    assert!(announced.contains(&(ServerEvent::Stopped, "Wiring".into())));
    assert!(announced.contains(&(ServerEvent::Crashed { restarting: false }, "Wiring".into())));

    let events = seen.events.lock().unwrap();
    let names: Vec<&str> = events.iter().map(|(n, _)| n.as_str()).collect();
    assert!(names.contains(&"server://state"));
    assert!(names.contains(&"server://log"));
    assert!(names.contains(&"server://usage"));
    assert!(events.iter().any(|(n, p)| n == "server://state" && p["status"] == "running"));

    std::fs::remove_dir_all(&data).ok();
}
