use super::*;
use crate::events::ServerEvent;

const RESTART_DELAY: Duration = Duration::from_secs(5);
const CRASH_WINDOW: Duration = Duration::from_secs(600);
const MAX_CRASHES: usize = 3;
pub const LONGEST_WAIT: Duration = Duration::from_secs(3600);

fn build_command(meta: &ServerMeta, java_path: Option<std::path::PathBuf>) -> Result<(Command, bool), String> {
    let dir = paths::server_dir(&meta.id);
    let (mut command, sandboxed) = match &meta.launch {
        Launch::Java { args } => {
            let java = java_path.ok_or("Java isn’t available for this server.")?;
            let os = if cfg!(windows) { "win" } else { "unix" };
            let mut all = vec!["-Dterminal.ansi=true".to_string()];
            all.extend(crate::settings::java_extras());
            all.extend(meta.jvm_args.iter().cloned());
            all.extend(args.iter().map(|a| a.replace("{os}", os)));
            sandbox::command(&java, &all, &dir)
        }
        Launch::Native { exe } => {
            let name = if cfg!(windows) { format!("{exe}.exe") } else { exe.clone() };
            let (mut c, sandboxed) = sandbox::command(&dir.join(name), &[], &dir);
            c.env("LD_LIBRARY_PATH", &dir);
            (c, sandboxed)
        }
    };
    command
        .current_dir(&dir)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped());
    process::quiet(&mut command);
    Ok((command, sandboxed))
}

pub async fn start(id: String) -> Result<(), String> {
    let raised = crate::java_need::raise_for_addons(&id).await;
    let meta = meta::read(&id)?;
    let slot = Runtime::global().slot(&id);

    {
        let mut live = slot.live.lock().unwrap_or_else(|p| p.into_inner());
        if live.status != Status::Stopped {
            return Err("This server is already running.".into());
        }
        if crate::cloud::busy(&id) {
            return Err("This server is being backed up to the cloud. Start it when the backup is done.".into());
        }
        if let Some(reason) = reserve::why_held(&id) {
            return Err(reason.into());
        }
        if stop::closing() {
            return Err("Mineshire is closing, so no server can start now.".into());
        }
        *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) = false;
        live.status = Status::Starting;
    }
    slot.update(|live| {
        live.players.clear();
        live.crashed = false;
    });
    slot.logs.lock().unwrap_or_else(|p| p.into_inner()).clear();
    crate::events::emit("server://log-clear", &serde_json::json!({ "id": id }));
    match raised {
        Ok(Some(major)) => slot.line(&meta, format!("[Mineshire] A plugin or mod here needs a newer Java, so this server now runs on Java {major}.")),
        Err(error) => slot.line(&meta, format!("[Mineshire] Couldn’t check which Java the plugins and mods need: {error}")),
        Ok(None) => {}
    }

    match launch(&slot, &meta).await {
        Ok(()) => Ok(()),
        Err(error) => {
            slot.update(|live| {
                live.status = Status::Stopped;
                live.stop_when_empty = None;
            });
            Err(error)
        }
    }
}

fn launch_target(meta: &ServerMeta) -> Option<std::path::PathBuf> {
    let dir = paths::server_dir(&meta.id);
    match &meta.launch {
        Launch::Java { args } => {
            let mut after_jar = args.iter().skip_while(|a| a.as_str() != "-jar").skip(1);
            if let Some(jar) = after_jar.next() {
                return Some(dir.join(jar));
            }
            let os = if cfg!(windows) { "win" } else { "unix" };
            args.iter().find_map(|a| a.strip_prefix('@').map(|file| dir.join(file.replace("{os}", os))))
        }
        Launch::Native { exe } => {
            let name = if cfg!(windows) { format!("{exe}.exe") } else { exe.clone() };
            Some(dir.join(name))
        }
    }
}

#[cfg(unix)]
fn make_runnable(meta: &ServerMeta) {
    use std::os::unix::fs::PermissionsExt;
    let Some(file) = launch_target(meta).and_then(|path| paths::open_own(&path).ok()) else { return };
    let Ok(mode) = file.metadata().map(|m| m.permissions().mode()) else { return };
    if mode & 0o100 == 0 {
        let _ = file.set_permissions(std::fs::Permissions::from_mode(mode | 0o700));
    }
}

async fn launch(slot: &Arc<Slot>, meta: &ServerMeta) -> Result<(), String> {
    if let Some(target) = launch_target(meta) {
        if !target.is_file() {
            let name = target.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "server.jar".into());
            return Err(format!("{name} is missing. It may have been deleted or renamed in the Files tab. Go to Settings, Version and choose “Repair files”."));
        }
    }
    let java_path = match meta.java_major {
        Some(major) => Some(java::for_server(&meta.id, major).await?),
        None => None,
    };
    if *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) {
        return Err("The server was stopped before it started.".into());
    }
    #[cfg(unix)]
    if let Launch::Native { .. } = &meta.launch {
        make_runnable(meta);
    }
    crate::bans::before_start(&meta.id);
    let (mut command, sandboxed) = build_command(meta, java_path)?;
    let mut child = command.spawn().map_err(|e| start_error(&e, meta))?;

    let pid = if sandboxed { sandbox::inner_pid(child.id()) } else { child.id() };
    *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) = pid;
    *slot.stdin.lock().unwrap_or_else(|p| p.into_inner()) = child.stdin.take();
    slot.update(|live| live.started_at = now_ms());
    crate::performance::record::begin(meta);
    if *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) {
        process::kill(pid);
    }

    if let Some(out) = child.stdout.take() {
        spawn_reader(slot.clone(), meta.clone(), out);
    }
    if let Some(err) = child.stderr.take() {
        spawn_reader(slot.clone(), meta.clone(), err);
    }
    *slot.meter() = Meter::begin(meta);
    monitor::watch_usage(slot.clone(), meta.id.clone(), pid);

    let (slot, meta) = (slot.clone(), meta.clone());
    std::thread::spawn(move || {
        let success = child.wait().map(|s| s.success()).unwrap_or(false);
        *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) = 0;
        *slot.stdin.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let crashed = !success && !*slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner());
        crate::performance::record::end(&meta.id, crashed);
        slot.update(|live| {
            live.status = Status::Stopped;
            live.players.clear();
            live.started_at = 0;
            live.crashed = crashed;
        });
        crate::events::emit("server://usage", &serde_json::json!({ "id": meta.id, "cpu": 0, "memoryBytes": 0 }));
        let restarting = restart_after_crash(&slot, &meta, success);
        if !restarting {
            empty::disarm(&slot);
        }
        let event = if crashed { ServerEvent::Crashed { restarting } } else { ServerEvent::Stopped };
        crate::events::announce(event, &meta.id, &meta.name);
    });
    Ok(())
}

