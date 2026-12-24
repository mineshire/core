use serde::Serialize;
use std::fs;
use std::path::PathBuf;

use super::{meta, paths, propfile};

const CONFIG: &str = "voicechat/voicechat-server.properties";
const DEFAULT_PORT: u16 = 24454;

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct VoiceInfo {
    pub installed: bool,
    pub config_ready: bool,
    pub port: u16,
    pub voice_host: String,
}

fn config_path(id: &str) -> Option<PathBuf> {
    let base = paths::server_dir(id);
    ["plugins", "config"].iter().map(|dir| base.join(dir).join(CONFIG)).find(|path| path.is_file())
}

fn has_jar(id: &str, folder: &str) -> bool {
    let Ok(entries) = fs::read_dir(paths::server_dir(id).join(folder)) else { return false };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name.ends_with(".jar") && (name.contains("voicechat") || name.contains("voice-chat")) && !name.contains("api")
    })
}

pub fn info(id: &str) -> Result<VoiceInfo, String> {
    let server = meta::read(id)?;
    let config = config_path(id);
    let port = config
        .as_ref()
        .and_then(|path| propfile::get(path, "port"))
        .and_then(|value| value.parse::<i32>().ok())
        .map_or(DEFAULT_PORT, |port| if port == -1 { server.port } else { port.clamp(1, 65535) as u16 });
    Ok(VoiceInfo {
        installed: has_jar(id, "plugins") || has_jar(id, "mods"),
        config_ready: config.is_some(),
        port,
        voice_host: config.and_then(|path| propfile::get(&path, "voice_host")).unwrap_or_default(),
    })
}

pub fn set_host(id: &str, address: &str) -> Result<bool, String> {
    let Some(path) = config_path(id) else { return Ok(false) };
    if propfile::get(&path, "voice_host").as_deref() == Some(address) {
        return Ok(false);
    }
    propfile::set(&path, &[("voice_host", address)])?;
    Ok(true)
}
