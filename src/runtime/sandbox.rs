use crate::paths;
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::sync::Mutex;
use std::time::{Duration, Instant};

enum State {
    On(PathBuf),
    Off(String),
}

static STATE: Mutex<Option<State>> = Mutex::new(None);

const PROGRAMS: [&str; 3] = ["/usr/bin/bwrap", "/bin/bwrap", "/usr/local/bin/bwrap"];
const HIDDEN_RUNTIME: [&str; 1] = ["/run/mineshire-reeve"];

fn find() -> Option<PathBuf> {
    PROGRAMS.iter().map(PathBuf::from).find(|p| p.is_file())
}

fn base(hide: &[PathBuf]) -> Vec<String> {
    let mut args: Vec<String> = ["--unshare-all", "--share-net", "--as-pid-1", "--new-session", "--ro-bind", "/", "/", "--dev", "/dev", "--proc", "/proc", "--tmpfs", "/tmp"]
        .map(String::from)
        .to_vec();
    let mut hidden: Vec<&PathBuf> = hide.iter().filter(|p| p.is_dir() && p.as_os_str() != "/").collect();
    hidden.sort_by_key(|p| p.components().count());
    for path in hidden {
        args.extend(["--tmpfs".into(), path.to_string_lossy().into_owned()]);
    }
    args
}

fn hidden_paths() -> Vec<PathBuf> {
    let mut list = vec![paths::root()];
    if let Some(home) = std::env::var_os("HOME").map(PathBuf::from) {
        list.push(home);
    }
    list.extend(HIDDEN_RUNTIME.iter().map(PathBuf::from));
    list
}

fn arguments(dir: &Path) -> Vec<String> {
    let mut args = base(&hidden_paths());
    let java = paths::root().join("java");
    if java.is_dir() {
        args.extend(["--ro-bind".into(), java.to_string_lossy().into_owned(), java.to_string_lossy().into_owned()]);
    }
    let dir = dir.to_string_lossy().into_owned();
    args.extend(["--bind".into(), dir.clone(), dir.clone(), "--chdir".into(), dir]);
    args
}

fn probe(program: &Path) -> Result<(), String> {
    let output = Command::new(program)
        .args(base(&hidden_paths()))
        .args(["--", "true"])
        .stdin(Stdio::null())
        .output()
        .map_err(|e| format!("bubblewrap couldn’t be run: {e}"))?;
    if output.status.success() {
        return Ok(());
    }
    let said = String::from_utf8_lossy(&output.stderr).lines().next().unwrap_or_default().trim().to_string();
    let hint = if said.contains("uid map") || said.contains("Operation not permitted") || said.contains("Permission denied") {
        " This system blocks unprivileged sandboxes. Run the install command again, which allows it for bubblewrap."
    } else {
        ""
    };
    Err(format!("bubblewrap can’t make a sandbox here ({said}).{hint}"))
}

pub fn enable(wanted: bool) {
    let next = if !wanted {
        State::Off("Turned off on this machine with: reeve sandbox off".into())
    } else {
        match find() {
            None => State::Off("bubblewrap isn’t installed. Run the install command again, or install the package bubblewrap.".into()),
            Some(program) => match probe(&program) {
                Ok(()) => State::On(program),
                Err(reason) => State::Off(reason),
            },
        }
    };
    *STATE.lock().unwrap_or_else(|p| p.into_inner()) = Some(next);
}

pub fn state() -> Value {
    match STATE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        Some(State::On(_)) => json!({ "on": true }),
        Some(State::Off(reason)) => json!({ "on": false, "reason": reason }),
        None => Value::Null,
    }
}

fn program() -> Option<PathBuf> {
    match STATE.lock().unwrap_or_else(|p| p.into_inner()).as_ref() {
        Some(State::On(program)) => Some(program.clone()),
        _ => None,
    }
}

pub(super) fn command(program_path: &Path, args: &[String], dir: &Path) -> (Command, bool) {
    match program() {
        Some(bwrap) => {
            let mut command = Command::new(bwrap);
            command.args(arguments(dir)).arg("--").arg(program_path).args(args);
            (command, true)
        }
        None => {
            let mut command = Command::new(program_path);
            command.args(args);
            (command, false)
        }
    }
}

