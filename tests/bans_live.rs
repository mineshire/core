#![cfg(unix)]

use mineshire_core::runtime::{self, Runtime, Status};
use mineshire_core::{bans, meta, paths};
use std::time::{Duration, Instant};

fn wait(what: &str, seconds: u64, done: impl Fn() -> bool) {
    let deadline = Instant::now() + Duration::from_secs(seconds);
    while !done() {
        assert!(Instant::now() < deadline, "{what}: {:?}", Runtime::global().slot("bans-live").logs());
        std::thread::sleep(Duration::from_millis(100));
    }
}

#[test]
#[ignore = "needs a server folder: BANS_SERVER, BANS_JAVA"]
fn a_real_server_bans_for_a_while_and_lets_the_player_back_in() {
    let var = |name: &str| std::env::var(name).unwrap();
    let data = std::env::temp_dir().join(format!("mineshire-bans-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("XDG_DATA_HOME", &data);

    let id = "bans-live";
    let dir = paths::server_dir(id);
    std::fs::create_dir_all(dir.parent().unwrap()).unwrap();
    assert!(std::process::Command::new("cp").arg("-r").arg(var("BANS_SERVER")).arg(&dir).status().unwrap().success());
    let exe = dir.join("run-live");
    std::fs::write(&exe, format!("#!/bin/sh\nexec {} -Xmx1G -jar server.jar nogui\n", var("BANS_JAVA"))).unwrap();
    std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let record: meta::ServerMeta = serde_json::from_value(serde_json::json!({
        "id": id, "name": "Live", "provider": "vanilla", "providerName": "Vanilla", "edition": "java",
        "version": "26.3", "createdAt": 0, "port": 25999, "maxPlayers": 20, "memoryGb": 1.0,
        "jvmArgs": [], "launch": { "kind": "native", "exe": "run-live" }, "javaMajor": null, "restartOnCrash": false
    }))
    .unwrap();
    meta::write(&record).unwrap();

    let slot = Runtime::global().slot(id);
    let start = || {
        mineshire_core::rt::block_on(runtime::start(id.into())).unwrap();
        wait("start", 90, || slot.status() == Status::Running);
    };
    let file = || std::fs::read_to_string(dir.join("banned-players.json")).unwrap();
    let ends = |name: &str| bans::list(id).unwrap().iter().find(|b| b.name == name).map(|b| b.until);

    let after = |minutes: i64| (runtime::now_ms() / 1000) as i64 + minutes * 60;

    start();
    bans::ban_for(id, "Notch", "Griefing", after(1)).unwrap();
    bans::ban_for(id, "jeb_", "Cheating", after(60)).unwrap();
    assert!(file().contains("Notch") && file().contains("jeb_"));
    assert!(bans::ban_for(id, "no-such-player-name", "Cheating", after(60)).is_err());

    runtime::stop(id).unwrap();
    wait("stop", 40, || slot.status() == Status::Stopped);
    start();
    println!("after a restart: {}", file());
    assert!(!file().contains("\"forever\""));

    let over = ends("Notch").unwrap_or(0);
    wait("the end of the ban", 70, || runtime::now_ms() / 1000 > over as u64);
    bans::lift_ended();
    wait("unban", 5, || !file().contains("Notch"));
    assert!(ends("Notch").is_none() && ends("jeb_").is_some());

    let first = ends("jeb_").unwrap();
    bans::ban_for(id, "jeb_", "Cheating again", after(1440)).unwrap();
    assert!(ends("jeb_").unwrap() > first + 80_000);
    slot.write_line("pardon jeb_").unwrap();
    wait("unban by hand", 5, || !file().contains("jeb_"));
    assert!(ends("jeb_").is_none());
    println!("{:#?}", slot.logs().iter().filter(|l| l.contains("anned")).collect::<Vec<_>>());

    runtime::stop(id).unwrap();
    wait("stop", 40, || slot.status() == Status::Stopped);
    std::fs::remove_dir_all(&data).ok();
}
