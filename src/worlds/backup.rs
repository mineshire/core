use super::manage::{folders_of, require_world, zip_folder};
use super::*;
use std::time::UNIX_EPOCH;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct WorldBackup {
    pub server_id: String,
    pub file: String,
    pub size: u64,
    pub created: u64,
}

fn folder_of(server_id: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(server_id) {
        return Err("Unknown server.".into());
    }
    Ok(paths::backups_dir().join(server_id).join("worlds"))
}

fn file_safe(text: &str) -> String {
    let cleaned: String = text
        .chars()
        .map(|c| if c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|') { '_' } else { c })
        .collect();
    let cleaned = cleaned.trim().trim_matches('.').trim();
    cleaned.chars().take(40).collect::<String>().trim().to_string()
}

pub(super) fn file_name(server: &str, stamp: &str, world: &str) -> String {
    let server = file_safe(server);
    let server = if server.is_empty() { "server".to_string() } else { server };
    let world = file_safe(world);
    let world = if world.is_empty() { "world".to_string() } else { world };
    format!("{server}-{stamp}-{world}")
}

fn free_name(dir: &Path, stem: &str) -> String {
    let mut n = 1;
    loop {
        let name = if n == 1 { format!("{stem}.zip") } else { format!("{stem} ({n}).zip") };
        if !dir.join(&name).exists() {
            return name;
        }
        n += 1;
    }
}

fn entry(server_id: &str, path: &Path) -> Option<WorldBackup> {
    if path.extension().is_none_or(|e| e != "zip") {
        return None;
    }
    let meta = fs::metadata(path).ok()?;
    Some(WorldBackup {
        server_id: server_id.to_string(),
        file: path.file_name()?.to_string_lossy().into_owned(),
        size: meta.len(),
        created: meta.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_millis() as u64),
    })
}

pub fn list_backups() -> Vec<WorldBackup> {
    let mut all = Vec::new();
    let Ok(servers) = fs::read_dir(paths::backups_dir()) else { return all };
    for server in servers.flatten() {
        let server_id = server.file_name().to_string_lossy().into_owned();
        if !paths::valid_id(&server_id) {
            continue;
        }
        let Ok(files) = fs::read_dir(server.path().join("worlds")) else { continue };
        all.extend(files.flatten().filter_map(|file| entry(&server_id, &file.path())));
    }
    all.sort_by_key(|b| std::cmp::Reverse(b.created));
    all
}

pub fn create(id: &str, name: &str, running: bool) -> Result<WorldBackup, String> {
    let _copying = if running { None } else { Some(crate::runtime::copying(id)?) };
    create_held(id, name, running)
}

pub(crate) fn create_held(id: &str, name: &str, running: bool) -> Result<WorldBackup, String> {
    let base = dir(id)?;
    require_world(&base, name)?;
    let paused = if running { crate::live_save::pause(id)? } else { None };
    let server = super::super::meta::read(id).map(|m| m.name).unwrap_or_default();
    let stamp = chrono::Local::now().format("%Y-%m-%d_%H-%M-%S").to_string();
    let target = folder_of(id)?;
    fs::create_dir_all(&target).map_err(|e| format!("The backup couldn’t be written: {e}"))?;
    let dest = target.join(free_name(&target, &file_name(&server, &stamp, name)));
    let partial = dest.with_extension("zip.part");
    let _protected = super::super::download::protected();
    let result = zip_folder(&folders_of(&base, name), &partial)
        .and_then(|()| fs::rename(&partial, &dest).map_err(|e| format!("The backup couldn’t be written: {e}")));
    drop(paused);
    if let Err(error) = result {
        let _ = fs::remove_file(&partial);
        return Err(error);
    }
    crate::performance::record::note(id, "world-backup", name);
    entry(id, &dest).ok_or_else(|| "The backup couldn’t be written.".to_string())
}

