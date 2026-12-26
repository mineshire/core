use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use super::{download, paths};

mod addons;
pub mod history;
pub mod launch;
mod logs;
mod pack;
mod records;
mod search;

pub use addons::{fingerprint_addons, hash_addons, list_addons, AddonEntry, JarHash};
pub use logs::{clear_logs, delete_log, list_logs, read_log, LogFile};
pub use pack::{read_pack_files, write_pack_files};
pub use records::{read_records, set_aside_records, write_records};
pub use search::{search, SearchHit};

const PROTECTED: [&str; 3] = ["server.json", pack::FILE, records::FILE];

pub(super) fn is_own_file(relative: &str) -> bool {
    let normal = relative.replace('\\', "/").to_lowercase();
    PROTECTED.contains(&normal.trim_start_matches("./"))
}

pub(super) const MAX_TEXT_BYTES: u64 = 1024 * 1024;

const MAX_TEXT_MB: u64 = 10;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Entry {
    pub name: String,
    pub is_dir: bool,
    pub size: u64,
    pub modified: u64,
    pub created: u64,
}

pub(super) fn resolve(id: &str, relative: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let base = paths::server_dir(id);
    if relative.is_empty() {
        return Ok(base);
    }
    let path = paths::inside(&base, &relative.replace('\\', "/"))?;
    paths::stays_inside(&base, &path)?;
    Ok(path)
}

pub fn path_of(id: &str, relative: &str) -> Result<PathBuf, String> {
    let path = resolve(id, relative)?;
    if path.exists() {
        Ok(path)
    } else {
        Err("That file doesn’t exist yet.".into())
    }
}

fn guard(relative: &str) -> Result<(), String> {
    let normal = relative.replace('\\', "/").to_lowercase();
    let normal = normal.trim_start_matches("./");
    let normal = normal.split(':').next().unwrap_or(normal).trim_end_matches(['.', ' ']);
    if PROTECTED.contains(&normal) {
        return Err(format!("{relative} belongs to Mineshire and can’t be changed here."));
    }
    Ok(())
}

fn is_protected(id: &str, path: &std::path::Path) -> bool {
    let Ok(real) = fs::canonicalize(path) else { return false };
    let base = paths::server_dir(id);
    PROTECTED.iter().any(|name| fs::canonicalize(base.join(name)).is_ok_and(|p| p.starts_with(&real)))
}

fn guard_path(id: &str, label: &str, path: &std::path::Path) -> Result<(), String> {
    if is_protected(id, path) {
        return Err(format!("{label} belongs to Mineshire and can’t be changed here."));
    }
    Ok(())
}

pub fn list(id: &str, relative: &str) -> Result<Vec<Entry>, String> {
    let dir = resolve(id, relative)?;
    let mut entries: Vec<Entry> = fs::read_dir(&dir)
        .map_err(|_| "That folder doesn’t exist.".to_string())?
        .flatten()
        .filter_map(|e| {
            let meta = e.metadata().ok()?;
            Some(Entry {
                name: e.file_name().to_string_lossy().into_owned(),
                is_dir: meta.is_dir(),
                size: if meta.is_dir() { 0 } else { meta.len() },
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64),
                created: meta
                    .created()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64),
            })
        })
        .collect();
    entries.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.name.to_lowercase().cmp(&b.name.to_lowercase())));
    Ok(entries)
}

pub(super) const MAX_RECORDS: u64 = 16 * 1024 * 1024;

pub(super) fn read_real(path: &std::path::Path, most: u64) -> Result<Vec<u8>, String> {
    let real = path.canonicalize().map_err(|_| "That file doesn’t exist.".to_string())?;
    paths::read_up_to(&real, most)
}

pub fn read_text(id: &str, relative: &str, max_mb: Option<u64>) -> Result<String, String> {
    guard(relative).map_err(|_| format!("{relative} belongs to Mineshire, so it can’t be opened here."))?;
    let path = resolve(id, relative)?;
    let limit_mb = max_mb.unwrap_or(1).clamp(1, MAX_TEXT_MB);
    let size = fs::metadata(&path).map_err(|_| "That file doesn’t exist.".to_string())?.len();
    if size > limit_mb * 1024 * 1024 {
        return Err(format!("This file is too large to open here (over {limit_mb} MB). You can allow bigger files in Settings."));
    }
    let bytes = read_real(&path, limit_mb * 1024 * 1024)?;
    String::from_utf8(bytes).map_err(|_| "This file isn’t text, so it can’t be shown here.".to_string())
}

