use std::fs;
use std::path::Path;

use super::transfer::{self, Packed};
use super::{download, importer, meta, ops, paths, propfile, zipfiles};

const BEDROCK: &str = "Bedrock servers can’t be moved: their program only runs on the system it was installed for.";

pub fn pack(id: &str, backups: bool) -> Result<Packed, String> {
    if ops::is_running(id)? {
        return Err("Stop the server before moving it, so its files are in one piece.".into());
    }
    if meta::read(id)?.edition == "bedrock" {
        return Err(BEDROCK.into());
    }
    let _kept = super::runtime::reserve(id)?;
    let (token, target) = transfer::reserve()?;
    let written = (|| {
        let fail = |e: String| format!("The server couldn’t be packed: {e}");
        let out = fs::File::create(&target).map_err(|e| fail(e.to_string()))?;
        let mut zip = zip::ZipWriter::new(out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).large_file(true);
        zipfiles::add(&mut zip, &paths::server_dir(id), "server", options)?;
        let saved = paths::backups_dir().join(id);
        if backups && saved.is_dir() {
            zipfiles::add(&mut zip, &saved, "backups", options)?;
        }
        zip.finish().map_err(|e| fail(e.to_string()))?;
        Ok(())
    })();
    if let Err(error) = written {
        let _ = fs::remove_file(&target);
        return Err(error);
    }
    transfer::packed(&token)
}

fn place(from: &Path, to: &Path) -> Result<(), String> {
    if fs::rename(from, to).is_ok() {
        return Ok(());
    }
    let copied = importer::copy_dir(from, to);
    if copied.is_err() {
        let _ = fs::remove_dir_all(to);
    }
    copied
}

fn settle(id: &str, name: &str, port: u16, target: &Path) -> Result<(), String> {
    let mut server = meta::read(id)?;
    if server.edition == "bedrock" {
        return Err(BEDROCK.into());
    }
    let properties = target.join("server.properties");
    let shown = port.to_string();
    let next = port.saturating_add(1).to_string();
    let mut changes = vec![("server-port", shown.as_str())];
    if propfile::get(&properties, "server-portv6").is_some() {
        changes.push(("server-portv6", next.as_str()));
    }
    propfile::set(&properties, &changes)?;
    server.id = id.to_string();
    server.name = name.to_string();
    server.port = port;
    server.provided_java = None;
    server.drive_waiting.clear();
    server.has_icon = target.join("server-icon.png").is_file();
    meta::write(&server)
}

fn bring_backups(from: &Path, into: &Path) -> Result<(), String> {
    fs::create_dir_all(into).map_err(|e| format!("The backups couldn’t be saved: {e}"))?;
    for entry in fs::read_dir(from).map_err(|e| format!("The backups couldn’t be read: {e}"))?.flatten() {
        let goal = into.join(entry.file_name());
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_dir() {
            bring_backups(&entry.path(), &goal)?;
            continue;
        }
        if goal.exists() || !kind.is_file() {
            continue;
        }
        if fs::rename(entry.path(), &goal).is_err() {
            fs::copy(entry.path(), &goal).map_err(|e| format!("A backup couldn’t be saved: {e}"))?;
        }
    }
    Ok(())
}

