use base64::Engine;
use serde::Deserialize;
use std::fs;

use crate::meta;
use crate::paths;
use crate::runtime::{Runtime, Status};
use crate::{backups, download};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ServerPatch {
    pub name: Option<String>,
    pub memory_gb: Option<f64>,
    pub jvm_args: Option<Vec<String>>,
    pub restart_on_crash: Option<bool>,
    pub auto_start: Option<bool>,
    pub tunnel: Option<bool>,
    pub java_major: Option<u32>,
}

pub fn is_running(id: &str) -> Result<bool, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    Ok(Runtime::global().slot(id).status() != Status::Stopped)
}

pub fn update(id: &str, patch: ServerPatch) -> Result<(), String> {
    let _turn = meta::turn();
    let mut server = meta::read(id)?;
    if let Some(name) = patch.name {
        let name = name.trim().to_string();
        if name.is_empty() {
            return Err("Give the server a name.".into());
        }
        server.name = name;
    }
    if let Some(gb) = patch.memory_gb {
        if !gb.is_finite() || gb <= 0.0 {
            return Err("Memory has to be more than 0 GB.".into());
        }
        server.memory_gb = gb;
    }
    if let Some(args) = patch.jvm_args {
        server.jvm_args = args;
    }
    if let Some(restart) = patch.restart_on_crash {
        server.restart_on_crash = restart;
    }
    if let Some(auto_start) = patch.auto_start {
        server.auto_start = auto_start;
    }
    if let Some(tunnel) = patch.tunnel {
        server.tunnel = tunnel;
    }
    if let Some(major) = patch.java_major {
        if !(8..=99).contains(&major) {
            return Err("That isn’t a Java version.".into());
        }
        if server.java_major.is_none() {
            return Err("This server runs as its own program and doesn’t use Java.".into());
        }
        server.java_major = Some(major);
    }
    meta::write(&server)
}

pub fn pending_settings(id: &str) -> Result<Vec<crate::meta::PendingSetting>, String> {
    Ok(crate::meta::read(id)?.pending_setup.settings)
}

pub fn pending_settings_done(id: &str, files: &[String]) -> Result<(), String> {
    if is_running(id)? {
        return Err("Stop the server first.".into());
    }
    let _turn = crate::meta::turn();
    let mut server = crate::meta::read(id)?;
    server.pending_setup.settings.retain(|setting| !files.contains(&setting.file));
    crate::meta::write(&server)
}

pub fn set_pinned(id: &str, pinned: bool) -> Result<(), String> {
    let _turn = meta::turn();
    let mut server = meta::read(id)?;
    server.pinned = pinned;
    meta::write(&server)
}

const MOST_ICON: u64 = 4 * 1024 * 1024;

pub fn icon(id: &str) -> Option<String> {
    if !paths::valid_id(id) {
        return None;
    }
    let bytes = paths::read_up_to(&paths::server_dir(id).join("server-icon.png"), MOST_ICON).ok()?;
    Some(format!("data:image/png;base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

pub fn set_icon(id: &str, png: Option<String>) -> Result<(), String> {
    let _turn = meta::turn();
    let mut server = meta::read(id)?;
    let file = paths::server_dir(id).join("server-icon.png");
    match png.filter(|p| !p.is_empty()) {
        Some(data) => {
            let bytes = base64::engine::general_purpose::STANDARD
                .decode(data)
                .map_err(|_| "That picture couldn’t be read.".to_string())?;
            paths::replace_file(&file, &bytes).map_err(|e| format!("Couldn’t save the icon: {e}"))?;
            server.has_icon = true;
        }
        None => {
            let _ = fs::remove_file(&file);
            server.has_icon = false;
        }
    }
    meta::write(&server)
}

pub async fn delete(id: String) -> Result<(), String> {
    if !paths::valid_id(&id) {
        return Err("Unknown server.".into());
    }
    let runtime = Runtime::global();
    if runtime.slot(&id).status() != Status::Stopped {
        return Err("Stop the server before deleting it.".into());
    }
    if crate::cloud::busy(&id) {
        return Err("This server is being backed up. Delete it when the backup is done.".into());
    }
    let _kept = crate::runtime::reserve(&id)?;
    let dir = paths::server_dir(&id);
    download::server_leaving(&id);
    let removed = crate::rt::spawn_blocking(move || paths::remove_dir(&dir)).await.map_err(|e| e.to_string())?;
    if let Err(e) = removed {
        download::server_staying(&id);
        return Err(format!("Couldn’t delete the server folder: {e}"));
    }
    runtime.forget(&id);
    crate::performance::forget(&id);
    crate::files::history::forget(&id);
    crate::hooks::server_deleted(id);
    let _ = crate::rt::spawn_blocking(crate::items::prune).await;
    Ok(())
}

pub fn set_backup_keep(id: &str, keep: Option<u32>) -> Result<Option<u32>, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    if let Some(n) = keep {
        if !(1..=50).contains(&n) {
            return Err("Keep between 1 and 50 backups.".into());
        }
    }
    let turn = meta::turn();
    let mut server = meta::read(id)?;
    server.backup_keep = keep;
    meta::write(&server)?;
    drop(turn);
    backups::prune(id, None);
    Ok(keep)
}

pub async fn duplicate(id: String, new_id: String, name: String, port: u16) -> Result<(), String> {
    if is_running(&id)? {
        return Err("Stop the server before duplicating it.".into());
    }
    crate::rt::spawn_blocking(move || crate::server_copy::duplicate(&id, &new_id, name.trim(), port))
        .await
        .map_err(|e| e.to_string())?
}
