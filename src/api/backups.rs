use super::{reply, Args};
use crate::{backups, cloud, drive_queue, ops, rt, schedule, worlds};
use serde_json::Value;

fn named(a: &Args) -> Result<cloud::Cloud, String> {
    cloud::Cloud::parse(a.get::<Option<String>>("cloud")?.as_deref().unwrap_or_default())
}

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    let id = || a.get::<String>("id");
    let text = |key: &str| a.get::<String>(key);
    Some(match command {
        "backup_list" => reply(backups::list()),
        "backup_create" => match (id(), a.get::<Option<String>>("protect"), a.get::<Option<bool>>("localOnly")) {
            (Ok(id), Ok(protect), Ok(local)) => match ops::is_running(&id) {
                Ok(running) => backups::create(crate::host::Host, id, running, protect, local.unwrap_or(false)).await.and_then(reply),
                Err(e) => Err(e),
            },
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => Err(e),
        },
        "backup_restore" => match (id(), text("file")) {
            (Ok(id), Ok(file)) => match ops::is_running(&id) {
                Ok(running) => backups::restore(id, &file, running).await.and_then(reply),
                Err(e) => Err(e),
            },
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "backup_delete" => (|| reply(backups::delete(&id()?, &text("file")?)?))(),
        "backup_rename" => (|| reply(backups::rename(&id()?, &text("file")?, &text("newName")?)?))(),
        "backup_keep" => (|| reply(crate::meta::read(&id()?)?.backup_keep))(),
        "backup_set_keep" => (|| reply(ops::set_backup_keep(&id()?, a.get("keep")?)?))(),
        "backup_to" => (|| reply(drive_queue::destination(&id()?)?))(),
        "backup_set_to" => (|| reply(drive_queue::set_destination(&id()?, &text("to")?, a.get::<Option<String>>("cloud")?.as_deref())?))(),
        "backup_cloud" => (|| reply(drive_queue::cloud(&id()?).key()))(),
        "backup_send" => match (id(), text("file"), named(a)) {
            (Ok(id), Ok(file), Ok(cloud)) => cloud::send_file(cloud, &id, &file, false).await.and_then(reply),
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => Err(e),
        },
        "backup_fetch" => match (id(), text("driveId"), text("file"), text("accessToken"), named(a)) {
            (Ok(id), Ok(drive_id), Ok(file), Ok(token), Ok(cloud)) => cloud::fetch::fetch(cloud, &id, &drive_id, &file, &token).await.and_then(reply),
            (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), ..) | (_, _, _, Err(e), _) | (.., Err(e)) => Err(e),
        },
        "world_backup_list" => reply(worlds::list_backups()),
        "world_backup_delete" => (|| reply(worlds::delete_backup(&id()?, &text("file")?)?))(),
        "world_backup_create" => match (id(), a.get::<Option<String>>("name")) {
            (Ok(id), Ok(name)) => {
                let work = move || {
                    let running = ops::is_running(&id)?;
                    let name = match name {
                        Some(name) => name,
                        None => worlds::active_name(&id)?,
                    };
                    worlds::create(&id, &name, running)
                };
                match rt::spawn_blocking(work).await {
                    Ok(done) => done.and_then(reply),
                    Err(e) => Err(e.to_string()),
                }
            }
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "world_backup_restore" => match (id(), text("file")) {
            (Ok(id), Ok(file)) => match rt::spawn_blocking(move || worlds::restore(&id, &file, ops::is_running(&id)?)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "schedule_list" => (|| reply(schedule::list(&id()?)?))(),
        "schedule_set" => (|| reply(schedule::set(&id()?, a.get("entry")?)?))(),
        "schedule_delete" => (|| reply(schedule::delete(&id()?, &text("scheduleId")?)?))(),
        _ => return None,
    })
}
