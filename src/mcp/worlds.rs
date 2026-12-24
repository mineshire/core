use serde_json::{json, Value};

use super::permissions::Permission::{Read, Worlds};
use super::tool::{done, opt, optional_text, req, text, tool, Tool, ID};
use crate::{ops, worlds};

const NAME: super::tool::Arg = req("name", "string", "The world’s folder name, as listed by list_worlds.");

pub const TOOLS: &[Tool] = &[
    tool("list_worlds", Read, "Lists the worlds saved in a server with their size, kind and which one the server starts.", &[ID]),
    tool("list_world_backups", Read, "Lists the saved backups of single worlds.", &[]),
    tool("switch_world", Worlds, "Makes another saved world the one the server starts. The server has to be stopped.", &[ID, NAME]),
    tool("new_world", Worlds, "Starts over with a fresh world: backs up the current one, clears it and sets the type and seed. The server has to be stopped.", &[ID, opt("levelType", "string", "normal, flat, large_biomes or amplified. Default normal."), opt("seed", "string", "A seed. Empty for a random one.")]),
    tool("delete_world", Worlds, "Backs up a world, then deletes it. Never the active world, and only while the server is stopped.", &[ID, NAME]),
    tool("duplicate_world", Worlds, "Copies a world under a new name.", &[ID, NAME]),
    tool("rename_world", Worlds, "Renames a saved world.", &[ID, NAME, req("newName", "string", "The new folder name.")]),
    tool("backup_world", Worlds, "Backs up one world. Leave name empty for the active world.", &[ID, opt("name", "string", "The world’s folder name. Default: the active world.")]),
    tool("restore_world_backup", Worlds, "Puts a world backup back. The server has to be stopped.", &[ID, req("file", "string", "The backup’s file name from list_world_backups.")]),
    tool("delete_world_backup", Worlds, "Deletes one world backup. This can’t be undone.", &[ID, req("file", "string", "The backup’s file name from list_world_backups.")]),
];

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    if !TOOLS.iter().any(|t| t.name == name) {
        return None;
    }
    let id = text(args, "id").unwrap_or_default();
    let (args, name) = (args.clone(), name.to_string());
    Some(match crate::rt::spawn_blocking(move || run(&name, &id, &args)).await {
        Ok(done) => done,
        Err(e) => Err(e.to_string()),
    })
}

fn run(name: &str, id: &str, args: &Value) -> Result<Value, String> {
    let world = || text(args, "name");
    let file = || text(args, "file");
    match name {
        "list_worlds" => Ok(json!(worlds::list(id)?)),
        "list_world_backups" => Ok(json!(worlds::list_backups())),
        "switch_world" => worlds::activate(id, &world()?, ops::is_running(id)?).and_then(|_| done("The server will start that world next time. Restart it to switch.")),
        "new_world" => {
            let running = ops::is_running(id)?;
            if !running {
                let active = worlds::active_name(id)?;
                if worlds::folder(id, &active).is_ok() {
                    worlds::create(id, &active, false).map_err(|e| format!("Nothing was changed, because the backup failed: {e}"))?;
                }
            }
            let level = optional_text(args, "levelType").unwrap_or_else(|| "normal".into());
            let made = worlds::configure_new(id, &level, &optional_text(args, "seed").unwrap_or_default(), running)?;
            done(format!("The world “{made}” was cleared, after a backup. Start the server to generate a fresh one."))
        }
        "delete_world" => {
            let running = ops::is_running(id)?;
            let target = world()?;
            if !running {
                worlds::create(id, &target, false).map_err(|e| format!("Nothing was deleted, because the backup failed: {e}"))?;
            }
            worlds::delete(id, &target, running).and_then(|_| done(format!("“{target}” was deleted. A backup of it was made first.")))
        }
        "duplicate_world" => Ok(json!({ "name": worlds::duplicate(id, &world()?, ops::is_running(id)?)? })),
        "rename_world" => worlds::rename(id, &world()?, &text(args, "newName")?, ops::is_running(id)?).and_then(|_| done("Renamed.")),
        "backup_world" => {
            let target = match optional_text(args, "name") {
                Some(n) => n,
                None => worlds::active_name(id)?,
            };
            Ok(json!(worlds::create(id, &target, ops::is_running(id)?)?))
        }
        "restore_world_backup" => Ok(json!({ "restored": worlds::restore(id, &file()?, ops::is_running(id)?)? })),
        "delete_world_backup" => worlds::delete_backup(id, &file()?).and_then(|_| done("The backup was deleted.")),
        _ => Err(format!("The tool “{name}” has no handler.")),
    }
}
