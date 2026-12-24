use super::{reply, Args};
use crate::importer::{self, WorldImport};
use crate::modpack::FetchFile;
use crate::{files, ops, rt, server_move, transfer};
use serde_json::{json, Value};

async fn blocking<T: serde::Serialize + Send + 'static>(work: impl FnOnce() -> Result<T, String> + Send + 'static) -> Result<Value, String> {
    rt::spawn_blocking(work).await.map_err(|e| e.to_string())?.and_then(reply)
}

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    if !matches!(command, "upload_chunk" | "upload_finish" | "upload_discard" | "server_receive" | "files_import" | "import_addon" | "import_datapack" | "import_world" | "files_download_many") {
        return None;
    }
    Some(handle(command, a).await)
}

async fn handle(command: &str, a: &Args) -> Result<Value, String> {
    let text = |key: &str| a.get::<String>(key);
    match command {
        "upload_chunk" => {
            let (token, offset, data) = (text("token")?, a.get::<u64>("offset")?, text("data")?);
            blocking(move || transfer::write(&token, offset, &data)).await
        }
        "upload_finish" => {
            let (token, size) = (text("token")?, a.get::<Option<u64>>("size")?);
            blocking(move || transfer::unpack(&token, size)).await
        }
        "upload_discard" => {
            let token = text("token")?;
            blocking(move || transfer::discard(&token)).await
        }
        "server_receive" => {
            let (token, id, name, port) = (text("token")?, text("id")?, text("name")?, a.get::<u16>("port")?);
            let backups = a.get::<Option<bool>>("backups")?.unwrap_or(false);
            blocking(move || server_move::receive(&token, &id, name.trim(), port, backups)).await
        }
        "files_import" => {
            let (id, into) = (text("id")?, text("folder")?);
            let sources = a
                .get::<Vec<String>>("paths")?
                .iter()
                .map(|given| transfer::source(&id, given).map(|path| path.to_string_lossy().into_owned()))
                .collect::<Result<Vec<_>, _>>()?;
            let guarded = a.get::<Option<bool>>("guarded")?.unwrap_or(false);
            blocking(move || {
                if guarded {
                    for source in &sources {
                        files::launch::check_import(&into, std::path::Path::new(source))?;
                    }
                }
                files::import_into(&id, &into, &sources)
            })
            .await
        }
        "import_addon" => {
            let (id, into) = (text("id")?, text("folder")?);
            let source = transfer::source(&id, &text("path")?)?;
            blocking(move || importer::addon(&id, &into, &source)).await
        }
        "import_datapack" => {
            let id = text("id")?;
            let source = transfer::source(&id, &text("path")?)?;
            blocking(move || importer::datapack(&id, &source)).await
        }
        "import_world" => {
            let id = text("id")?;
            let source = transfer::source(&id, &text("path")?)?;
            let options = WorldImport {
                replace: a.get("replace")?,
                keep_players: a.get("keepPlayers")?,
                activate: a.get("activate")?,
                backup: a.get::<Option<bool>>("backup")?.unwrap_or(false),
            };
            if ops::is_running(&id)? {
                return Err("Stop the server before importing a world.".into());
            }
            blocking(move || importer::world(&id, &source, &options)).await
        }
        _ => {
            let (id, label, wanted) = (text("id")?, text("label")?, a.get::<Vec<FetchFile>>("files")?);
            let tell = |fraction: f64| crate::events::emit("install://fraction", &json!({ "id": id, "label": label, "fraction": fraction }));
            files::save_urls(&id, &label, &wanted, tell).await.and_then(reply)
        }
    }
}
