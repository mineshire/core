use serde::Serialize;
use std::fs;

use super::{plain_name, resolve};
use crate::paths;

fn addon_dir(id: &str, folder: &str) -> Result<std::path::PathBuf, String> {
    let Some(rest) = folder.strip_prefix("@game/") else { return resolve(id, folder) };
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let base = paths::instance_dir(id);
    let path = paths::inside(&base, &rest.replace('\\', "/"))?;
    paths::stays_inside(&base, &path)?;
    Ok(path)
}

#[derive(Serialize)]
pub struct JarHash {
    pub name: String,
    pub size: u64,
    pub sha1: String,
    pub version: Option<String>,
    pub fingerprint: Option<u32>,
}

pub fn curseforge_fingerprint(bytes: &[u8]) -> u32 {
    const M: u32 = 0x5bd1_e995;
    let data: Vec<u8> = bytes.iter().copied().filter(|b| !matches!(b, 9 | 10 | 13 | 32)).collect();
    let mut h: u32 = 1 ^ (data.len() as u32);
    let mut chunks = data.chunks_exact(4);
    for c in &mut chunks {
        let mut k = u32::from_le_bytes([c[0], c[1], c[2], c[3]]);
        k = k.wrapping_mul(M);
        k ^= k >> 24;
        k = k.wrapping_mul(M);
        h = h.wrapping_mul(M) ^ k;
    }
    let rest = chunks.remainder();
    if rest.len() >= 3 {
        h ^= u32::from(rest[2]) << 16;
    }
    if rest.len() >= 2 {
        h ^= u32::from(rest[1]) << 8;
    }
    if !rest.is_empty() {
        h ^= u32::from(rest[0]);
        h = h.wrapping_mul(M);
    }
    h ^= h >> 13;
    h = h.wrapping_mul(M);
    h ^ (h >> 15)
}

fn usable(version: &str) -> Option<String> {
    let v = version.trim().trim_matches(['"', '\'']).trim();
    (!v.is_empty() && !v.contains("${") && v.len() <= 40).then(|| v.to_string())
}

fn line_value(text: &str, key: &str) -> Option<String> {
    text.lines().find_map(|line| {
        let rest = line.trim_start().strip_prefix(key)?;
        let rest = rest.trim_start().strip_prefix([':', '='])?;
        usable(rest.split('#').next().unwrap_or(rest))
    })
}

fn jar_version(bytes: &[u8]) -> Option<String> {
    use std::io::Read;
    let mut zip = zip::ZipArchive::new(std::io::Cursor::new(bytes)).ok()?;
    let mut text = |name: &str| -> Option<String> {
        let entry = zip.by_name(name).ok()?;
        if entry.size() > 512 * 1024 {
            return None;
        }
        let mut out = String::new();
        entry.take(512 * 1024).read_to_string(&mut out).ok()?;
        Some(out)
    };
    for name in ["plugin.yml", "paper-plugin.yml", "bungee.yml"] {
        if let Some(v) = text(name).and_then(|t| line_value(&t, "version")) {
            return Some(v);
        }
    }
    if let Some(json) = text("fabric.mod.json").and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
        if let Some(v) = json["version"].as_str().and_then(usable) {
            return Some(v);
        }
    }
    if let Some(json) = text("quilt.mod.json").and_then(|t| serde_json::from_str::<serde_json::Value>(&t).ok()) {
        if let Some(v) = json["quilt_loader"]["version"].as_str().and_then(usable) {
            return Some(v);
        }
    }
    for name in ["META-INF/neoforge.mods.toml", "META-INF/mods.toml"] {
        if let Some(v) = text(name).and_then(|t| line_value(&t, "version")) {
            return Some(v);
        }
    }
    text("META-INF/MANIFEST.MF").and_then(|t| line_value(&t, "Implementation-Version"))
}

fn folder_size(dir: &std::path::Path) -> u64 {
    let mut total = 0;
    let mut stack = vec![dir.to_path_buf()];
    while let Some(next) = stack.pop() {
        for entry in fs::read_dir(&next).into_iter().flatten().flatten() {
            match entry.metadata() {
                Ok(m) if m.is_dir() => stack.push(entry.path()),
                Ok(m) => total += m.len(),
                Err(_) => {}
            }
        }
    }
    total
}

#[derive(Serialize)]
pub struct AddonEntry {
    pub name: String,
    pub size: u64,
    pub modified: u64,
}

