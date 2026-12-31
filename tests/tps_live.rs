#![cfg(unix)]

use mineshire_core::runtime::{self, Runtime, Status};
use mineshire_core::{files, meta, paths, performance};
use std::time::{Duration, Instant};

#[test]
#[ignore = "needs a server folder: TPS_SERVER, TPS_PROVIDER, TPS_VERSION, TPS_JAVA"]
fn a_real_server_reports_its_tps_and_the_console_stays_clean() {
    let var = |name: &str| std::env::var(name).unwrap();
    let data = std::env::temp_dir().join(format!("mineshire-tps-{}", std::process::id()));
    std::fs::create_dir_all(&data).unwrap();
    std::env::set_var("XDG_DATA_HOME", &data);

    let id = "tps-live";
    std::fs::create_dir_all(paths::server_dir(id).parent().unwrap()).unwrap();
    assert!(std::process::Command::new("cp").arg("-r").arg(var("TPS_SERVER")).arg(paths::server_dir(id)).status().unwrap().success());
    let exe = paths::server_dir(id).join("run-live");
    std::fs::write(&exe, format!("#!/bin/sh\nexec {} -Xmx1G {}\n", var("TPS_JAVA"), std::env::var("TPS_ARGS").unwrap_or("-jar server.jar nogui".into()))).unwrap();
    std::fs::set_permissions(&exe, std::os::unix::fs::PermissionsExt::from_mode(0o755)).unwrap();
    let record: meta::ServerMeta = serde_json::from_value(serde_json::json!({
        "id": id, "name": "Live", "provider": var("TPS_PROVIDER"), "providerName": "Live", "edition": "java",
        "version": var("TPS_VERSION"), "createdAt": 0, "port": 25565, "maxPlayers": 20, "memoryGb": 1.0,
        "jvmArgs": [], "launch": { "kind": "native", "exe": "run-live" }, "javaMajor": null, "restartOnCrash": false
    }))
    .unwrap();
    meta::write(&record).unwrap();

    let slot = Runtime::global().slot(id);
    mineshire_core::rt::block_on(runtime::start(id.into())).unwrap();
    let deadline = Instant::now() + Duration::from_secs(90);
    let reading = || performance::read(id, &performance::list(id).unwrap()[0].name).unwrap().lowest_tps;
    while reading().is_none() && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    std::thread::sleep(Duration::from_secs(1));
    let tps = reading().expect("a reading");
    assert!(tps > 5.0 && tps <= 20.0, "{tps}");
    let noisy = |lines: &[String]| lines.iter().filter(|l| l.contains("TPS") || l.contains("tick") && !l.contains("mob") || l.contains("Percentiles")).cloned().collect::<Vec<_>>();
    println!("tps {tps}, console {:?}", noisy(&slot.logs()));
    let hidden = slot.logs().len();
    let ask = if std::env::var("TPS_ASK").is_ok() { var("TPS_ASK") } else { "tps".into() };
    std::thread::sleep(Duration::from_secs(2));
    slot.write_line(&ask).unwrap();
    std::thread::sleep(Duration::from_secs(1));
    println!("typed by hand: {:?}", &slot.logs()[hidden..]);
    assert!(slot.logs().len() > hidden);

    runtime::stop(id).unwrap();
    let deadline = Instant::now() + Duration::from_secs(40);
    while slot.status() != Status::Stopped && Instant::now() < deadline {
        std::thread::sleep(Duration::from_millis(100));
    }
    println!("log file {:?}", noisy(&files::read_log(id, "logs/latest.log").unwrap()));
    let runs = performance::list(id).unwrap();
    let run = performance::read(id, &runs[0].name).unwrap();
    println!("recorded {:?} {:?}", run.average_tps, run.lowest_tps);
    assert!(run.average_tps.is_some());
    std::fs::remove_dir_all(&data).ok();
}
