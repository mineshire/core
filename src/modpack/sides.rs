use std::fs;
use std::io::Read;
use std::path::Path;

use super::FetchFile;

const MAX_DESCRIPTOR: u64 = 1024 * 1024;

fn descriptor(jar: &Path, name: &str) -> Option<serde_json::Value> {
    let mut archive = zip::ZipArchive::new(crate::paths::open_own(jar).ok()?).ok()?;
    let entry = archive.by_name(name).ok()?;
    let mut text = String::new();
    entry.take(MAX_DESCRIPTOR).read_to_string(&mut text).ok()?;
    serde_json::from_str(&text).ok()
}

pub fn client_only(jar: &Path) -> bool {
    if let Some(fabric) = descriptor(jar, "fabric.mod.json") {
        return fabric["environment"].as_str() == Some("client");
    }
    if let Some(quilt) = descriptor(jar, "quilt.mod.json") {
        return quilt["minecraft"]["environment"].as_str() == Some("client");
    }
    false
}

pub fn drop_client_only(dir: &Path, files: &[FetchFile]) -> u32 {
    let mut dropped = 0;
    for file in files {
        if !file.path.to_lowercase().ends_with(".jar") {
            continue;
        }
        let path = dir.join(&file.path);
        if client_only(&path) && fs::remove_file(&path).is_ok() {
            dropped += 1;
        }
    }
    dropped
}
