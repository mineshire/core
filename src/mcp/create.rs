use serde_json::{json, Value};

use super::permissions::Permission::Create;
use super::tool::{forward, number, opt, optional_text, req, text, tool, Tool, ID};
use crate::provision::{self, NewServer};

pub const TOOLS: &[Tool] = &[
    tool("create_server", Create, "Creates a new Java server and starts installing it in the background. Software: vanilla, paper, folia, purpur, spigot, fabric, quilt, forge or neoforge. Ask the person first and only set acceptEula after they agree to Minecraft’s EULA (https://aka.ms/MinecraftEULA). Check progress with install_status; Forge, NeoForge and Spigot take several minutes.", &[
        req("name", "string", "The server’s name."),
        req("software", "string", "vanilla, paper, folia, purpur, spigot, fabric, quilt, forge or neoforge."),
        req("acceptEula", "boolean", "True only when the person agreed to Minecraft’s EULA."),
        opt("version", "string", "A Minecraft version like “1.21.4”. Default: the newest the software offers."),
        opt("port", "integer", "The port. Default: the first free one from 25565."),
        opt("memoryGb", "number", "Memory in GB, 0.5 up to three quarters of the computer’s. Default 2."),
        opt("maxPlayers", "integer", "Player limit. Default 20."),
        opt("motd", "string", "The message shown in the server list. Default: the name."),
    ]),
    tool("install_status", Create, "Says whether a server made with create_server is still installing, ready or failed, and why.", &[ID]),
    forward("cancel_install", "install_cancel", Create, "Stops a server that is still installing and removes what was made.", &[ID]),
    tool("duplicate_server", Create, "Copies a server, files and all, under a new name and port.", &[ID, req("name", "string", "The copy’s name."), opt("port", "integer", "The copy’s port. Default: the first free one.")]),
    forward("set_pinned_server", "set_pinned", Create, "Pins or unpins a server at the top of the list.", &[ID, req("pinned", "boolean", "True to pin.")]),
];

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "create_server" => create(args).await,
        "duplicate_server" => duplicate(args).await,
        "install_status" => text(args, "id").and_then(|id| provision::status(&id)).map(|job| json!(job)),
        _ => return None,
    })
}

async fn create(args: &Value) -> Result<Value, String> {
    if args.get("acceptEula").and_then(Value::as_bool) != Some(true) {
        return Err("Minecraft servers need the person to accept Minecraft’s EULA (https://aka.ms/MinecraftEULA). Ask them, then call again with acceptEula set to true.".into());
    }
    let request = NewServer {
        name: text(args, "name")?,
        software: text(args, "software")?,
        version: optional_text(args, "version"),
        port: number(args, "port").map(|p| p.min(65535) as u16),
        memory_gb: args.get("memoryGb").and_then(Value::as_f64),
        max_players: number(args, "maxPlayers").map(|n| n as u32),
        motd: optional_text(args, "motd"),
    };
    let server = provision::begin(request).await?;
    Ok(json!({ "id": server.id, "name": server.name, "software": server.provider_name, "version": server.version, "port": server.port, "state": "installing", "next": "Call install_status until it says ready, then start_server." }))
}

async fn duplicate(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let name = text(args, "name")?;
    let taken: Vec<u16> = crate::meta::list().iter().map(|m| m.port).collect();
    let port = match number(args, "port") {
        Some(p) => p.min(65535) as u16,
        None => (25565u16..).find(|p| !taken.contains(p)).unwrap_or(25565),
    };
    let copy = format!("{}-copy-{:x}", id.chars().take(20).collect::<String>(), crate::runtime::now_ms() % 0xfffff);
    crate::api::call("duplicate_server", json!({ "id": id, "newId": copy, "name": name, "port": port })).await?;
    Ok(json!({ "id": copy, "name": name, "port": port }))
}