const MAX_IMAGE_BYTES: u64 = 25 * 1024 * 1024;

pub fn read_image(id: &str, relative: &str) -> Result<String, String> {
    use base64::Engine;
    let path = resolve(id, relative)?;
    let ext = path.extension().and_then(|e| e.to_str()).unwrap_or("").to_lowercase();
    let mime = match ext.as_str() {
        "png" => "image/png",
        "jpg" | "jpeg" => "image/jpeg",
        "gif" => "image/gif",
        "webp" => "image/webp",
        "bmp" => "image/bmp",
        "ico" => "image/x-icon",
        "svg" => "image/svg+xml",
        _ => return Err("This kind of picture can’t be shown here.".into()),
    };
    let size = fs::metadata(&path).map_err(|_| "That file doesn’t exist.".to_string())?.len();
    if size > MAX_IMAGE_BYTES {
        return Err("This picture is too large to open here (over 25 MB).".into());
    }
    let bytes = read_real(&path, MAX_IMAGE_BYTES)?;
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}

pub fn write_text(id: &str, relative: &str, content: &str) -> Result<(), String> {
    guard(relative)?;
    let path = resolve(id, relative)?;
    guard_path(id, relative, &path)?;
    if fs::metadata(&path).is_ok_and(|m| !m.is_file()) {
        return Err("That isn’t a file, so it can’t be saved.".into());
    }
    history::keep(id, relative, Some(content));
    fs::write(path, content).map_err(|e| format!("Couldn’t save the file: {e}"))
}

pub fn delete(id: &str, relative: &str) -> Result<(), String> {
    if relative.is_empty() {
        return Err("Choose a file or folder inside the server.".into());
    }
    guard(relative)?;
    let path = resolve(id, relative)?;
    guard_path(id, relative, &path)?;
    if path.is_dir() {
        fs::remove_dir_all(path)
    } else {
        fs::remove_file(path)
    }
    .map_err(|e| format!("Couldn’t delete it: {e}"))?;
    history::removed(id, relative);
    Ok(())
}

pub async fn save_url(id: &str, url: &str, folder: &str, file: &str, sha1: Option<&str>, sha256: Option<&str>) -> Result<(), String> {
    if !url.starts_with("https://") {
        return Err("Only secure download links are allowed.".into());
    }
    let relative = if folder.is_empty() { file.to_string() } else { format!("{folder}/{file}") };
    guard(&relative)?;
    let dest = resolve(id, &relative)?;
    guard_path(id, &relative, &dest)?;
    let want = download::Checksum::from_options(sha1, sha256)?;
    download::file_checked(file, url, &dest, want.as_ref(), |_| {}).await
}

pub async fn save_urls(id: &str, label: &str, files: &[super::modpack::FetchFile], progress: impl Fn(f64)) -> Result<(), String> {
    for file in files {
        guard(&file.path)?;
        let dest = resolve(id, &file.path)?;
        guard_path(id, &file.path, &dest)?;
    }
    super::modpack::fetch_all(&paths::server_dir(id), files, Some(label), progress).await
}

pub(super) fn plain_name(name: &str) -> Result<&str, String> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if bad {
        return Err("Names can’t be empty or contain / \\ : * ? \" < > |".into());
    }
    Ok(name)
}

pub fn create(id: &str, folder: &str, name: &str, is_dir: bool) -> Result<(), String> {
    let name = plain_name(name)?;
    let relative = if folder.is_empty() { name.to_string() } else { format!("{folder}/{name}") };
    guard(&relative)?;
    let path = resolve(id, &relative)?;
    if path.exists() {
        return Err(format!("“{name}” already exists here."));
    }
    if is_dir {
        fs::create_dir(path)
    } else {
        fs::File::create_new(path).map(|_| ())
    }
    .map_err(|e| format!("Couldn’t create it: {e}"))
}

pub fn rename(id: &str, relative: &str, new_name: &str) -> Result<(), String> {
    guard(relative)?;
    let new_name = plain_name(new_name)?;
    let from = resolve(id, relative)?;
    guard_path(id, relative, &from)?;
    let normal = relative.replace('\\', "/");
    let parent = normal.trim_end_matches('/').rsplit_once('/').map_or("", |(parent, _)| parent);
    let target = if parent.is_empty() { new_name.to_string() } else { format!("{parent}/{new_name}") };
    guard(&target)?;
    let to = from.with_file_name(new_name);
    guard_path(id, new_name, &to)?;
    let same_file = matches!((fs::canonicalize(&from), fs::canonicalize(&to)), (Ok(a), Ok(b)) if a == b);
    if to.exists() && !same_file {
        return Err(format!("“{new_name}” already exists here."));
    }
    fs::rename(from, to).map_err(|e| format!("Couldn’t rename it: {e}"))?;
    if normal.trim_end_matches('/') != target {
        history::moved(id, relative, &target);
    }
    Ok(())
}

