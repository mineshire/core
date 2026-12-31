use serde::Serialize;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;
use crate::host::Host;

use super::paths;
use super::meta;

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
pub struct Backup {
    pub server_id: String,
    pub file: String,
    pub size: u64,
    pub created: u64,
}

fn plain(file: &str) -> Result<&str, String> {
    let bad = |c: char| c.is_control() || matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|');
    if file.is_empty() || file == "." || file == ".." || file.chars().any(bad) {
        return Err("That backup doesn’t exist.".into());
    }
    Ok(file)
}

pub fn resolve(server_id: &str, file: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(server_id) {
        return Err("Unknown server.".into());
    }
    Ok(paths::backups_dir().join(server_id).join(plain(file)?))
}

pub fn list() -> Vec<Backup> {
    let mut all: Vec<Backup> = Vec::new();
    let Ok(servers) = fs::read_dir(paths::backups_dir()) else { return all };
    for server in servers.flatten() {
        let server_id = server.file_name().to_string_lossy().into_owned();
        if !paths::valid_id(&server_id) {
            continue;
        }
        let Ok(files) = fs::read_dir(server.path()) else { continue };
        for file in files.flatten() {
            let path = file.path();
            if path.extension().is_none_or(|e| e != "zip") {
                continue;
            }
            let meta = file.metadata();
            all.push(Backup {
                server_id: server_id.clone(),
                file: file.file_name().to_string_lossy().into_owned(),
                size: meta.as_ref().map(|m| m.len()).unwrap_or(0),
                created: meta
                    .and_then(|m| m.modified())
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64),
            });
        }
    }
    all.sort_by_key(|b| std::cmp::Reverse(b.created));
    all
}

fn collect(dir: &Path, files: &mut Vec<PathBuf>) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() || entry.file_name() == "session.lock" {
            continue;
        }
        if kind.is_dir() {
            collect(&entry.path(), files);
        } else if kind.is_file() {
            files.push(entry.path());
        }
    }
}

