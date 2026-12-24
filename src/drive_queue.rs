use serde_json::json;

use super::cloud::Cloud;
use super::{backups, events, meta};

pub fn destination(id: &str) -> Result<String, String> {
    let to = meta::read(id)?.backup_to;
    Ok(if to.is_empty() { "computer".into() } else { to })
}

pub fn cloud(id: &str) -> Cloud {
    meta::read(id).ok().and_then(|server| Cloud::parse(&server.backup_cloud).ok()).unwrap_or(Cloud::Drive)
}

pub fn set_destination(id: &str, to: &str, cloud: Option<&str>) -> Result<String, String> {
    if !matches!(to, "computer" | "both" | "drive") {
        return Err("Choose this computer, a cloud, or both.".into());
    }
    let cloud = cloud.map(Cloud::parse).transpose()?;
    let _turn = meta::turn();
    let mut server = meta::read(id)?;
    server.backup_to = to.to_string();
    if let Some(cloud) = cloud {
        server.backup_cloud = if cloud == Cloud::Drive { String::new() } else { cloud.key().to_string() };
    }
    meta::write(&server)?;
    Ok(to.to_string())
}

pub fn queue(id: &str, file: &str) {
    let _turn = meta::turn();
    let Ok(mut server) = meta::read(id) else { return };
    if !matches!(server.backup_to.as_str(), "both" | "drive") || server.drive_waiting.iter().any(|waiting| waiting == file) {
        return;
    }
    server.drive_waiting.push(file.to_string());
    if meta::write(&server).is_ok() {
        events::emit("backup://waiting", &json!({ "serverId": id, "file": file }));
    }
}

pub fn follow(id: &str, file: &str, now: Option<&str>) {
    let _turn = meta::turn();
    let Ok(mut server) = meta::read(id) else { return };
    let Some(at) = server.drive_waiting.iter().position(|waiting| waiting == file) else { return };
    match now {
        Some(name) => server.drive_waiting[at] = name.to_string(),
        None => {
            server.drive_waiting.remove(at);
        }
    }
    let _ = meta::write(&server);
}

pub fn waiting() -> Vec<(String, String)> {
    meta::list()
        .into_iter()
        .filter(|server| matches!(server.backup_to.as_str(), "both" | "drive"))
        .flat_map(|server| server.drive_waiting.into_iter().map(move |file| (server.id.clone(), file)))
        .filter(|(id, file)| backups::resolve(id, file).is_ok_and(|path| path.is_file()))
        .collect()
}

pub fn done(id: &str, file: &str) -> Result<(), String> {
    let turn = meta::turn();
    let mut server = meta::read(id)?;
    let queued = server.drive_waiting.iter().any(|waiting| waiting == file);
    if !queued {
        return Ok(());
    }
    server.drive_waiting.retain(|waiting| waiting != file);
    meta::write(&server)?;
    drop(turn);
    if server.backup_to == "drive" {
        backups::delete(id, file)?;
    }
    Ok(())
}
