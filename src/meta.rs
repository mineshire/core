use serde::{Deserialize, Serialize};
use std::fs;

use super::paths;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(tag = "kind", rename_all = "camelCase")]
pub enum Launch {
    Java { args: Vec<String> },
    Native { exe: String },
}

#[derive(Serialize, Deserialize, Clone, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct PendingSetup {
    pub ops: Vec<String>,
    pub whitelist: Vec<String>,
    #[serde(default)]
    pub settings: Vec<PendingSetting>,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PendingSetting {
    pub file: String,
    pub key: String,
    pub value: serde_json::Value,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ModpackRef {
    pub source: String,
    pub project_id: String,
    pub name: String,
    pub version_id: String,
    pub version_name: String,
    pub icon: Option<String>,
    pub url: String,
}

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct ServerMeta {
    pub id: String,
    pub name: String,
    pub provider: String,
    pub provider_name: String,
    pub edition: String,
    pub version: String,
    pub created_at: u64,
    pub port: u16,
    pub max_players: u32,
    pub memory_gb: f64,
    pub jvm_args: Vec<String>,
    pub launch: Launch,
    pub java_major: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provided_java: Option<u32>,
    pub restart_on_crash: bool,
    #[serde(default)]
    pub auto_start: bool,
    #[serde(default = "yes")]
    pub tunnel: bool,
    #[serde(default = "yes")]
    pub online_mode: bool,
    #[serde(default)]
    pub pinned: bool,
    #[serde(default)]
    pub has_icon: bool,
    #[serde(default)]
    pub pending_setup: PendingSetup,
    #[serde(default)]
    pub schedules: Vec<crate::schedule::Schedule>,
    #[serde(default)]
    pub backup_keep: Option<u32>,
    #[serde(default)]
    pub backup_to: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub backup_cloud: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub drive_waiting: Vec<String>,
    #[serde(default)]
    pub modpack: Option<ModpackRef>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub performance_keep: Option<u32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub timed_bans: Vec<crate::bans::TimedBan>,
}

fn yes() -> bool {
    true
}

const FILE: &str = "server.json";

static TURN: std::sync::Mutex<()> = std::sync::Mutex::new(());

pub fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|p| p.into_inner())
}

pub fn read(id: &str) -> Result<ServerMeta, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let path = paths::server_dir(id).join(FILE);
    let text = paths::read_own_text(&path).ok_or("That server no longer exists.")?;
    let meta: ServerMeta = serde_json::from_str(&text).map_err(|e| format!("The settings of this server are damaged: {e}"))?;
    Ok(ServerMeta { id: id.to_string(), ..meta })
}

pub fn write(meta: &ServerMeta) -> Result<(), String> {
    let text = serde_json::to_string_pretty(meta).map_err(|e| e.to_string())?;
    let dir = paths::server_dir(&meta.id);
    paths::replace_file(&dir.join(FILE), text.as_bytes())
        .map_err(|e| format!("Couldn’t save the server settings: {e}"))
}

fn follow_properties(meta: &mut ServerMeta) {
    let text = paths::read_own_text(&paths::server_dir(&meta.id).join("server.properties")).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        let Some((key, value)) = line.split_once('=') else { continue };
        let value = value.trim();
        match key.trim() {
            "max-players" => {
                if let Ok(n) = value.parse() {
                    meta.max_players = n;
                }
            }
            "server-port" => {
                if let Ok(n) = value.parse() {
                    meta.port = n;
                }
            }
            "online-mode" => meta.online_mode = value == "true",
            _ => {}
        }
    }
}

pub fn list() -> Vec<ServerMeta> {
    let Ok(entries) = fs::read_dir(paths::servers_dir()) else {
        return Vec::new();
    };
    let mut all: Vec<ServerMeta> = entries
        .flatten()
        .filter_map(|e| e.file_name().to_str().and_then(|id| read(id).ok()))
        .map(|mut meta| {
            follow_properties(&mut meta);
            meta
        })
        .collect();
    all.sort_by_key(|m| m.created_at);
    all
}