pub(super) fn inner_pid(outer: u32) -> u32 {
    let deadline = Instant::now() + Duration::from_secs(3);
    while Instant::now() < deadline {
        if let Some(pid) = child_of(outer) {
            return pid;
        }
        if !Path::new(&format!("/proc/{outer}")).exists() {
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    outer
}

fn child_of(outer: u32) -> Option<u32> {
    let listed = std::fs::read_to_string(format!("/proc/{outer}/task/{outer}/children")).ok();
    if let Some(pid) = listed.and_then(|text| text.split_whitespace().next().and_then(|p| p.parse().ok())) {
        return Some(pid);
    }
    std::fs::read_dir("/proc").ok()?.flatten().find_map(|entry| {
        let pid: u32 = entry.file_name().to_str()?.parse().ok()?;
        let stat = std::fs::read_to_string(entry.path().join("stat")).ok()?;
        let parent: u32 = stat.rsplit_once(')')?.1.split_whitespace().nth(1)?.parse().ok()?;
        (parent == outer).then_some(pid)
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_server_folder_is_the_only_place_it_can_write() {
        let dir = PathBuf::from("/srv/data/.mineshire/servers/paper-ab12");
        let args = arguments(&dir);
        let joined = args.join(" ");
        assert!(joined.starts_with("--unshare-all --share-net --as-pid-1"));
        assert!(joined.contains("--ro-bind / /"));
        assert!(joined.ends_with("--bind /srv/data/.mineshire/servers/paper-ab12 /srv/data/.mineshire/servers/paper-ab12 --chdir /srv/data/.mineshire/servers/paper-ab12"));
        assert_eq!(args.iter().filter(|a| *a == "--bind").count(), 1);
    }

    #[test]
    fn hidden_folders_are_covered_parents_first() {
        let root = std::env::temp_dir().join(format!("sandbox-test-{}", std::process::id()));
        let inner = root.join("inner");
        std::fs::create_dir_all(&inner).unwrap();
        let args = base(&[inner.clone(), root.clone(), PathBuf::from("/does/not/exist")]);
        let at = |p: &PathBuf| args.iter().position(|a| a == &p.to_string_lossy().into_owned()).unwrap();
        assert!(at(&root) < at(&inner));
        assert!(!args.iter().any(|a| a == "/does/not/exist"));
        std::fs::remove_dir_all(root).unwrap();
    }

    #[test]
    fn without_a_sandbox_the_program_runs_as_before() {
        let (command, sandboxed) = command(Path::new("/usr/bin/java"), &["-jar".into(), "server.jar".into()], Path::new("/tmp"));
        assert!(!sandboxed);
        assert_eq!(command.get_program(), "/usr/bin/java");
    }

    #[test]
    #[ignore]
    fn a_sandboxed_server_sees_only_its_own_folder_and_can_be_killed() {
        use crate::runtime::{Runtime, Status};
        use std::os::unix::fs::PermissionsExt;
        let id = "sandbox-e2e1";
        let dir = paths::server_dir(id);
        std::fs::create_dir_all(&dir).unwrap();
        std::fs::create_dir_all(paths::server_dir("other-e2e1")).unwrap();
        std::fs::write(paths::root().join("reeve.json"), "secret-token").unwrap();
        let script = dir.join("run.sh");
        std::fs::write(&script, "#!/bin/sh\necho started as $$\nls ..\ncat ../../reeve.json 2>&1\ntouch /usr/escape 2>&1\ntouch inside.txt && echo wrote inside\nsleep 60\n").unwrap();
        std::fs::set_permissions(&script, std::fs::Permissions::from_mode(0o755)).unwrap();
        let meta: crate::meta::ServerMeta = serde_json::from_value(serde_json::json!({
            "id": id, "name": "E2E", "provider": "bedrock", "providerName": "Bedrock", "edition": "bedrock", "version": "1",
            "createdAt": 0, "port": 19132, "maxPlayers": 1, "memoryGb": 1.0, "jvmArgs": [],
            "launch": { "kind": "native", "exe": "run.sh" }, "restartOnCrash": false,
        }))
        .unwrap();
        crate::meta::write(&meta).unwrap();
        enable(true);
        assert_eq!(state()["on"], true, "{}", state());
        crate::rt::block_on(crate::runtime::start(id.into())).unwrap();
        let slot = Runtime::global().slot(id);
        let pid = *slot.pid.lock().unwrap();
        std::thread::sleep(Duration::from_millis(800));
        let logs = slot.logs().join("\n");
        println!("{logs}");
        assert!(logs.contains("started as 1"), "{logs}");
        assert!(!logs.contains("other-e2e1"), "{logs}");
        assert!(!logs.contains("secret-token"), "{logs}");
        assert!(logs.contains("wrote inside"), "{logs}");
        assert!(!Path::new("/usr/escape").exists());
        assert!(dir.join("inside.txt").exists());
        let cmdline = std::fs::read_to_string(format!("/proc/{pid}/cmdline")).unwrap();
        assert!(cmdline.contains("run.sh") && !cmdline.contains("bwrap"), "{cmdline}");
        crate::runtime::kill(id).unwrap();
        let deadline = Instant::now() + Duration::from_secs(5);
        while slot.status() != Status::Stopped && Instant::now() < deadline {
            std::thread::sleep(Duration::from_millis(100));
        }
        assert_eq!(slot.status(), Status::Stopped);
        assert!(!Path::new(&format!("/proc/{pid}")).exists());
    }
}
