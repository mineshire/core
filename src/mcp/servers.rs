use std::time::Duration;

use serde_json::{json, Value};

use super::permissions::Permission::{Console, Commands, Control, Delete, Read};
use super::tool::{done, forward, number, opt, req, text, tool, Tool, ID};
use crate::meta;
use crate::runtime::{self, Runtime, Status};

pub const TOOLS: &[Tool] = &[
    tool("list_servers", Read, "Lists every server on this computer with its id, software, version, port, status and the players online. Servers on other devices, like a Reeve machine, aren’t included.", &[]),
    tool("get_server", Read, "Everything saved about one server, plus whether it is running and who is online.", &[ID]),
    tool("system_info", Read, "The computer’s memory and processor use, and the addresses players can join from.", &[]),
    forward("list_players", "players_known", Read, "Players who have joined a server, with their status.", &[ID]),
    tool("server_console", Console, "The newest lines of a server’s console, oldest first.", &[ID, opt("lines", "integer", "How many lines, 1 to 1000. Default 100.")]),
    forward("send_command", "send_command", Commands, "Runs a console command on a running server, without the leading slash.", &[ID, req("command", "string", "The command, for example “say hello” or “op Steve”.")]),
    forward("start_server", "start_server", Control, "Starts a stopped server.", &[ID]),
    forward("stop_server", "stop_server", Control, "Stops a running server the clean way, saving the world first.", &[ID]),
    tool("restart_server", Control, "Stops a server, waits for it to finish, then starts it again.", &[ID]),
    forward("kill_server", "kill_server", Control, "Ends a server’s process at once, without saving. Use only when a server doesn’t stop.", &[ID]),
    forward("delete_server", "delete_server", Delete, "Deletes a server and every file in it. This can’t be undone.", &[ID]),
];

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "list_servers" => Ok(list()),
        "get_server" => get(args),
        "system_info" => system(),
        "server_console" => console(args),
        "restart_server" => restart(args).await,
        _ => return None,
    })
}

fn state_of(id: &str, states: &[runtime::Live]) -> Value {
    match states.iter().find(|s| s.id == id) {
        Some(live) => json!({ "status": live.status, "players": live.players, "crashed": live.crashed }),
        None => json!({ "status": Status::Stopped, "players": [], "crashed": false }),
    }
}

fn list() -> Value {
    let states = Runtime::global().states();
    let rows: Vec<Value> = meta::list()
        .iter()
        .map(|m| {
            let live = state_of(&m.id, &states);
            json!({
                "id": m.id,
                "name": m.name,
                "software": m.provider_name,
                "version": m.version,
                "port": m.port,
                "memoryGb": m.memory_gb,
                "maxPlayers": m.max_players,
                "status": live["status"],
                "players": live["players"],
            })
        })
        .collect();
    json!(rows)
}

fn get(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let server = meta::read(&id)?;
    let live = state_of(&id, &Runtime::global().states());
    Ok(json!({ "server": server, "live": live }))
}

fn system() -> Result<Value, String> {
    Ok(json!({
        "memory": crate::system::memory(),
        "usage": crate::system::usage(),
        "addresses": crate::system::local_addresses(),
    }))
}

fn console(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    meta::read(&id)?;
    let wanted = number(args, "lines").unwrap_or(100).clamp(1, 1000) as usize;
    let lines = Runtime::global().slot(&id).logs();
    let from = lines.len().saturating_sub(wanted);
    Ok(Value::String(lines[from..].join("\n")))
}

async fn restart(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    meta::read(&id)?;
    let slot = Runtime::global().slot(&id);
    if slot.status() != Status::Stopped {
        runtime::stop(&id)?;
        let mut waited = 0;
        while slot.status() != Status::Stopped {
            if waited >= 240 {
                return Err("The server didn’t stop within two minutes. Try kill_server if it is stuck.".into());
            }
            tokio::time::sleep(Duration::from_millis(500)).await;
            waited += 1;
        }
    }
    runtime::start(id).await?;
    done("The server is starting again.")
}