#[cfg_attr(not(unix), allow(unused_variables))]
fn start_error(error: &std::io::Error, meta: &ServerMeta) -> String {
    #[cfg(unix)]
    if error.raw_os_error() == Some(8) && matches!(meta.launch, Launch::Native { .. }) {
        return format!(
            "{} can’t run on this device: its program was made for a different kind of processor ({}). Bedrock servers need an x86 processor, so they won’t run on a Raspberry Pi or another ARM device. Delete this server and make a Java one, such as Paper.",
            meta.provider_name,
            std::env::consts::ARCH
        );
    }
    format!("Couldn’t start the server: {error}")
}

fn restart_after_crash(slot: &Arc<Slot>, meta: &ServerMeta, success: bool) -> bool {
    if success || *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) || !meta.restart_on_crash {
        return false;
    }
    let allowed = {
        let mut crashes = slot.crashes.lock().unwrap_or_else(|p| p.into_inner());
        crashes.retain(|t| t.elapsed() < CRASH_WINDOW);
        crashes.push(Instant::now());
        crashes.len() <= MAX_CRASHES
    };
    slot.line(meta, "[Mineshire] The server stopped unexpectedly.".into());
    if !allowed {
        slot.line(meta, "[Mineshire] It crashed too many times in a row, so it won’t be restarted again.".into());
        return false;
    }
    slot.line(meta, "[Mineshire] Restarting in 5 seconds…".into());
    let (id, meta) = (meta.id.clone(), meta.clone());
    let slot = slot.clone();
    std::thread::spawn(move || {
        std::thread::sleep(RESTART_DELAY);
        wait_until_free(&id, LONGEST_WAIT);
        if *slot.stop_requested.lock().unwrap_or_else(|p| p.into_inner()) {
            return;
        }
        let Err(error) = crate::rt::block_on(start(id)) else { return };
        if slot.status() == Status::Stopped {
            empty::disarm(&slot);
            slot.line(&meta, format!("[Mineshire] The server couldn’t restart. {error}"));
        }
    });
    true
}

#[cfg(test)]
mod tests {
    use super::*;

    fn meta_with(launch: serde_json::Value) -> ServerMeta {
        serde_json::from_value(serde_json::json!({
            "id": "test-x1",
            "name": "Test",
            "provider": "paper",
            "providerName": "Paper",
            "edition": "java",
            "version": "1.21.4",
            "createdAt": 0,
            "port": 25565,
            "maxPlayers": 20,
            "memoryGb": 4.0,
            "jvmArgs": [],
            "launch": launch,
            "javaMajor": 21,
            "restartOnCrash": true,
        }))
        .expect("test server")
    }

    #[test]
    fn a_failed_restart_says_why_and_switches_the_empty_stop_off() {
        let mut meta = meta_with(serde_json::json!({ "kind": "java", "args": ["nogui"] }));
        meta.id = format!("restart-gone-{}", std::process::id());
        let slot = Runtime::global().slot(&meta.id);
        slot.update(|live| live.stop_when_empty = Some(1));
        assert!(restart_after_crash(&slot, &meta, false));
        let deadline = Instant::now() + RESTART_DELAY * 3;
        while slot.live.lock().unwrap().stop_when_empty.is_some() && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(50));
        }
        assert!(slot.live.lock().unwrap().stop_when_empty.is_none());
        std::thread::sleep(Duration::from_millis(100));
        assert!(slot.logs().iter().any(|line| line.contains("couldn’t restart")));
        Runtime::global().forget(&meta.id);
    }

    #[test]
    fn launch_target_names_the_file_the_server_needs() {
        let meta = meta_with(serde_json::json!({ "kind": "java", "args": ["-jar", "server.jar", "nogui"] }));
        assert_eq!(launch_target(&meta).unwrap().file_name().unwrap(), "server.jar");

        let meta = meta_with(serde_json::json!({ "kind": "java", "args": ["@libraries/net/neoforged/neoforge/1.2.3/{os}_args.txt", "nogui"] }));
        let name = launch_target(&meta).unwrap().file_name().unwrap().to_string_lossy().into_owned();
        assert!(name.ends_with("_args.txt"), "unexpected {name}");

        let meta = meta_with(serde_json::json!({ "kind": "native", "exe": "bedrock_server" }));
        assert!(launch_target(&meta).unwrap().file_name().unwrap().to_string_lossy().starts_with("bedrock_server"));

        let meta = meta_with(serde_json::json!({ "kind": "java", "args": ["nogui"] }));
        assert!(launch_target(&meta).is_none());
    }
}