pub fn list_addons(id: &str, folder: &str, ext: &str) -> Result<Vec<AddonEntry>, String> {
    let dir = addon_dir(id, folder)?;
    let Ok(entries) = fs::read_dir(&dir) else {
        return Ok(Vec::new());
    };
    let mut out = Vec::new();
    for entry in entries.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let path = entry.path();
        let modified = |m: &fs::Metadata| {
            m.modified()
                .ok()
                .and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok())
                .map_or(0, |d| d.as_millis() as u64)
        };
        if path.is_dir() {
            if ext == ".zip" && path.join("pack.mcmeta").is_file() {
                let stamp = fs::metadata(path.join("pack.mcmeta")).map(|m| modified(&m)).unwrap_or(0);
                out.push(AddonEntry { size: folder_size(&path), modified: stamp, name });
            }
            continue;
        }
        if !name.to_lowercase().ends_with(ext) {
            continue;
        }
        let Ok(meta) = entry.metadata() else { continue };
        out.push(AddonEntry { size: meta.len(), modified: modified(&meta), name });
    }
    out.sort_by_key(|a| a.name.to_lowercase());
    Ok(out)
}

fn in_parallel<T: Send>(names: &[String], work: impl Fn(&str) -> T + Sync) -> Vec<T> {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Mutex;
    let threads = std::thread::available_parallelism().map_or(2, |n| n.get()).clamp(1, 8).min(names.len().max(1));
    let next = AtomicUsize::new(0);
    let done: Mutex<Vec<(usize, T)>> = Mutex::new(Vec::with_capacity(names.len()));
    std::thread::scope(|scope| {
        for _ in 0..threads {
            scope.spawn(|| loop {
                let i = next.fetch_add(1, Ordering::Relaxed);
                let Some(name) = names.get(i) else { break };
                let value = work(name);
                done.lock().unwrap_or_else(|p| p.into_inner()).push((i, value));
            });
        }
    });
    let mut done = done.into_inner().unwrap();
    done.sort_by_key(|(i, _)| *i);
    done.into_iter().map(|(_, v)| v).collect()
}

const MAX_HASH_BYTES: u64 = 512 * 1024 * 1024;

pub fn hash_addons(id: &str, folder: &str, names: &[String]) -> Result<Vec<JarHash>, String> {
    use sha1::{Digest, Sha1};
    let dir = addon_dir(id, folder)?;
    for name in names {
        plain_name(name)?;
    }
    let hash = |bytes: &[u8]| -> String { Sha1::digest(bytes).iter().map(|b| format!("{b:02x}")).collect() };
    let found = in_parallel(names, |name| {
        let path = dir.join(name);
        if path.is_dir() {
            let meta = paths::read_own(&path.join("pack.mcmeta")).ok()?;
            return Some(JarHash { size: folder_size(&path), name: name.to_string(), sha1: hash(&meta), version: None, fingerprint: None });
        }
        if !path.is_file() || fs::metadata(&path).ok()?.len() > MAX_HASH_BYTES {
            return None;
        }
        let bytes = fs::read(&path).ok()?;
        let version = if name.to_lowercase().ends_with(".jar") { jar_version(&bytes) } else { None };
        Some(JarHash { size: bytes.len() as u64, name: name.to_string(), sha1: hash(&bytes), version, fingerprint: None })
    });
    Ok(found.into_iter().flatten().collect())
}

pub fn fingerprint_addons(id: &str, folder: &str, names: &[String]) -> Result<Vec<(String, u32)>, String> {
    let dir = addon_dir(id, folder)?;
    for name in names {
        plain_name(name)?;
    }
    let found = in_parallel(names, |name| {
        let path = dir.join(name);
        if !path.is_file() {
            return None;
        }
        if fs::metadata(&path).ok()?.len() > MAX_HASH_BYTES {
            return None;
        }
        Some((name.to_string(), curseforge_fingerprint(&fs::read(path).ok()?)))
    });
    Ok(found.into_iter().flatten().collect())
}

#[cfg(test)]
mod tests {
    use super::{addon_dir, curseforge_fingerprint};

    #[test]
    fn the_game_folder_is_reachable_by_name_but_not_beyond_it() {
        let mods = addon_dir("my-server", "@game/mods").unwrap();
        assert!(mods.ends_with(std::path::Path::new("instances").join("my-server").join("mods")));
        assert!(addon_dir("my-server", "@game/../../x").is_err());
        assert!(addon_dir("My Server!", "@game/mods").is_err());
    }

    #[test]
    fn fingerprint_ignores_whitespace_and_matches_murmur2() {
        assert_eq!(curseforge_fingerprint(b""), 0x5bd1_5e36);
        assert_eq!(curseforge_fingerprint(b"a b
c	d"), curseforge_fingerprint(b"abcd"));
        assert_ne!(curseforge_fingerprint(b"abcde"), curseforge_fingerprint(b"abcdf"));
    }
}