fn resolve(id: &str, file: &str) -> Result<PathBuf, String> {
    let bad = |c: char| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
    if file.is_empty() || file == "." || file == ".." || file.chars().any(bad) {
        return Err("That backup doesn’t exist.".into());
    }
    Ok(folder_of(id)?.join(file))
}

pub fn delete_backup(id: &str, file: &str) -> Result<(), String> {
    let archive = resolve(id, file)?;
    if !archive.is_file() {
        return Err("That backup doesn’t exist.".into());
    }
    fs::remove_file(&archive).map_err(|e| format!("The backup couldn’t be deleted: {e}"))
}

pub fn restore(id: &str, file: &str, running: bool) -> Result<Vec<String>, String> {
    if running {
        return Err("Stop the server before restoring a world.".into());
    }
    let archive = resolve(id, file)?;
    if !archive.is_file() {
        return Err("That backup doesn’t exist.".into());
    }
    let base = dir(id)?;
    let _kept = crate::runtime::reserve(id)?;
    let staging = base.join(".mineshire-world-restore");
    let _protected = super::super::download::protected();
    let _ = fs::remove_dir_all(&staging);
    let result = unpack_folders(&archive, &base, &staging);
    let _ = fs::remove_dir_all(&staging);
    result
}

pub(super) fn unpack_folders(archive: &Path, base: &Path, staging: &Path) -> Result<Vec<String>, String> {
    let fail = |e: String| format!("The world couldn’t be restored: {e}");
    let opened = fs::File::open(archive).map_err(|e| fail(e.to_string()))?;
    let mut zip = zip::ZipArchive::new(opened).map_err(|e| fail(e.to_string()))?;
    super::super::download::vet_zip(&mut zip)?;
    fs::create_dir_all(staging).map_err(|e| fail(e.to_string()))?;
    let mut tops: Vec<String> = Vec::new();
    for index in 0..zip.len() {
        let mut item = zip.by_index(index).map_err(|e| fail(e.to_string()))?;
        let relative = item.enclosed_name().ok_or_else(|| fail("the backup holds a file with an unsafe path".into()))?;
        let top = relative.components().next().map(|c| c.as_os_str().to_string_lossy().into_owned()).unwrap_or_default();
        if top.is_empty() {
            continue;
        }
        if !tops.contains(&top) {
            tops.push(top);
        }
        let out = staging.join(&relative);
        paths::stays_inside(staging, &out)?;
        if item.is_dir() {
            fs::create_dir_all(&out).map_err(|e| fail(e.to_string()))?;
            continue;
        }
        if let Some(parent) = out.parent() {
            fs::create_dir_all(parent).map_err(|e| fail(e.to_string()))?;
        }
        let mut file = fs::File::create(&out).map_err(|e| fail(e.to_string()))?;
        super::super::download::copy_entry(&mut item, &mut file).map_err(|e| fail(e.to_string()))?;
    }
    if tops.is_empty() {
        return Err(fail("the backup is empty".into()));
    }
    let mut aside: Vec<(PathBuf, PathBuf)> = Vec::new();
    let undo = |aside: &[(PathBuf, PathBuf)], placed: &[PathBuf]| {
        for path in placed {
            let _ = fs::remove_dir_all(path);
        }
        for (original, parked) in aside {
            let _ = fs::rename(parked, original);
        }
    };
    let mut placed: Vec<PathBuf> = Vec::new();
    for top in &tops {
        let live = base.join(plain(top)?);
        if live.exists() {
            let parked = staging.join(format!(".replaced-{top}"));
            if let Err(error) = fs::rename(&live, &parked) {
                undo(&aside, &placed);
                return Err(fail(error.to_string()));
            }
            aside.push((live.clone(), parked));
        }
        if let Err(error) = fs::rename(staging.join(top), &live) {
            undo(&aside, &placed);
            return Err(fail(error.to_string()));
        }
        placed.push(live);
    }
    Ok(tops)
}
