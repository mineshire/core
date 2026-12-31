use std::fs;

use super::meta;
use super::{importer, paths, propfile};

pub fn duplicate(from: &str, id: &str, name: &str, port: u16) -> Result<(), String> {
    if !paths::valid_id(id) {
        return Err("That server id isn’t valid.".into());
    }
    if name.is_empty() {
        return Err("Give the copy a name.".into());
    }
    if port < 1024 {
        return Err("Choose a port between 1024 and 65535.".into());
    }
    let mut copy = meta::read(from)?;
    let target = paths::server_dir(id);
    if target.exists() {
        return Err("A server with this id already exists.".into());
    }

    let _copying = super::runtime::copying(from)?;
    let staging = paths::cache_dir().join(format!("duplicate-{id}"));
    let _ = fs::remove_dir_all(&staging);
    let placed = importer::copy_dir(&paths::server_dir(from), &staging).and_then(|_| {
        fs::create_dir_all(paths::servers_dir()).map_err(|e| e.to_string())?;
        fs::rename(&staging, &target).map_err(|e| format!("The copy couldn’t be put in place: {e}"))
    });
    if let Err(error) = placed {
        let _ = fs::remove_dir_all(&staging);
        return Err(error);
    }

    let finished = (|| {
        let properties = target.join("server.properties");
        let shown = port.to_string();
        let next = port.saturating_add(1).to_string();
        let mut changes = vec![("server-port", shown.as_str())];
        if propfile::get(&properties, "server-portv6").is_some() {
            changes.push(("server-portv6", next.as_str()));
        }
        propfile::set(&properties, &changes)?;

        copy.id = id.to_string();
        copy.name = name.to_string();
        copy.port = port;
        copy.created_at = super::runtime::now_ms();
        copy.pinned = false;
        copy.auto_start = false;
        copy.has_icon = target.join("server-icon.png").is_file();
        meta::write(&copy)
    })();
    if finished.is_err() {
        let _ = fs::remove_dir_all(&target);
    }
    finished
}
