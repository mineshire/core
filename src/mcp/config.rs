use serde_json::{json, Map, Value};

use super::permissions::Permission::{Backups, Commands, Control, FilesRead, FilesWrite, Read};
use super::tool::{done, forward, opt, optional_text, req, text, tool, Tool, ID};
use crate::{meta, ops, paths, propfile, schedule};

pub const TOOLS: &[Tool] = &[
    tool("get_properties", FilesRead, "Reads a server’s server.properties as a list of settings.", &[ID]),
    tool("set_properties", FilesWrite, "Changes settings in a server’s server.properties and keeps everything else. Most need a restart to apply.", &[ID, req("changes", "object", "Settings to set, like {\"motd\": \"Hi\", \"max-players\": \"30\", \"difficulty\": \"hard\"}. Values are written as text.")]),
    tool("update_server", Control, "Changes how Mineshire runs a server: its name, memory, whether it restarts after a crash and whether it starts with Mineshire. Restart the server for memory to apply.", &[ID, opt("name", "string", "A new name."), opt("memoryGb", "number", "Memory in GB, up to three quarters of the computer’s."), opt("restartOnCrash", "boolean", "Start it again after a crash."), opt("autoStart", "boolean", "Start it when Mineshire opens.")]),
    forward("list_schedules", "schedule_list", Read, "Lists a server’s planned actions: restarts, stops, backups, messages and commands at set times.", &[ID]),
    tool("set_schedule", Control, "Adds a planned action, or replaces the one with the same scheduleId. Backups also need the backup switch, and commands the command switch.", &[
        ID,
        req("action", "string", "restart, stop, start, backup, world-backup, save, say, command, restart-empty, stop-empty or clean-logs."),
        req("time", "string", "The time as HH:MM on a 24-hour clock, in this computer’s time."),
        req("days", "integers", "Weekdays from 0 (Sunday) to 6 (Saturday)."),
        opt("text", "string", "The message for say, or the command for command, written as typed in the console."),
        opt("name", "string", "A name to tell plans apart."),
        opt("scheduleId", "string", "The id of a plan to replace. Leave out to add a new one."),
        opt("enabled", "boolean", "False to keep it saved but paused."),
        opt("warn", "integer", "For restart or stop: warn players 1, 5, 10 or 15 minutes before. Leave out for no warning."),
        opt("warnText", "string", "For restart or stop with a warning: a line added after the countdown message."),
    ]),
    forward("delete_schedule", "schedule_delete", Control, "Deletes one planned action.", &[ID, req("scheduleId", "string", "The id from list_schedules.")]),
];

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    Some(match name {
        "get_properties" => get(args),
        "set_properties" => set(args),
        "update_server" => update(args),
        "set_schedule" => plan(args).await,
        _ => return None,
    })
}

fn file(args: &Value) -> Result<std::path::PathBuf, String> {
    let id = text(args, "id")?;
    meta::read(&id)?;
    Ok(paths::server_dir(&id).join("server.properties"))
}

fn get(args: &Value) -> Result<Value, String> {
    let body = crate::paths::read_own_text(&file(args)?).ok_or("This server has no server.properties yet. Start it once.")?;
    let mut all = Map::new();
    for line in body.lines().filter(|l| !l.trim_start().starts_with('#')) {
        if let Some((key, value)) = line.split_once(['=', ':']) {
            all.insert(key.trim().to_string(), json!(value.trim()));
        }
    }
    Ok(Value::Object(all))
}

fn set(args: &Value) -> Result<Value, String> {
    let path = file(args)?;
    let changes = args.get("changes").and_then(Value::as_object).filter(|c| !c.is_empty()).ok_or("Give at least one setting in “changes”.")?;
    let mut pairs = Vec::new();
    for (key, value) in changes {
        let text = match value {
            Value::String(s) => s.clone(),
            Value::Bool(b) => b.to_string(),
            Value::Number(n) => n.to_string(),
            _ => return Err(format!("“{key}” needs a text, number or true/false value.")),
        };
        let key_ok = !key.is_empty() && key.len() <= 64 && key.chars().all(|c| c.is_ascii_alphanumeric() || matches!(c, '-' | '.' | '_'));
        if key == "level-name" && (text.is_empty() || text.starts_with('.') || text.contains(['/', '\\', ':'])) {
            return Err("“level-name” has to be a plain folder name inside the server, with no slashes or dots at the start.".into());
        }
        if !key_ok || text.chars().any(char::is_control) {
            return Err(format!("“{key}” can’t be written: keys use letters, digits and - . _ only, and values stay on one line."));
        }
        pairs.push((key.clone(), text));
    }
    let borrowed: Vec<(&str, &str)> = pairs.iter().map(|(k, v)| (k.as_str(), v.as_str())).collect();
    crate::files::history::keep(&text(args, "id")?, "server.properties", None);
    propfile::set(&path, &borrowed)?;
    done(format!("{} setting(s) saved. Restart the server to apply them.", pairs.len()))
}

fn update(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let memory = args.get("memoryGb").and_then(Value::as_f64);
    let jvm_args = match memory {
        Some(_) => {
            let gb = crate::provision::memory_for(memory)?;
            let heap = format!("-Xmx{}M", (gb * 1024.0) as u64);
            Some(meta::read(&id)?.jvm_args.into_iter().map(|a| if a.starts_with("-Xmx") { heap.clone() } else { a }).collect())
        }
        None => None,
    };
    ops::update(
        &id,
        ops::ServerPatch {
            name: optional_text(args, "name"),
            memory_gb: memory,
            jvm_args,
            restart_on_crash: args.get("restartOnCrash").and_then(Value::as_bool),
            auto_start: args.get("autoStart").and_then(Value::as_bool),
            tunnel: None,
            java_major: None,
        },
    )?;
    done("Saved.")
}

async fn plan(args: &Value) -> Result<Value, String> {
    let id = text(args, "id")?;
    let action = text(args, "action")?;
    if matches!(action.as_str(), "backup" | "world-backup") {
        Backups.check()?;
    }
    if action == "command" {
        Commands.check()?;
    }
    let entry = json!({
        "id": optional_text(args, "scheduleId").unwrap_or_else(|| format!("s{:x}", crate::runtime::now_ms() % 0xffffffff)),
        "action": action,
        "name": optional_text(args, "name"),
        "text": optional_text(args, "text"),
        "time": text(args, "time")?,
        "days": args.get("days").cloned().unwrap_or(Value::Null),
        "enabled": args.get("enabled").and_then(Value::as_bool).unwrap_or(true),
        "warn": args.get("warn").and_then(Value::as_u64).unwrap_or(0),
        "warnText": optional_text(args, "warnText"),
    });
    let entry: schedule::Schedule = serde_json::from_value(entry).map_err(|_| "Give days as a list of numbers from 0 to 6.".to_string())?;
    Ok(json!(schedule::set(&id, entry)?))
}
