use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

use super::paths;

mod backup;
mod contents;
mod info;
mod kind;
mod manage;
mod pack;

pub use backup::*;
pub use contents::*;
pub use info::*;
pub(crate) use kind::*;
pub use manage::*;
pub use pack::*;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct World {
    pub name: String,
    pub active: bool,
    pub size: u64,
    pub details: Details,
    pub kind: String,
    pub parent: Option<String>,
    pub dimensions: Vec<String>,
}

fn dir(id: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    Ok(paths::server_dir(id))
}

pub fn active_name(id: &str) -> Result<String, String> {
    let text = paths::read_own_text(&dir(id)?.join("server.properties")).unwrap_or_default();
    for line in text.lines() {
        let line = line.trim();
        if line.starts_with('#') {
            continue;
        }
        if let Some(value) = line.strip_prefix("level-name") {
            let value = value.trim_start_matches([' ', '=', ':']).trim();
            if !value.is_empty() {
                plain(value)?;
                return Ok(value.to_string());
            }
        }
    }
    Ok("world".into())
}

fn dir_size(dir: &Path) -> u64 {
    let mut size = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        let Ok(entries) = fs::read_dir(&next) else { continue };
        for entry in entries.flatten() {
            let Ok(meta) = entry.metadata() else { continue };
            if meta.is_dir() {
                stack.push(entry.path());
            } else {
                size += meta.len();
            }
        }
    }
    size
}