pub async fn create(app: Host, server_id: String, running: bool, protect: Option<String>, local_only: bool) -> Result<Backup, String> {
    if !paths::valid_id(&server_id) {
        return Err("Unknown server.".into());
    }
    let source = paths::server_dir(&server_id);
    if !source.is_dir() {
        return Err("That server no longer exists.".into());
    }
    let _copying = if running { None } else { Some(super::runtime::copying(&server_id)?) };
    let paused = if running {
        let id = server_id.clone();
        crate::rt::spawn_blocking(move || super::live_save::pause(&id)).await.map_err(|e| e.to_string())??
    } else {
        None
    };
    let mut files: Vec<PathBuf> = Vec::new();
    collect(&source, &mut files);
    if files.is_empty() {
        return Err("There is nothing to back up yet.".into());
    }

    let stamp = crate::runtime::now_ms();
    let file = format!("{stamp}.zip");
    let mut missed = None;
    let cloud = super::drive_queue::cloud(&server_id);
    if !local_only && protect.is_none() && super::drive_queue::destination(&server_id).is_ok_and(|to| to == "drive") && super::cloud::ready(cloud) && cloud.streams() {
        let _hold = super::cloud::hold(&server_id).ok_or("This server is already being backed up.")?;
        if paused.is_none() && super::runtime::Runtime::global().slot(&server_id).status() != super::runtime::Status::Stopped {
            return Err("Stop the server before backing it up.".into());
        }
        match super::cloud::send_folder(cloud, &server_id, &file, source.clone(), files.clone()).await {
            Ok(size) => {
                super::cloud::done(cloud, &server_id, &file, None);
                return Ok(Backup { server_id, file, size, created: stamp });
            }
            Err(error) => {
                eprintln!("{}: {error}", cloud.name());
                missed = Some(error);
            }
        }
    }
    let dest = paths::backups_dir().join(&server_id).join(&file);
    fs::create_dir_all(dest.parent().unwrap()).map_err(|e| e.to_string())?;
    let total = files.len();
    let name = dest.to_string_lossy().into_owned();
    let key = server_id.clone();

    let partial = dest.with_extension("zip.part");
    let (writing, whole) = (partial.clone(), dest);
    let _protected = super::download::protected();
    crate::rt::spawn_blocking(move || -> Result<(), String> {
        let out = fs::File::create(&writing).map_err(|e| format!("The backup couldn’t be written: {e}"))?;
        let mut zip = zip::ZipWriter::new(out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for (index, path) in files.iter().enumerate() {
            let relative = path.strip_prefix(&source).map_err(|e| e.to_string())?.to_string_lossy().replace('\\', "/");
            let Some(mut input) = paths::open_if_there(path).map_err(|e| format!("“{relative}” couldn’t be read: {e}"))? else { continue };
            let large = input.metadata().map(|m| m.len() > u64::from(u32::MAX)).unwrap_or(false);
            zip.start_file(&relative, options.large_file(large)).map_err(|e| format!("The backup couldn’t be written: {e}"))?;
            std::io::copy(&mut input, &mut zip).map_err(|e| format!("The backup couldn’t be written: {e}"))?;
            let _ = app.emit(
                "backup://progress",
                serde_json::json!({ "serverId": key, "fraction": (index + 1) as f64 / total as f64 }),
            );
        }
        zip.finish().map_err(|e| format!("The backup couldn’t be finished: {e}"))?;
        fs::rename(&writing, &whole).map_err(|e| format!("The backup couldn’t be finished: {e}"))
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|done| done)
    .inspect_err(|_| {
        let _ = fs::remove_file(&partial);
    })?;
    drop(paused);

    let size = fs::metadata(&name).map(|m| m.len()).unwrap_or(0);
    crate::performance::record::note(&server_id, "backup", "");
    prune(&server_id, protect.as_deref());
    if !local_only && protect.is_none() {
        crate::hooks::backup_made(server_id.clone(), file.clone(), missed.is_some());
    }
    if let Some(error) = missed {
        let kept = format!("The backup couldn’t go straight to {}, so it was saved next to the server instead. {error}", cloud.name());
        super::cloud::done(cloud, &server_id, &file, Some(&kept));
    }
    Ok(Backup { server_id, file, size, created: stamp })
}

fn holds_server(archive: &Path, server_id: &str) -> Result<(), String> {
    let unreadable = || "That backup doesn’t hold a server that can be brought back.".to_string();
    let opened = fs::File::open(archive).map_err(|e| format!("The backup couldn’t be opened: {e}"))?;
    let mut zip = zip::ZipArchive::new(opened).map_err(|e| format!("That backup isn’t a valid zip file. ({e})"))?;
    let entry = zip.by_name("server.json").map_err(|_| unreadable())?;
    let mut text = String::new();
    entry.take(1024 * 1024).read_to_string(&mut text).map_err(|_| unreadable())?;
    let found: meta::ServerMeta = serde_json::from_str(&text).map_err(|_| unreadable())?;
    if found.id == server_id {
        Ok(())
    } else {
        Err(unreadable())
    }
}

pub async fn restore(server_id: String, file: &str, running: bool) -> Result<super::restore::Stats, String> {
    if running {
        return Err("Stop the server before restoring a backup.".into());
    }
    let archive = resolve(&server_id, file)?;
    if !archive.is_file() {
        return Err("That backup doesn’t exist.".into());
    }
    if super::cloud::busy(&server_id) {
        return Err("This server is being backed up. Restore it when the backup is done.".into());
    }
    let _kept = super::runtime::reserve(&server_id)?;
    let target = paths::server_dir(&server_id);
    let recreated = !target.is_dir();
    if recreated {
        holds_server(&archive, &server_id)?;
        fs::create_dir_all(&target).map_err(|e| format!("The server folder couldn’t be made: {e}"))?;
    }
    let trash = target.with_extension("restoring");
    let folder = target.clone();
    let _protected = super::download::protected();
    let result = crate::rt::spawn_blocking(move || super::restore::apply(&archive, &target, &trash))
        .await
        .map_err(|e| format!("The backup couldn’t be restored: {e}"))?
        .map_err(|e| format!("The backup couldn’t be restored: {e}"));
    if recreated {
        if result.is_ok() {
            super::download::server_staying(&server_id);
        } else {
            let _ = fs::remove_dir_all(&folder);
        }
    }
    result
}

pub fn delete(server_id: &str, file: &str) -> Result<(), String> {
    let archive = resolve(server_id, file)?;
    if !archive.is_file() {
        return Err("That backup doesn’t exist.".into());
    }
    fs::remove_file(&archive).map_err(|e| format!("The backup couldn’t be deleted: {e}"))?;
    super::drive_queue::follow(server_id, file, None);
    Ok(())
}

pub fn prune(server_id: &str, protect: Option<&str>) {
    let keep = meta::read(server_id).ok().and_then(|m| m.backup_keep).unwrap_or(0);
    if keep < 1 {
        return;
    }
    let mut own: Vec<Backup> = list().into_iter().filter(|b| b.server_id == server_id).collect();
    own.reverse();
    if own.len() > keep as usize {
        let surplus = own.len() - keep as usize;
        for old in own.iter().filter(|b| Some(b.file.as_str()) != protect).take(surplus) {
            let _ = delete(server_id, &old.file);
        }
    }
}

pub fn rename(server_id: &str, file: &str, new_name: &str) -> Result<String, String> {
    let archive = resolve(server_id, file)?;
    if !archive.is_file() {
        return Err("That backup doesn’t exist.".into());
    }
    let name = backup_name(new_name)?;
    let dest = archive.with_file_name(&name);
    let same_file = matches!((fs::canonicalize(&archive), fs::canonicalize(&dest)), (Ok(a), Ok(b)) if a == b);
    if dest.exists() && !same_file {
        return Err(format!("“{name}” already exists here."));
    }
    fs::rename(&archive, &dest).map_err(|e| format!("Couldn’t rename it: {e}"))?;
    super::drive_queue::follow(server_id, file, Some(&name));
    Ok(name)
}

fn backup_name(name: &str) -> Result<String, String> {
    let name = name.trim();
    let bad = name.is_empty()
        || name == "."
        || name == ".."
        || name.len() > 64
        || name.chars().any(|c| matches!(c, '/' | '\\' | ':' | '*' | '?' | '"' | '<' | '>' | '|'))
        || !name.to_lowercase().ends_with(".zip");
    if bad {
        return Err("Names end in .zip and can’t contain / \\ : * ? \" < > |".into());
    }
    Ok(name.to_string())
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    fn zip_with(path: &Path, files: &[(&str, &str)]) {
        let mut writer = zip::ZipWriter::new(fs::File::create(path).unwrap());
        let options = zip::write::SimpleFileOptions::default();
        for (name, body) in files {
            writer.start_file(*name, options).unwrap();
            writer.write_all(body.as_bytes()).unwrap();
        }
        writer.finish().unwrap();
    }

    fn server_json(id: &str) -> String {
        serde_json::json!({
            "id": id, "name": "Survival", "provider": "paper", "providerName": "Paper", "edition": "java",
            "version": "1.21", "createdAt": 1, "port": 25565, "maxPlayers": 20, "memoryGb": 2.0, "jvmArgs": [],
            "launch": { "kind": "java", "args": ["-jar", "server.jar"] }, "javaMajor": 21, "restartOnCrash": false
        })
        .to_string()
    }

    #[test]
    fn the_drive_queue_follows_a_renamed_or_deleted_backup() {
        let id = format!("queue-test-{}", std::process::id());
        let _ = fs::remove_dir_all(paths::server_dir(&id));
        fs::create_dir_all(paths::server_dir(&id)).unwrap();
        fs::create_dir_all(paths::backups_dir().join(&id)).unwrap();
        let mut server: meta::ServerMeta = serde_json::from_str(&server_json(&id)).unwrap();
        server.backup_to = "drive".into();
        meta::write(&server).unwrap();
        fs::write(resolve(&id, "one.zip").unwrap(), b"zip").unwrap();
        crate::drive_queue::queue(&id, "one.zip");

        rename(&id, "one.zip", "two.zip").unwrap();
        assert_eq!(meta::read(&id).unwrap().drive_waiting, ["two.zip"]);
        delete(&id, "two.zip").unwrap();
        assert!(meta::read(&id).unwrap().drive_waiting.is_empty());

        fs::remove_dir_all(paths::server_dir(&id)).unwrap();
        fs::remove_dir_all(paths::backups_dir().join(&id)).unwrap();
    }

    #[test]
    fn a_backup_appears_only_once_it_is_whole() {
        let id = format!("whole-test-{}", std::process::id());
        let _ = fs::remove_dir_all(paths::server_dir(&id));
        let _ = fs::remove_dir_all(paths::backups_dir().join(&id));
        fs::create_dir_all(paths::server_dir(&id)).unwrap();
        fs::write(paths::server_dir(&id).join("server.json"), server_json(&id)).unwrap();
        let held = || fs::read_dir(paths::backups_dir().join(&id)).unwrap().map(|e| e.unwrap().file_name().to_string_lossy().into_owned()).collect::<Vec<_>>();

        let made = crate::rt::block_on(create(crate::host::Host, id.clone(), false, Some("kept.zip".into()), false)).unwrap();
        assert_eq!(held(), std::slice::from_ref(&made.file));

        #[cfg(unix)]
        {
            use std::os::unix::fs::PermissionsExt;
            delete(&id, &made.file).unwrap();
            let locked = paths::server_dir(&id).join("locked");
            fs::write(&locked, b"x").unwrap();
            fs::set_permissions(&locked, fs::Permissions::from_mode(0o000)).unwrap();
            if fs::File::open(&locked).is_err() {
                assert!(crate::rt::block_on(create(crate::host::Host, id.clone(), false, Some("kept.zip".into()), false)).is_err());
                assert!(held().is_empty());
            }
        }

        fs::remove_dir_all(paths::server_dir(&id)).unwrap();
        fs::remove_dir_all(paths::backups_dir().join(&id)).unwrap();
    }

    #[test]
    fn a_backup_of_a_server_can_bring_it_back() {
        let dir = std::env::temp_dir().join(format!("mineshire-holds-server-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        let good = dir.join("good.zip");
        zip_with(&good, &[("server.json", &server_json("abc-1")), ("world/level.dat", "x")]);
        assert!(holds_server(&good, "abc-1").is_ok());
        assert!(holds_server(&good, "other").is_err());
        let without = dir.join("without.zip");
        zip_with(&without, &[("world/level.dat", "x")]);
        assert!(holds_server(&without, "abc-1").is_err());
        let damaged = dir.join("damaged.zip");
        zip_with(&damaged, &[("server.json", "not json")]);
        assert!(holds_server(&damaged, "abc-1").is_err());
        let _ = fs::remove_dir_all(&dir);
    }
}
