use std::fs;
use std::path::{Path, PathBuf};

use super::{paths, worlds};

fn junk(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), ".ds_store" | "thumbs.db" | "desktop.ini")
}

fn plain(name: &str) -> Result<&str, String> {
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 64
        || name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'));
    if bad {
        return Err("That name can’t be used inside a server. Rename it and try again.".into());
    }
    Ok(name)
}

fn name_of(path: &Path) -> Result<String, String> {
    path.file_name().map(|n| n.to_string_lossy().into_owned()).ok_or_else(|| "That can’t be imported.".to_string())
}

fn server(id: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    Ok(paths::server_dir(id))
}

fn is_zip(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

pub(super) fn copy_dir(from: &Path, to: &Path) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("The copy couldn’t start: {e}"))?;
    for entry in fs::read_dir(from).map_err(|e| format!("The folder couldn’t be read: {e}"))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() || junk(&name) {
            continue;
        }
        let target = to.join(&name);
        if kind.is_dir() {
            copy_dir(&entry.path(), &target)?;
        } else if kind.is_file() {
            fs::copy(entry.path(), &target).map_err(|e| format!("“{name}” couldn’t be copied: {e}"))?;
        }
    }
    Ok(())
}

fn place_folder(source: &Path, target: &Path, id: &str) -> Result<(), String> {
    let staging = paths::cache_dir().join(format!("import-{id}"));
    let _ = fs::remove_dir_all(&staging);
    let copied = copy_dir(source, &staging).and_then(|_| {
        if let Some(parent) = target.parent() {
            fs::create_dir_all(parent).map_err(|e| e.to_string())?;
        }
        if fs::rename(&staging, target).is_ok() {
            return Ok(());
        }
        copy_dir(&staging, target).map_err(|e| format!("It couldn’t be put in place: {e}"))?;
        let _ = fs::remove_dir_all(&staging);
        Ok(())
    });
    if copied.is_err() {
        let _ = fs::remove_dir_all(&staging);
    }
    copied
}

pub struct WorldImport {
    pub replace: bool,
    pub keep_players: bool,
    pub activate: bool,
    pub backup: bool,
}

const PLAYER_FOLDERS: [&str; 3] = ["playerdata", "stats", "advancements"];

fn carry_players(base: &Path, from: &Path, to: &Path) -> Result<(), String> {
    for folder in PLAYER_FOLDERS {
        let source = from.join(folder);
        paths::stays_inside(base, &source)?;
        if !source.is_dir() {
            continue;
        }
        let target = to.join(folder);
        let _ = fs::remove_dir_all(&target);
        copy_dir(&source, &target)?;
    }
    Ok(())
}

fn stage_world(id: &str, source: &Path, name: Option<&str>) -> Result<String, String> {
    let base = server(id)?;
    if source.is_dir() {
        if !source.join("level.dat").is_file() {
            return Err("That folder isn’t a world: it has no level.dat directly inside it.".into());
        }
        let own = name_of(source)?;
        let name = plain(name.unwrap_or(&own))?;
        let target = base.join(name);
        if target.exists() {
            return Err(format!("A world called “{name}” already exists."));
        }
        place_folder(source, &target, id)?;
        return Ok(name.to_string());
    }
    if !is_zip(source) {
        return Err("Pick a .zip file or a folder.".into());
    }
    worlds::unpack_world(id, source, name)
}

pub fn world(id: &str, source: &Path, options: &WorldImport) -> Result<String, String> {
    let _protected = super::download::protected();
    let base = server(id)?;
    let current = worlds::active_name(id)?;
    let _kept = if options.replace { Some(super::runtime::reserve(id)?) } else { None };

    let temp = format!(".import-{}", super::runtime::now_ms() % 100_000);
    let staged = stage_world(id, source, options.replace.then_some(temp.as_str()))?;

    if options.keep_players {
        if let Err(error) = carry_players(&base, &base.join(&current), &base.join(&staged)) {
            let _ = fs::remove_dir_all(base.join(&staged));
            return Err(error);
        }
    }

    if !options.replace {
        if options.activate {
            worlds::set_level_name(id, &staged)?;
        }
        return Ok(staged);
    }

    if options.backup && base.join(&current).join("level.dat").is_file() {
        if let Err(error) = worlds::create_held(id, &current, false) {
            let _ = fs::remove_dir_all(base.join(&staged));
            return Err(format!("Nothing was changed, because the backup failed: {error}"));
        }
    }

    for extra in worlds::dimensions_of(&base, &current) {
        fs::remove_dir_all(&extra).map_err(|e| format!("The old world couldn’t be removed: {e}"))?;
    }
    let old = base.join(&current);
    if old.exists() {
        fs::remove_dir_all(&old).map_err(|e| format!("The old world couldn’t be removed: {e}"))?;
    }
    fs::rename(base.join(&staged), &old).map_err(|e| format!("The world couldn’t be put in place: {e}"))?;
    worlds::set_level_name(id, &current)?;
    Ok(current)
}

