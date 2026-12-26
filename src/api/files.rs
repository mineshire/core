use super::{reply, Args};
use crate::{files, zipfiles};
use serde_json::Value;

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    let id = || a.get::<String>("id");
    let text = |key: &str| a.get::<String>(key);
    Some(match command {
        "files_search" => match (id(), text("query")) {
            (Ok(id), Ok(query)) => match crate::rt::spawn_blocking(move || files::search(&id, &query)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "files_list" => (|| reply(files::list(&id()?, &text("path")?)?))(),
        "files_read" => (|| reply(files::read_text(&id()?, &text("path")?, a.get("maxMb")?)?))(),
        "files_history" => (|| reply(files::history::list(&id()?, &text("path")?)?))(),
        "files_history_read" => (|| reply(files::history::read(&id()?, &text("path")?, &text("name")?, a.get("maxMb")?)?))(),
        "files_read_image" => (|| reply(files::read_image(&id()?, &text("path")?)?))(),
        "files_write" => (|| {
            let (id, path, content) = (id()?, text("path")?, text("content")?);
            if a.get::<Option<bool>>("guarded")?.unwrap_or(false) {
                files::launch::check_write(&id, &path, &content)?;
            }
            reply(files::write_text(&id, &path, &content)?)
        })(),
        "files_delete" => (|| reply(files::delete(&id()?, &text("path")?)?))(),
        "files_download" => match (id(), text("url"), text("folder"), text("file"), a.get::<Option<String>>("sha1"), a.get::<Option<String>>("sha256")) {
            (Ok(id), Ok(url), Ok(folder), Ok(file), Ok(sha1), Ok(sha256)) => {
                files::save_url(&id, &url, &folder, &file, sha1.as_deref(), sha256.as_deref()).await.and_then(|_| reply(()))
            }
            (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), ..) | (_, _, _, Err(e), ..) | (.., Err(e), _) | (.., Err(e)) => Err(e),
        },
        "files_create" => (|| reply(files::create(&id()?, &text("folder")?, &text("name")?, a.get("isDir")?)?))(),
        "files_zip" => match (id(), text("folder"), a.get::<Vec<String>>("names")) {
            (Ok(id), Ok(folder), Ok(names)) => match crate::rt::spawn_blocking(move || zipfiles::zip_entries(&id, &folder, &names)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => Err(e),
        },
        "files_rename" => (|| reply(files::rename(&id()?, &text("path")?, &text("newName")?)?))(),
        "files_move" => (|| reply(files::move_into(&id()?, &text("path")?, &text("folder")?)?))(),
        "files_addon_list" => (|| {
            let ext = text("ext")?;
            if ext != ".jar" && ext != ".zip" {
                return Err("Only .jar and .zip files can be listed.".to_string());
            }
            reply(files::list_addons(&id()?, &text("folder")?, &ext)?)
        })(),
        "files_addon_hash" => (|| reply(files::hash_addons(&id()?, &text("folder")?, &a.get::<Vec<String>>("names")?)?))(),
        "files_addon_fingerprints" => (|| reply(files::fingerprint_addons(&id()?, &text("folder")?, &a.get::<Vec<String>>("names")?)?))(),
        "logs_list" => (|| reply(files::list_logs(&id()?)?))(),
        "logs_read" => (|| reply(files::read_log(&id()?, &text("path")?)?))(),
        "logs_delete" => (|| reply(files::delete_log(&id()?, &text("path")?)?))(),
        "logs_clear" => (|| reply(files::clear_logs(&id()?, a.get("withCrashes")?)?))(),
        "pack_files_read" => (|| reply(files::read_pack_files(&id()?, &text("folder")?)?))(),
        "pack_files_write" => (|| reply(files::write_pack_files(&id()?, &text("folder")?)?))(),
        "addon_records_read" => (|| reply(files::read_records(&id()?)?))(),
        "addon_records_write" => (|| reply(files::write_records(&id()?, &text("content")?)?))(),
        "addon_records_set_aside" => (|| reply(files::set_aside_records(&id()?)?))(),
        _ => return None,
    })
}