pub fn move_into(id: &str, relative: &str, folder: &str) -> Result<(), String> {
    if relative.is_empty() {
        return Err("Choose a file or folder inside the server.".into());
    }
    guard(relative)?;
    let from = resolve(id, relative)?;
    guard_path(id, relative, &from)?;
    let name = from.file_name().and_then(|n| n.to_str()).ok_or("That file doesn’t exist.")?.to_string();
    let target = if folder.is_empty() { name.clone() } else { format!("{folder}/{name}") };
    guard(&target)?;
    let dir = resolve(id, folder)?;
    if !dir.is_dir() {
        return Err("That folder doesn’t exist.".into());
    }
    let real_from = fs::canonicalize(&from).map_err(|_| "That file doesn’t exist.".to_string())?;
    let real_dir = fs::canonicalize(&dir).map_err(|_| "That folder doesn’t exist.".to_string())?;
    if real_dir.starts_with(&real_from) {
        return Err("A folder can’t be moved into itself.".into());
    }
    if real_from.parent() == Some(real_dir.as_path()) {
        return Ok(());
    }
    let to = dir.join(&name);
    if to.exists() {
        return Err(format!("“{name}” already exists in that folder."));
    }
    fs::rename(from, to).map_err(|e| format!("Couldn’t move it: {e}"))?;
    history::moved(id, relative, &target);
    Ok(())
}

pub fn import_into(id: &str, folder: &str, sources: &[String]) -> Result<usize, String> {
    let dir = resolve(id, folder)?;
    if !dir.is_dir() {
        return Err("That folder doesn’t exist.".into());
    }
    let real_dir = fs::canonicalize(&dir).map_err(|_| "That folder doesn’t exist.".to_string())?;
    let mut plan = Vec::new();
    for source in sources {
        let path = PathBuf::from(source);
        let meta = fs::symlink_metadata(&path).map_err(|_| format!("“{source}” can’t be read."))?;
        if meta.file_type().is_symlink() {
            return Err(format!("“{source}” is a link, so it wasn’t copied."));
        }
        let name = path.file_name().and_then(|n| n.to_str()).ok_or_else(|| format!("“{source}” has no name to copy."))?.to_string();
        plain_name(&name)?;
        let relative = if folder.is_empty() { name.clone() } else { format!("{folder}/{name}") };
        guard(&relative)?;
        let to = dir.join(&name);
        if to.exists() {
            return Err(format!("“{name}” already exists in that folder."));
        }
        if meta.is_dir() && fs::canonicalize(&path).is_ok_and(|real| real_dir.starts_with(real)) {
            return Err(format!("“{name}” can’t be copied into itself."));
        }
        plan.push((path, to, meta.is_dir()));
    }
    for (from, to, is_dir) in &plan {
        if *is_dir {
            super::importer::copy_dir(from, to)?;
        } else {
            fs::copy(from, to).map_err(|e| format!("Couldn’t copy it: {e}"))?;
        }
    }
    Ok(plan.len())
}

#[cfg(test)]
mod tests {
    use super::guard;

    #[test]
    fn protected_file_is_guarded_however_it_is_spelled() {
        for spelling in ["server.json", "SERVER.JSON", "./server.json", ".\\server.json", "server.json.", "server.json ", "server.json::$DATA"] {
            assert!(guard(spelling).is_err(), "{spelling} slipped through");
        }
        assert!(guard("server.properties").is_ok());
    }

    #[test]
    fn pack_and_addon_lists_are_guarded_too() {
        for spelling in [
            "mineshire-pack.json",
            "Mineshire-Pack.JSON",
            "./mineshire-pack.json",
            "mineshire-pack.json::$DATA",
            "mineshire-addons.json",
            "MINESHIRE-ADDONS.JSON",
            ".\\mineshire-addons.json",
            "mineshire-addons.json.",
        ] {
            assert!(guard(spelling).is_err(), "{spelling} slipped through");
        }
    }
}