pub fn datapack(id: &str, source: &Path) -> Result<String, String> {
    let base = server(id)?;
    let packs = base.join(worlds::active_name(id)?).join("datapacks");
    paths::stays_inside(&base, &packs)?;
    let name = name_of(source)?;
    let name = plain(&name)?;
    if !source.exists() {
        return Err("That datapack isn’t there any more. It may have been moved or deleted.".into());
    }
    let target = packs.join(name);
    if target.exists() {
        return Err(format!("A datapack called “{name}” is already there."));
    }
    if source.is_dir() {
        if !source.join("pack.mcmeta").is_file() {
            return Err("That folder isn’t a datapack: it has no pack.mcmeta directly inside it.".into());
        }
        place_folder(source, &target, id)?;
    } else if is_zip(source) {
        fs::create_dir_all(&packs).map_err(|e| e.to_string())?;
        fs::copy(source, &target).map_err(|e| format!("The datapack couldn’t be copied: {e}"))?;
    } else {
        return Err("Pick a .zip file or a folder.".into());
    }
    Ok(name.to_string())
}

pub fn addon(id: &str, folder: &str, source: &Path) -> Result<String, String> {
    let name = name_of(source)?;
    let name = plain(&name)?;
    if !source.exists() {
        return Err("That file isn’t there any more. It may have been moved or deleted.".into());
    }
    if !name.to_lowercase().ends_with(".jar") || !source.is_file() {
        return Err("Pick a .jar file.".into());
    }
    let base = server(id)?;
    let dir = paths::inside(&base, folder)?;
    paths::stays_inside(&base, &dir)?;
    fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    let target = dir.join(name);
    let part = dir.join(format!("{name}.part"));
    let _ = fs::remove_file(&part);
    fs::copy(source, &part).map_err(|e| format!("The file couldn’t be copied: {e}"))?;
    let _ = fs::remove_file(&target);
    fs::rename(&part, &target).map_err(|e| format!("The file couldn’t be saved: {e}"))?;
    Ok(name.to_string())
}

fn is_animated(mime: &str, bytes: &[u8]) -> bool {
    match mime {
        "image/png" => {
            let before_data = bytes.windows(4).position(|w| w == b"IDAT").unwrap_or(bytes.len());
            bytes[..before_data].windows(4).any(|w| w == b"acTL")
        }
        "image/webp" => bytes[..bytes.len().min(256)].windows(4).any(|w| w == b"ANIM"),
        _ => false,
    }
}

pub fn image(source: &Path) -> Result<String, String> {
    use base64::Engine;
    let mime = match source.extension().map(|e| e.to_string_lossy().to_lowercase()).as_deref() {
        Some("png") => "image/png",
        Some("jpg" | "jpeg" | "jfif" | "pjpeg" | "pjp") => "image/jpeg",
        Some("webp") => "image/webp",
        Some("avif") => "image/avif",
        Some("bmp") => "image/bmp",
        Some("ico") => "image/x-icon",
        Some("svg") => "image/svg+xml",
        Some("gif" | "apng" | "mp4" | "webm" | "mov" | "mkv" | "avi" | "m4v" | "wmv" | "flv") => {
            return Err("Server icons can’t move: Minecraft only shows a still picture. Pick a picture, not a GIF or a video.".into())
        }
        _ => return Err("Pick a still picture: png, jpg, webp, avif, bmp, ico or svg.".into()),
    };
    if fs::metadata(source).map_err(|_| "That file couldn’t be read.".to_string())?.len() > 10 * 1024 * 1024 {
        return Err("That picture is over 10 MB.".into());
    }
    let bytes = fs::read(source).map_err(|_| "That file couldn’t be read.".to_string())?;
    if is_animated(mime, &bytes) {
        return Err("That picture is animated. Minecraft only shows a still picture as a server icon.".into());
    }
    Ok(format!("data:{mime};base64,{}", base64::engine::general_purpose::STANDARD.encode(bytes)))
}
