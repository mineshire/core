use super::{reply, Args};
use crate::host::Host;
use crate::{files, ops, rt, server_export, server_move, transfer, worlds};
use serde_json::Value;
use std::fs;

async fn blocking<T: serde::Serialize + Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Value, String> {
    rt::spawn_blocking(work).await.map_err(|e| e.to_string())?.and_then(reply)
}

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    if !matches!(command, "download_read" | "server_export" | "server_pack" | "world_export" | "files_pack" | "world_find_pack" | "world_stash_pack") {
        return None;
    }
    Some(handle(command, a).await)
}

async fn handle(command: &str, a: &Args) -> Result<Value, String> {
    let text = |key: &str| a.get::<String>(key);
    match command {
        "download_read" => {
            let (token, offset) = (text("token")?, a.get::<u64>("offset")?);
            blocking(move || transfer::read(&token, offset)).await
        }
        "server_export" => {
            let id = text("id")?;
            let running = ops::is_running(&id)?;
            let (token, target) = transfer::reserve()?;
            server_export::run(Host, id, target.to_string_lossy().into_owned(), running).await?;
            reply(transfer::packed(&token)?)
        }
        "server_pack" => {
            let (id, backups) = (text("id")?, a.get::<Option<bool>>("backups")?.unwrap_or(false));
            blocking(move || server_move::pack(&id, backups)).await
        }
        "world_export" => {
            let (id, name) = (text("id")?, text("name")?);
            let running = ops::is_running(&id)?;
            blocking(move || {
                let (token, target) = transfer::reserve()?;
                worlds::export(&id, &name, &target.to_string_lossy(), running)?;
                transfer::packed(&token)
            })
            .await
        }
        "files_pack" => {
            let id = text("id")?;
            let sources = a
                .get::<Vec<String>>("paths")?
                .iter()
                .map(|path| files::path_of(&id, path).map(|real| real.to_string_lossy().into_owned()))
                .collect::<Result<Vec<_>, _>>()?;
            blocking(move || transfer::pack(&sources)).await
        }
        "world_find_pack" => {
            let source = transfer::source(&text("id")?, &text("path")?)?;
            blocking(move || worlds::find_pack(&source)).await
        }
        _ => {
            let (id, entry) = (text("id")?, text("entry")?);
            let source = transfer::source(&id, &text("path")?)?;
            blocking(move || {
                let stashed = worlds::stash_pack(&source, &entry, &id)?;
                let (token, target) = transfer::reserve()?;
                let copied = fs::copy(stashed, target).map_err(|e| format!("The resource pack couldn’t be read: {e}"));
                worlds::drop_pack(&id);
                copied?;
                transfer::packed(&token)
            })
            .await
        }
    }
}
