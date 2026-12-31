use super::{reply, Args};
use crate::meta::{self, Launch};
use crate::runtime::{self, Runtime};
use crate::{install, ops, upgrade};
use serde_json::Value;

pub async fn call(command: &str, a: &Args) -> Option<Result<Value, String>> {
    Some(match command {
        "list_servers" => reply(meta::list()),
        "system_memory" => reply(crate::system::memory()),
        "system_usage" => reply(crate::system::usage()),
        "local_address" => reply(crate::system::local_address()),
        "local_addresses" => reply(crate::system::local_addresses()),
        "server_states" => reply(Runtime::global().states()),
        "install_server" => match a.get("request") {
            Ok(request) => install::run(&crate::host::Host, request).await.and_then(|_| reply(())),
            Err(e) => Err(e),
        },
        "install_cancel" => match a.get::<String>("id") {
            Ok(id) => reply(install::cancel(&id)),
            Err(e) => Err(e),
        },
        "upgrade_server" | "repair_server" => upgrade_call(command, a).await,
        "start_server" => match a.get::<String>("id") {
            Ok(id) => runtime::start(id).await.and_then(|_| reply(())),
            Err(e) => Err(e),
        },
        "stop_server" => match a.get::<String>("id") {
            Ok(id) => runtime::stop(&id).and_then(|_| reply(())),
            Err(e) => Err(e),
        },
        "stop_when_empty" => (|| {
            runtime::stop_when_empty(&a.get::<String>("id")?, a.get("minutes")?)?;
            reply(())
        })(),
        "kill_server" => match a.get::<String>("id") {
            Ok(id) => runtime::kill(&id).and_then(|_| reply(())),
            Err(e) => Err(e),
        },
        "send_command" => (|| {
            let (id, line): (String, String) = (a.get("id")?, a.get("command")?);
            ops::is_running(&id)?;
            Runtime::global().slot(&id).write_line(&line)?;
            reply(())
        })(),
        "timed_bans" => a.get::<String>("id").and_then(|id| reply(crate::bans::list(&id)?)),
        "ban_for" => match (a.get::<String>("id"), a.get::<String>("name"), a.get::<String>("reason"), a.get::<i64>("until")) {
            (Ok(id), Ok(name), Ok(reason), Ok(until)) => match crate::rt::spawn_blocking(move || crate::bans::ban_for(&id, &name, &reason, until)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), _) | (.., Err(e)) => Err(e),
        },
        "server_logs" => a.get::<String>("id").and_then(|id| reply(Runtime::global().find(&id).map(|slot| slot.logs()).unwrap_or_default())),
        "server_path" => a.get::<String>("id").and_then(|id| {
            meta::read(&id)?;
            reply(crate::paths::server_dir(&id).to_string_lossy().into_owned())
        }),
        "server_java" => match a.get::<String>("id") {
            Ok(id) => crate::java::of_server(&id).await.and_then(reply),
            Err(e) => Err(e),
        },
        "pending_settings" => a.get::<String>("id").and_then(|id| reply(ops::pending_settings(&id)?)),
        "pending_settings_done" => (|| reply(ops::pending_settings_done(&a.get::<String>("id")?, &a.get::<Vec<String>>("files")?)?))(),
        "server_icon" => a.get::<String>("id").and_then(|id| reply(ops::icon(&id))),
        "delete_server" => match a.get::<String>("id") {
            Ok(id) => ops::delete(id).await.and_then(|_| reply(())),
            Err(e) => Err(e),
        },
        "set_pinned" => (|| {
            ops::set_pinned(&a.get::<String>("id")?, a.get("pinned")?)?;
            reply(())
        })(),
        "server_update" => (|| {
            ops::update(&a.get::<String>("id")?, a.get("patch")?)?;
            reply(())
        })(),
        "server_set_icon" => (|| {
            ops::set_icon(&a.get::<String>("id")?, a.get("png")?)?;
            reply(())
        })(),
        "players_known" => match a.get::<String>("id") {
            Ok(id) => match crate::rt::spawn_blocking(move || crate::players::known(&id)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            Err(e) => Err(e),
        },
        "player_info" => match (a.get::<String>("id"), a.get::<String>("name")) {
            (Ok(id), Ok(name)) => match crate::rt::spawn_blocking(move || crate::players::info(&id, &name)).await {
                Ok(done) => done.and_then(reply),
                Err(e) => Err(e.to_string()),
            },
            (Err(e), _) | (_, Err(e)) => Err(e),
        },
        "item_picture" => match (a.get::<Option<String>>("id"), a.get::<Option<String>>("version"), a.get::<String>("item")) {
            (Ok(Some(id)), _, Ok(item)) => crate::items::picture(&id, &item).await.and_then(reply),
            (Ok(None), Ok(Some(version)), Ok(item)) => crate::items::vanilla_picture(&version, &item).await.and_then(reply),
            (Ok(None), Ok(None), _) => Err("The request is missing or has a wrong value for “id”.".into()),
            (Err(e), ..) | (_, Err(e), _) | (.., Err(e)) => Err(e),
        },
        "duplicate_server" => match (a.get::<String>("id"), a.get::<String>("newId"), a.get::<String>("name"), a.get::<u16>("port")) {
            (Ok(id), Ok(new_id), Ok(name), Ok(port)) => ops::duplicate(id, new_id, name, port).await.and_then(|_| reply(())),
            (Err(e), ..) | (_, Err(e), ..) | (_, _, Err(e), _) | (.., Err(e)) => Err(e),
        },
        _ => return None,
    })
}

async fn upgrade_call(command: &str, a: &Args) -> Result<Value, String> {
    let id: String = a.get("id")?;
    let version: String = a.get("version")?;
    let java_major: Option<u32> = a.get("javaMajor")?;
    let launch: Launch = a.get("launch")?;
    let steps: Vec<install::Step> = a.get("steps")?;
    let older: Option<bool> = a.get("older")?;
    let running = ops::is_running(&id)?;
    let host = crate::host::Host;
    let done = if command == "upgrade_server" {
        upgrade::run(&host, id, version, java_major, launch, steps, running, older.unwrap_or(false)).await
    } else {
        upgrade::run_repair(&host, id, version, java_major, launch, steps, running).await
    };
    done.and_then(|_| reply(()))
}

