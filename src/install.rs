use base64::Engine;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::process::{Command, Output, Stdio};
use std::sync::{LazyLock, Mutex};
use crate::host::Host;

use super::meta::{self, ServerMeta};
use super::{download, java, modpack, paths, process};

#[derive(Deserialize, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Step {
    Download {
        url: String,
        file: String,
        label: String,
        #[serde(default)]
        sha1: Option<String>,
        #[serde(default)]
        sha256: Option<String>,
    },
    Unzip { file: String, label: String },
    Java {
        args: Vec<String>,
        label: String,
        #[serde(default)]
        compiler: bool,
    },
    Fetch { files: Vec<modpack::FetchFile>, label: String },
    Overrides { file: String, folders: Vec<String>, label: String },
}

impl Step {
    fn label(&self) -> &str {
        match self {
            Step::Download { label, .. }
            | Step::Unzip { label, .. }
            | Step::Java { label, .. }
            | Step::Fetch { label, .. }
            | Step::Overrides { label, .. } => label,
        }
    }
}

#[derive(Deserialize, Debug)]
pub struct FileSpec {
    pub path: String,
    pub content: String,
    #[serde(default)]
    pub base64: bool,
}

#[derive(Deserialize, Debug)]
pub struct InstallRequest {
    pub meta: ServerMeta,
    pub files: Vec<FileSpec>,
    pub steps: Vec<Step>,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub(crate) struct Progress<'a> {
    id: &'a str,
    step: usize,
    steps: usize,
    label: &'a str,
    fraction: f64,
}

pub async fn run(app: &Host, request: InstallRequest) -> Result<(), String> {
    let _busy = super::download::working();
    let id = request.meta.id.clone();
    if !paths::valid_id(&id) {
        return Err("That server id isn’t valid.".into());
    }
    let dir = paths::server_dir(&id);
    if dir.exists() {
        return Err("A server with this id already exists.".into());
    }
    fs::create_dir_all(&dir).map_err(|e| format!("Couldn’t create the server folder: {e}"))?;
    RUNNING.lock().unwrap_or_else(|p| p.into_inner()).insert(id.clone(), false);

    let result = execute(app, &request).await;
    if result.is_err() {
        let gone = dir.clone();
        let _ = crate::rt::spawn_blocking(move || paths::remove_dir(&gone)).await;
    }
    if RUNNING.lock().unwrap_or_else(|p| p.into_inner()).remove(&id) == Some(true) {
        download::server_staying(&id);
    }
    result
}

static RUNNING: LazyLock<Mutex<HashMap<String, bool>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

pub const CANCELLED: &str = "Cancelled.";

fn cancelled(id: &str) -> bool {
    RUNNING.lock().unwrap_or_else(|p| p.into_inner()).get(id) == Some(&true)
}

pub fn cancel(id: &str) -> bool {
    let mut running = RUNNING.lock().unwrap_or_else(|p| p.into_inner());
    let Some(flag) = running.get_mut(id) else { return false };
    *flag = true;
    download::server_leaving(id);
    true
}

async fn execute(app: &Host, request: &InstallRequest) -> Result<(), String> {
    let meta = &request.meta;
    let dir = paths::server_dir(&meta.id);
    let provided = apply_steps(app, &meta.id, &dir, meta.java_major, false, &request.steps).await?;
    write_files(&dir, &request.files)?;
    let mut record = meta.clone();
    record.provided_java = meta.java_major.filter(|_| provided);
    meta::write(&record)?;
    crate::items::prepare(&record.edition, &record.version);
    Ok(())
}