pub fn receive(token: &str, id: &str, name: &str, port: u16, backups: bool) -> Result<(), String> {
    if !paths::valid_id(id) {
        return Err("That server id isn’t valid.".into());
    }
    if name.is_empty() {
        return Err("Give the server a name.".into());
    }
    if port < 1024 {
        return Err("Choose a port between 1024 and 65535.".into());
    }
    let target = paths::server_dir(id);
    if target.exists() {
        return Err("A server with this id is already here.".into());
    }
    let arrived = transfer::source(id, &format!("upload:{token}/server"))?;
    if !arrived.join("server.json").is_file() {
        return Err("The files that arrived aren’t a Mineshire server.".into());
    }
    fs::create_dir_all(paths::servers_dir()).map_err(|e| e.to_string())?;
    place(&arrived, &target)?;
    let finished = settle(id, name, port, &target).and_then(|()| match transfer::source(id, &format!("upload:{token}/backups")) {
        Ok(saved) if backups => bring_backups(&saved, &paths::backups_dir().join(id)),
        _ => Ok(()),
    });
    match finished {
        Ok(()) => download::server_staying(id),
        Err(_) => {
            let _ = fs::remove_dir_all(&target);
        }
    }
    finished
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_server_that_arrives_keeps_its_files_and_takes_the_new_port() {
        let id = format!("move-test-{:x}", std::process::id());
        let token = format!("{}-in", transfer::fresh_token());
        let landed = paths::cache_dir().join("uploads").join(&token);
        fs::create_dir_all(landed.join("server").join("world")).unwrap();
        fs::create_dir_all(landed.join("backups")).unwrap();
        fs::write(landed.join("server").join("world").join("level.dat"), b"level").unwrap();
        fs::write(landed.join("server").join("server.properties"), "server-port=25565\nmotd=Hi\n").unwrap();
        let json = serde_json::json!({
            "id": "old-0000", "name": "Old", "provider": "paper", "providerName": "Paper", "edition": "java",
            "version": "1.21.4", "createdAt": 1, "port": 25565, "maxPlayers": 20, "memoryGb": 2.0, "jvmArgs": [],
            "launch": { "kind": "java", "args": ["-jar", "server.jar"] }, "javaMajor": 21, "providedJava": 21,
            "restartOnCrash": true, "tunnel": false
        });
        fs::write(landed.join("server").join("server.json"), json.to_string()).unwrap();
        fs::write(landed.join("backups").join("one.zip"), b"zip").unwrap();

        download::server_leaving(&id);
        receive(&token, &id, "Moved", 25570, true).unwrap();
        assert!(!download::target_gone(&paths::server_dir(&id).join("plugins").join("a.jar")));
        let server = meta::read(&id).unwrap();
        assert_eq!((server.id.as_str(), server.name.as_str(), server.port, server.provided_java), (id.as_str(), "Moved", 25570, None));
        let target = paths::server_dir(&id);
        assert_eq!(fs::read(target.join("world").join("level.dat")).unwrap(), b"level");
        assert_eq!(propfile::get(&target.join("server.properties"), "server-port").as_deref(), Some("25570"));
        assert!(paths::backups_dir().join(&id).join("one.zip").is_file());
        assert!(receive(&token, &id, "Again", 25570, false).is_err());

        let _ = fs::remove_dir_all(&target);
        let _ = fs::remove_dir_all(paths::backups_dir().join(&id));
        transfer::discard(&token).unwrap();
    }

    #[test]
    fn a_packed_server_travels_whole_with_its_backups() {
        let from = format!("pack-from-{:x}", std::process::id());
        let to = format!("pack-to-{:x}", std::process::id());
        let source = paths::server_dir(&from);
        fs::create_dir_all(source.join("plugins")).unwrap();
        fs::create_dir_all(paths::backups_dir().join(&from)).unwrap();
        fs::write(source.join("plugins").join("a.jar"), b"jar").unwrap();
        let json = serde_json::json!({
            "id": from, "name": "From", "provider": "paper", "providerName": "Paper", "edition": "java",
            "version": "1.21.4", "createdAt": 1, "port": 25565, "maxPlayers": 20, "memoryGb": 2.0, "jvmArgs": [],
            "launch": { "kind": "java", "args": ["-jar", "server.jar"] }, "javaMajor": 21, "restartOnCrash": true, "tunnel": false
        });
        fs::write(source.join("server.json"), json.to_string()).unwrap();
        fs::write(paths::backups_dir().join(&from).join("b.zip"), b"backup").unwrap();
        fs::create_dir_all(paths::backups_dir().join(&from).join("worlds")).unwrap();
        fs::write(paths::backups_dir().join(&from).join("worlds").join("w.zip"), b"world").unwrap();

        let packed = pack(&from, true).unwrap();
        let token = format!("{}-in", packed.token);
        let mut offset = 0;
        while offset < packed.size {
            let piece = transfer::read(&packed.token, offset).unwrap();
            transfer::write(&token, offset, &piece.data).unwrap();
            offset += piece.length;
        }
        transfer::unpack(&token, Some(packed.size)).unwrap();
        receive(&token, &to, "To", 25566, true).unwrap();
        assert_eq!(fs::read(paths::server_dir(&to).join("plugins").join("a.jar")).unwrap(), b"jar");
        assert_eq!(fs::read(paths::backups_dir().join(&to).join("b.zip")).unwrap(), b"backup");
        assert_eq!(fs::read(paths::backups_dir().join(&to).join("worlds").join("w.zip")).unwrap(), b"world");

        for id in [&from, &to] {
            let _ = fs::remove_dir_all(paths::server_dir(id));
            let _ = fs::remove_dir_all(paths::backups_dir().join(id));
        }
        transfer::discard(&packed.token).unwrap();
        transfer::discard(&token).unwrap();
    }

    #[test]
    fn a_stranger_folder_is_never_taken_as_a_server() {
        assert!(receive("../x", "move-none-0000", "X", 25565, false).is_err());
        assert!(receive("abc", "Bad Id", "X", 25565, false).is_err());
    }
}
