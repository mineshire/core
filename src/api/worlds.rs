use super::{reply, Args};
use crate::{ops, rt, worlds};
use serde_json::Value;

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    let id = || a.get::<String>("id");
    let text = |key: &str| a.get::<String>(key);
    let running = || id().and_then(|id| ops::is_running(&id));
    Some(match command {
        "world_list" => (|| reply(worlds::list(&id()?)?))(),
        "world_info" => (|| reply(worlds::info(&id()?)?))(),
        "world_active" => (|| reply(worlds::active_name(&id()?)?))(),
        "world_activate" => (|| reply(worlds::activate(&id()?, &text("name")?, running()?)?))(),
        "world_delete" => (|| reply(worlds::delete_with_backup(&id()?, &text("name")?, a.get("backup")?, running()?)?))(),
        "world_new" => (|| reply(worlds::start_over(&id()?, &text("levelType")?, &text("seed")?, a.get("backup")?, running()?)?))(),
        "world_rename" => (|| reply(worlds::rename(&id()?, &text("name")?, &text("newName")?, running()?)?))(),
        "world_duplicate" => match (id(), text("name"), running()) {
            (Ok(id), Ok(name), Ok(running)) => match rt::spawn_blocking(move || worlds::duplicate(&id, &name, running)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => Err(e),
        },
        _ => return None,
    })
}