pub(crate) async fn apply_steps(
    app: &Host,
    id: &str,
    dir: &std::path::Path,
    java_major: Option<u32>,
    keep_provided: bool,
    steps: &[Step],
) -> Result<bool, String> {
    let total = steps.len() + usize::from(java_major.is_some());
    let tell = |n: usize, label: &str, fraction: f64| {
        let _ = app.emit(
            "install://progress",
            Progress { id, step: n, steps: total, label, fraction },
        );
    };

    let mut n = 0;
    let mut java_path = None;
    let mut provided = false;
    if let Some(major) = java_major {
        n += 1;
        let label = format!("Getting Java {major}");
        tell(n, &label, 0.0);
        let compiler = steps.iter().any(|s| matches!(s, Step::Java { compiler: true, .. }));
        let picked = java::pick(major, compiler, keep_provided, |f| tell(n, &label, f)).await?;
        provided = picked.provided;
        java_path = Some(picked.path);
    }

    for step in steps {
        if cancelled(id) {
            return Err(CANCELLED.into());
        }
        n += 1;
        tell(n, step.label(), 0.0);
        match step {
            Step::Download { url, file, label, sha1, sha256 } => {
                let dest = paths::inside(dir, file)?;
                paths::stays_inside(dir, &dest)?;
                let want = download::Checksum::from_options(sha1.as_deref(), sha256.as_deref())?;
                download::file_checked(label, url, &dest, want.as_ref(), |f| tell(n, label, f)).await?;
            }
            Step::Unzip { file, .. } => {
                let archive = paths::inside(dir, file)?;
                let (from, into) = (archive.clone(), dir.to_path_buf());
                crate::rt::spawn_blocking(move || download::unpack(&from, &into))
                    .await
                    .map_err(|e| e.to_string())??;
                let _ = fs::remove_file(archive);
            }
            Step::Java { args, label, .. } => {
                let java = java_path.clone().ok_or("This step needs Java, but the server doesn’t declare one.")?;
                run_java(java, args.clone(), dir.to_path_buf(), label, id.to_string()).await?;
            }
            Step::Fetch { files, label } => {
                modpack::fetch_all(dir, files, Some(label), |f| tell(n, label, f)).await?;
                let (into, files) = (dir.to_path_buf(), files.clone());
                crate::rt::spawn_blocking(move || modpack::drop_client_only(&into, &files))
                    .await
                    .map_err(|e| e.to_string())?;
            }
            Step::Overrides { file, folders, .. } => {
                let archive = paths::inside(dir, file)?;
                let (from, into, folders) = (archive.clone(), dir.to_path_buf(), folders.clone());
                crate::rt::spawn_blocking(move || modpack::extract_overrides(&from, &into, &folders))
                    .await
                    .map_err(|e| e.to_string())??;
                let _ = fs::remove_file(archive);
            }
        }
        tell(n, step.label(), 1.0);
    }
    Ok(provided)
}

fn write_files(dir: &std::path::Path, files: &[FileSpec]) -> Result<(), String> {
    for file in files {
        let path = paths::inside(dir, &file.path)?;
        paths::stays_inside(dir, &path)?;
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        let bytes = if file.base64 {
            base64::engine::general_purpose::STANDARD
                .decode(&file.content)
                .map_err(|e| format!("Couldn’t read {}: {e}", file.path))?
        } else {
            file.content.clone().into_bytes()
        };
        fs::write(path, bytes).map_err(|e| format!("Couldn’t write {}: {e}", file.path))?;
    }

    Ok(())
}

fn drain(pipe: Option<impl Read + Send + 'static>) -> std::thread::JoinHandle<Vec<u8>> {
    std::thread::spawn(move || {
        let mut bytes = Vec::new();
        if let Some(mut pipe) = pipe {
            let _ = pipe.read_to_end(&mut bytes);
        }
        bytes
    })
}

fn run_until_done(mut command: Command, id: &str) -> std::io::Result<Option<Output>> {
    let mut child = process::quiet(command.stdout(Stdio::piped()).stderr(Stdio::piped())).spawn()?;
    let (stdout, stderr) = (drain(child.stdout.take()), drain(child.stderr.take()));
    let status = loop {
        if let Some(status) = child.try_wait()? {
            break status;
        }
        if cancelled(id) {
            process::kill_tree(child.id());
            let _ = child.wait();
            return Ok(None);
        }
        std::thread::sleep(std::time::Duration::from_millis(200));
    };
    Ok(Some(Output { status, stdout: stdout.join().unwrap_or_default(), stderr: stderr.join().unwrap_or_default() }))
}

pub(crate) async fn run_java(java: std::path::PathBuf, args: Vec<String>, dir: std::path::PathBuf, label: &str, id: String) -> Result<(), String> {
    let output = crate::rt::spawn_blocking(move || {
        let home = dir.join(".installer-home");
        let _ = paths::remove_dir(&home);
        let (mut command, sandboxed) = super::runtime::sandbox::command(&java, &args, &dir);
        command.current_dir(&dir);
        if sandboxed {
            command.env("JAVA_TOOL_OPTIONS", format!("-Duser.home={}", home.display()));
        }
        let output = run_until_done(command, &id);
        let _ = paths::remove_dir(&home);
        output
    })
    .await
    .map_err(|e| e.to_string())?
    .map_err(|e| format!("Couldn’t run Java: {e}"))?;
    let Some(output) = output else { return Err(CANCELLED.into()) };

    if output.status.success() {
        return Ok(());
    }
    let text = String::from_utf8_lossy(&[output.stderr, output.stdout].concat()).to_string();
    Err(format!("“{label}” failed.\n{}", failure_excerpt(&text)))
}