pub fn list(id: &str) -> Result<Vec<World>, String> {
    let base = dir(id)?;
    let active = active_name(id)?;
    let mut worlds: Vec<World> = fs::read_dir(&base)
        .map_err(|_| "That server no longer exists.".to_string())?
        .flatten()
        .filter(|e| e.path().is_dir())
        .filter(|e| e.path().join("level.dat").is_file())
        .map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let link = link_of(&base, &name);
            let own = dir_size(&e.path());
            let attached = if link.is_some() { vec![] } else { linked(&base, &name) };
            let size = own + attached.iter().map(|(_, path)| dir_size(path)).sum::<u64>();
            let kind = link.as_ref().map(|(_, k)| *k).or_else(|| kind_of(&e.path())).unwrap_or(Kind::Overworld);
            World {
                active: name == active,
                details: details_of(&e.path()).unwrap_or_default(),
                kind: kind.as_str().to_string(),
                parent: link.map(|(parent, _)| parent),
                dimensions: attached.iter().map(|(k, _)| k.as_str().to_string()).collect(),
                name,
                size,
            }
        })
        .collect();
    if !worlds.iter().any(|w| w.active) {
        worlds.push(World {
            name: active,
            active: true,
            size: 0,
            details: Details::default(),
            kind: Kind::Overworld.as_str().to_string(),
            parent: None,
            dimensions: vec![],
        });
    }
    let order = |w: &World| match w.kind.as_str() {
        "overworld" => 0,
        "nether" => 1,
        _ => 2,
    };
    worlds.sort_by(|a, b| {
        b.active.cmp(&a.active).then(order(a).cmp(&order(b))).then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    Ok(worlds)
}

fn plain(name: &str) -> Result<&str, String> {
    if name.is_empty() || name == "." || name == ".." || name.contains(['/', '\\', ':']) {
        return Err("That world name can’t be used.".into());
    }
    Ok(name)
}

pub fn activate(id: &str, name: &str, running: bool) -> Result<(), String> {
    if running {
        return Err("Stop the server before switching worlds.".into());
    }
    let base = dir(id)?;
    let folder = base.join(plain(name)?);
    if !folder.join("level.dat").is_file() {
        return Err("That world doesn’t exist.".into());
    }
    if is_dimension(&base, name) || kind_of(&folder).is_some_and(|kind| kind != Kind::Overworld) {
        return Err("The server can only start an overworld, not a Nether or End world.".into());
    }
    set_level_name(id, name)
}

pub fn set_level_name(id: &str, name: &str) -> Result<(), String> {
    if name.is_empty() || name.len() > 64 || name.contains(['/', '\\']) {
        return Err("That world name can’t be used.".into());
    }
    set_props(id, &[("level-name", name)])
}

fn set_props(id: &str, changes: &[(&str, &str)]) -> Result<(), String> {
    let path = dir(id)?.join("server.properties");
    super::files::history::keep(id, "server.properties", None);
    super::propfile::set(&path, changes)
}

const LEVEL_TYPES: [&str; 4] = ["normal", "flat", "large_biomes", "amplified"];

pub fn configure_new(id: &str, level_type: &str, seed: &str, running: bool) -> Result<String, String> {
    if running {
        return Err("Stop the server before starting a fresh world.".into());
    }
    if !LEVEL_TYPES.contains(&level_type) {
        return Err("That world type doesn’t exist.".into());
    }
    if seed.len() > 128 || seed.contains(['\n', '\r', '=']) {
        return Err("That seed can’t be used.".into());
    }
    let _kept = crate::runtime::reserve(id)?;
    let name = active_name(id)?;
    plain(&name)?;
    let base = dir(id)?;
    let folder = base.join(&name);
    paths::stays_inside(&base, &folder)?;
    for extra in dimensions_of(&base, &name) {
        fs::remove_dir_all(&extra).map_err(|e| format!("The world couldn’t be cleared: {e}"))?;
    }
    if folder.is_dir() {
        let entries = fs::read_dir(&folder).map_err(|e| format!("The world couldn’t be read: {e}"))?;
        for entry in entries.flatten() {
            if entry.file_name().to_string_lossy() == "datapacks" && entry.path().is_dir() {
                continue;
            }
            let path = entry.path();
            let result = if path.is_dir() { fs::remove_dir_all(&path) } else { fs::remove_file(&path) };
            result.map_err(|e| format!("The world couldn’t be cleared: {e}"))?;
        }
    }
    set_props(id, &[("level-type", &format!("minecraft:{level_type}")), ("level-seed", seed)])?;
    Ok(name)
}

pub fn delete(id: &str, name: &str, running: bool) -> Result<(), String> {
    if running {
        return Err("Stop the server before deleting a world.".into());
    }
    if name == active_name(id)? {
        return Err("That is the active world. Switch to another one first.".into());
    }
    let base = dir(id)?;
    let path = base.join(plain(name)?);
    if !path.join("level.dat").is_file() {
        return Err("That world doesn’t exist.".into());
    }
    require_standalone(&base, name)?;
    for extra in dimensions_of(&base, name) {
        fs::remove_dir_all(&extra).map_err(|e| format!("The world couldn’t be deleted: {e}"))?;
    }
    fs::remove_dir_all(&path).map_err(|e| format!("The world couldn’t be deleted: {e}"))
}

pub(crate) fn unpack_world(id: &str, archive: &std::path::Path, name: Option<&str>) -> Result<String, String> {
    let file = fs::File::open(archive).map_err(|_| "That file isn’t a valid zip file.".to_string())?;
    let mut zip = zip::ZipArchive::new(file).map_err(|_| "That file isn’t a valid zip file.".to_string())?;
    if zip.is_empty() {
        return Err("That zip file is empty.".into());
    }
    let mut root: Option<String> = None;
    for i in 0..zip.len() {
        let entry = zip.by_index(i).map_err(|_| "That zip file couldn’t be read.".to_string())?;
        let name = entry.name().replace('\\', "/");
        let dir = if name == "level.dat" {
            ""
        } else if let Some(dir) = name.strip_suffix("/level.dat") {
            dir
        } else {
            continue;
        };
        let depth = |d: &str| d.matches('/').count();
        if root.as_ref().is_none_or(|best| (depth(dir), dir) < (depth(best), best.as_str())) {
            root = Some(dir.to_string());
        }
    }
    let root = root.ok_or("No world was found in that zip file. It needs a level.dat.")?;
    if root.split('/').any(|part| part == ".." || part.contains(':') || (part.is_empty() && !root.is_empty())) {
        return Err("That zip file isn’t a valid world.".into());
    }
    let base = dir(id)?;
    let staging = paths::cache_dir().join(format!("world-unpack-{id}"));
    let _ = fs::remove_dir_all(&staging);
    super::download::unpack(archive, &staging)?;
    let source = if root.is_empty() { staging.clone() } else { staging.join(&root) };
    if !source.join("level.dat").is_file() {
        let _ = fs::remove_dir_all(&staging);
        return Err("No world was found in that zip file. It needs a level.dat.".into());
    }
    let name = match name {
        Some(name) => name.to_string(),
        None if root.is_empty() => format!("uploaded-{}", crate::runtime::now_ms() % 10000),
        None => root.split('/').next_back().unwrap_or("uploaded").to_string(),
    };
    if plain(&name).is_err() || name.len() > 64 {
        let _ = fs::remove_dir_all(&staging);
        return Err("That world’s folder name can’t be used. Rename it and try again.".into());
    }
    let target = base.join(&name);
    if target.exists() {
        let _ = fs::remove_dir_all(&staging);
        return Err(format!("A world called “{name}” already exists."));
    }
    fs::rename(&source, &target).map_err(|e| format!("The world couldn’t be saved: {e}"))?;
    let _ = fs::remove_dir_all(&staging);
    Ok(name)
}

#[cfg(test)]
mod contents_tests;
#[cfg(test)]
mod pack_tests;
#[cfg(test)]
mod replace_tests;
#[cfg(test)]
mod tests;
