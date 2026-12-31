mod loaders;
mod plans;
mod version;

use std::collections::HashMap;
use std::sync::{LazyLock, Mutex};

use serde::Serialize;
use serde_json::{json, Value};

use crate::host::Host;
use crate::install::{self, InstallRequest};
use crate::meta::{self, Launch, PendingSetup, ServerMeta};
use crate::runtime::now_ms;
use crate::{paths, system};

pub use plans::SOFTWARE;

#[derive(Serialize, Clone)]
pub struct Job {
    pub state: &'static str,
    pub message: String,
}

static JOBS: LazyLock<Mutex<HashMap<String, Job>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn set_job(id: &str, state: &'static str, message: String) {
    JOBS.lock().unwrap_or_else(|e| e.into_inner()).insert(id.to_string(), Job { state, message });
}

pub fn status(id: &str) -> Result<Job, String> {
    if let Some(job) = JOBS.lock().unwrap_or_else(|e| e.into_inner()).get(id) {
        return Ok(job.clone());
    }
    meta::read(id).map(|_| Job { state: "ready", message: "The server is installed.".into() })
}

pub struct NewServer {
    pub name: String,
    pub software: String,
    pub version: Option<String>,
    pub port: Option<u16>,
    pub memory_gb: Option<f64>,
    pub max_players: Option<u32>,
    pub motd: Option<String>,
}

fn record_job(id: &str) {
    set_job(id, "installing", "Mineshire is downloading and setting the server up.".into());
}

fn slug(name: &str) -> String {
    let mut out = String::new();
    for c in name.to_lowercase().chars() {
        if c.is_ascii_alphanumeric() {
            out.push(c);
        } else if !out.ends_with('-') {
            out.push('-');
        }
    }
    let trimmed: String = out.trim_matches('-').chars().take(32).collect();
    if trimmed.is_empty() {
        "server".into()
    } else {
        trimmed
    }
}

fn new_id(name: &str) -> String {
    use sha2::{Digest, Sha256};
    let seed = format!("{name}{}", now_ms());
    let hash = Sha256::digest(seed.as_bytes());
    let tail: String = hash.iter().take(2).map(|b| format!("{b:02x}")).collect();
    format!("{}-{tail}", slug(name))
}

fn free_port(taken: &[u16]) -> u16 {
    (25565u16..).find(|p| !taken.contains(p)).unwrap_or(25565)
}

pub fn memory_for(asked: Option<f64>) -> Result<f64, String> {
    let gb = asked.unwrap_or(2.0);
    if !(0.5..=64.0).contains(&gb) {
        return Err("Memory has to be between 0.5 and 64 GB.".into());
    }
    let total = system::memory().total as f64 / 1024.0 / 1024.0 / 1024.0;
    if total > 0.0 && gb > total * 0.75 {
        return Err(format!("{gb} GB is more than three quarters of this computer’s {total:.1} GB. Ask for less."));
    }
    Ok(gb)
}

fn properties(request: &NewServer, port: u16, max_players: u32) -> String {
    let motd = request.motd.clone().unwrap_or_else(|| request.name.clone()).replace(['\n', '\r'], " ");
    format!("motd={motd}\nserver-port={port}\nmax-players={max_players}\nonline-mode=true\n")
}

pub async fn begin(request: NewServer) -> Result<ServerMeta, String> {
    let name = request.name.trim().to_string();
    if name.is_empty() || name.chars().count() > 60 {
        return Err("Give the server a name of 1 to 60 characters.".into());
    }
    if let Some(version) = request.version.as_deref() {
        let plain = !version.is_empty() && version.len() <= 32 && version.starts_with(|c: char| c.is_ascii_alphanumeric()) && version.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '_' | '-' | '+'));
        if !plain {
            return Err("That isn’t a Minecraft version. Use something like 1.21.4.".into());
        }
    }
    let software = request.software.to_lowercase();
    let provider_name = SOFTWARE.iter().find(|s| s.0 == software).map(|s| s.1).ok_or_else(|| format!("Mineshire can create {} servers this way.", SOFTWARE.map(|s| s.0).join(", ")))?;
    let memory = memory_for(request.memory_gb)?;
    let existing = meta::list();
    let taken: Vec<u16> = existing.iter().map(|m| m.port).collect();
    let port = request.port.unwrap_or_else(|| free_port(&taken));
    if taken.contains(&port) {
        return Err(format!("Port {port} is already used by another Mineshire server."));
    }
    let max_players = request.max_players.unwrap_or(20).clamp(1, 1000);
    let plan = plans::plan(&software, request.version.as_deref()).await?;
    let max = (memory * 1024.0) as u64;
    let record = ServerMeta {
        id: new_id(&name),
        name,
        provider: software,
        provider_name: provider_name.into(),
        edition: "java".into(),
        version: plan.version.clone(),
        created_at: now_ms(),
        port,
        max_players,
        memory_gb: memory,
        jvm_args: vec!["-Xms1024M".into(), format!("-Xmx{max}M")],
        launch: Launch::Java { args: plan.launch.clone() },
        java_major: Some(plan.java),
        provided_java: None,
        restart_on_crash: true,
        auto_start: false,
        tunnel: false,
        online_mode: true,
        pinned: false,
        has_icon: false,
        pending_setup: PendingSetup::default(),
        schedules: Vec::new(),
        backup_keep: None,
        backup_to: String::new(),
        backup_cloud: String::new(),
        drive_waiting: Vec::new(),
        modpack: None,
        performance_keep: None,
        timed_bans: vec![],
    };
    let body: Value = json!({
        "meta": record,
        "files": [
            { "path": "server.properties", "content": properties(&request, port, max_players) },
            { "path": "eula.txt", "content": "eula=true\n" },
        ],
        "steps": plan.steps,
    });
    let install_request: InstallRequest = serde_json::from_value(body).map_err(|e| e.to_string())?;
    if !paths::valid_id(&record.id) {
        return Err("The server couldn’t be created.".into());
    }
    let id = record.id.clone();
    record_job(&id);
    crate::rt::spawn(async move {
        match install::run(&Host, install_request).await {
            Ok(()) => set_job(&id, "ready", "The server is installed and can be started.".into()),
            Err(error) => set_job(&id, "failed", error),
        }
    });
    Ok(record)
}

#[cfg(test)]
mod tests;