const MAVEN_HINTS: [&str; 6] = ["To see the full stack trace", "Re-run Maven", "For more information", "please read the following", "[Help ", "cwiki.apache.org"];

fn failure_excerpt(text: &str) -> String {
    let causes: Vec<&str> = text
        .lines()
        .filter(|l| l.starts_with("[ERROR]") && !l.trim_start_matches("[ERROR]").trim().is_empty())
        .filter(|l| !MAVEN_HINTS.iter().any(|h| l.contains(h)))
        .take(4)
        .collect();
    if !causes.is_empty() {
        return causes.join("\n");
    }
    let tail: Vec<&str> = text.lines().rev().take(6).collect::<Vec<_>>().into_iter().rev().collect();
    tail.join("\n")
}

#[cfg(test)]
mod excerpt_tests {
    use super::failure_excerpt;

    #[test]
    fn maven_cause_comes_before_its_closing_hints() {
        let text = "[INFO] Building spigot-api\n[ERROR] COMPILATION ERROR : \n[ERROR] No compiler is provided in this environment. Perhaps you are running on a JRE rather than a JDK?\n[ERROR] \n[ERROR] To see the full stack trace of the errors, re-run Maven with the -e switch.\n[ERROR] Re-run Maven using the -X switch to enable full debug logging.\n[ERROR] [Help 1] http://cwiki.apache.org/confluence/display/MAVEN/MojoFailureException";
        let got = failure_excerpt(text);
        assert!(got.contains("No compiler is provided"));
        assert!(!got.contains("Re-run Maven"));
    }

    #[test]
    fn other_installers_are_read_from_the_tail() {
        let text = "one\ntwo\nthree\nfour\nfive\nsix\nseven\neight";
        assert_eq!(failure_excerpt(text), "three\nfour\nfive\nsix\nseven\neight");
    }
}

#[cfg(all(test, target_os = "linux"))]
mod sandbox_tests {
    use super::*;
    use std::os::unix::fs::PermissionsExt;

    #[test]
    #[ignore]
    fn an_installer_changes_only_the_server_folder() {
        let dir = paths::server_dir("installer-e2e1");
        fs::create_dir_all(&dir).unwrap();
        let outside = paths::root().join("reeve.json");
        fs::write(&outside, "secret-token").unwrap();
        let program = dir.join("fake-java.sh");
        fs::write(&program, "#!/bin/sh\ncat ../../reeve.json > seen.txt 2>/dev/null\necho x > ../../reeve.json\necho \"$JAVA_TOOL_OPTIONS\" > options.txt\nexit 0\n").unwrap();
        fs::set_permissions(&program, fs::Permissions::from_mode(0o755)).unwrap();
        crate::runtime::sandbox::enable(true);
        assert_eq!(crate::runtime::sandbox::state()["on"], true, "{}", crate::runtime::sandbox::state());
        crate::rt::block_on(run_java(program, Vec::new(), dir.clone(), "Test", "installer-e2e1".into())).unwrap();
        assert_eq!(fs::read_to_string(&outside).unwrap(), "secret-token");
        assert_eq!(fs::read_to_string(dir.join("seen.txt")).unwrap(), "");
        assert!(fs::read_to_string(dir.join("options.txt")).unwrap().contains(".installer-home"));
        fs::remove_dir_all(dir).unwrap();
    }
}

#[cfg(all(test, windows))]
mod cancel_tests {
    use super::*;

    #[test]
    fn a_cancelled_install_kills_its_program_and_returns_nothing() {
        RUNNING.lock().unwrap().insert("cancel-test".into(), false);
        let flagger = std::thread::spawn(|| {
            std::thread::sleep(std::time::Duration::from_millis(600));
            cancel("cancel-test");
        });
        let mut command = Command::new("ping");
        command.args(["-n", "30", "127.0.0.1"]);
        let started = std::time::Instant::now();
        let output = run_until_done(command, "cancel-test").unwrap();
        flagger.join().unwrap();
        RUNNING.lock().unwrap().remove("cancel-test");
        download::server_staying("cancel-test");
        assert!(output.is_none());
        assert!(started.elapsed() < std::time::Duration::from_secs(10));
    }

    #[test]
    fn cancelling_an_install_that_is_not_running_does_nothing() {
        assert!(!cancel("nothing-running-here"));
    }
}
