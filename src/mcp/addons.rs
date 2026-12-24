use serde_json::{json, Value};

use super::permissions::Permission::{Addons, Read};
use super::tool::{number, opt, optional_text, req, text, tool, Tool, ID};
use crate::addons;

pub const TOOLS: &[Tool] = &[
    tool("search_addons", Addons, "Searches Modrinth, CurseForge and, for Paper, Purpur, Folia and Leaf servers, Hangar for plugins or mods that work on a server’s software and Minecraft version. Returns ids to give to install_addon.", &[ID, req("query", "string", "What to look for, like “worldedit” or “minimap”."), opt("source", "string", "“modrinth”, “curseforge” or “hangar”. Leave out to search every site that fits the server."), opt("limit", "integer", "Results per site, 1 to 20. Default 8.")]),
    tool("install_addon", Addons, "Downloads a plugin or mod into the server and anything it needs to run. Only Modrinth, CurseForge and Hangar files are accepted. Restart the server afterwards.", &[ID, req("source", "string", "“modrinth”, “curseforge” or “hangar” (Hangar only for Paper, Purpur, Folia and Leaf)."), req("project", "string", "The project id from search_addons. For Modrinth and Hangar a slug works too."), opt("version", "string", "A version id or number from the same site. Default: the newest release that fits.")]),
    tool("list_addons", Read, "Lists the plugins or mods in a server, with the project each one came from when Mineshire knows it.", &[ID]),
    tool("remove_addon", Addons, "Deletes one plugin or mod file from the server.", &[ID, req("file", "string", "The file name from list_addons, like “EssentialsX.jar”.")]),
];

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "search_addons" => search(args).await,
        "install_addon" => install(args).await,
        "list_addons" => match text(args, "id") {
            Ok(id) => addons::installed(&id).await,
            Err(e) => Err(e),
        },
        "remove_addon" => remove(args).await,
        _ => return None,
    })
}

async fn search(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let query = text(args, "query")?;
    let limit = number(args, "limit").unwrap_or(8).clamp(1, 20) as u32;
    let source = optional_text(args, "source");
    let (projects, notes) = addons::search(&id, query.trim(), source.as_deref(), limit).await?;
    Ok(json!({ "results": projects, "notes": notes }))
}

async fn install(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let outcome = addons::install(&id, &text(args, "source")?, &text(args, "project")?, optional_text(args, "version").as_deref()).await?;
    Ok(json!({ "installed": outcome.installed, "skipped": outcome.skipped, "next": "Restart the server so it loads the new files." }))
}

async fn remove(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let file = text(args, "file")?;
    addons::remove(&id, &file).await?;
    Ok(json!({ "ok": true, "message": format!("{file} was deleted. Restart the server to unload it.") }))
}
