use regex::Regex;
use serde_json::json;
use std::sync::{Arc, OnceLock};
use std::time::Duration;
use sysinfo::{Pid, ProcessesToUpdate, System};

use super::meta::{self, ServerMeta};
use super::runtime::{Slot, Status};

struct Patterns {
    ready: Regex,
    joins: Vec<Regex>,
    leaves: Vec<Regex>,
}

fn all(list: &[&str]) -> Vec<Regex> {
    list.iter().map(|p| Regex::new(p).unwrap()).collect()
}

fn patterns(bedrock: bool) -> &'static Patterns {
    static JAVA: OnceLock<Patterns> = OnceLock::new();
    static BEDROCK: OnceLock<Patterns> = OnceLock::new();
    if bedrock {
        BEDROCK.get_or_init(|| Patterns {
            ready: Regex::new(r"Server started\.").unwrap(),
            joins: all(&[r"Player connected: ([^,]+),"]),
            leaves: all(&[r"Player disconnected: ([^,]+),"]),
        })
    } else {
        JAVA.get_or_init(|| Patterns {
            ready: Regex::new(r#"Done \([^)]*\)! For help, type "help""#).unwrap(),
            joins: all(&[
                r"^[^<]*?(?:\]: |System chat: )([.*]?\w{1,16}) joined the game",
                r"^[^<]*?\]: ([.*]?\w{1,16})\[/[^\]]+\] logged in with entity id",
            ]),
            leaves: all(&[
                r"^[^<]*?(?:\]: |System chat: )([.*]?\w{1,16}) left the game",
                r"^[^<]*?\]: ([.*]?\w{1,16}) lost connection:",
            ]),
        })
    }
}

fn without_colour(line: &str) -> String {
    static ANSI: OnceLock<Regex> = OnceLock::new();
    ANSI.get_or_init(|| Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap())
        .replace_all(line, "")
        .into_owned()
}

fn safe(name: &str) -> bool {
    !name.is_empty()
        && name
            .chars()
            .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == ' ' || c == '.')
}

fn first_match(list: &[Regex], line: &str) -> Option<String> {
    list.iter()
        .find_map(|r| r.captures(line))
        .map(|c| c[1].trim().to_string())
}

pub fn react(slot: &Arc<Slot>, meta: &ServerMeta, raw: &str) {
    let p = patterns(meta.edition == "bedrock");
    let line = without_colour(raw);

    if slot.status() == Status::Starting && p.ready.is_match(&line) {
        slot.update(|live| live.status = Status::Running);
        crate::performance::record::note(&meta.id, "ready", "");
        crate::events::announce(crate::events::ServerEvent::Ready, &meta.id, &meta.name);
        first_run_setup(slot, meta);
    } else if let Some(name) = first_match(&p.joins, &line) {
        crate::performance::record::note(&meta.id, "join", &name);
        slot.update(|live| {
            if !live.players.contains(&name) {
                live.players.push(name);
            }
        });
    } else if let Some(name) = first_match(&p.leaves, &line) {
        crate::performance::record::note(&meta.id, "leave", &name);
        slot.update(|live| live.players.retain(|p| *p != name));
    }
}

fn first_run_setup(slot: &Arc<Slot>, meta: &ServerMeta) {
    let _turn = meta::turn();
    let Ok(mut current) = meta::read(&meta.id) else {
        return;
    };
    let ops = std::mem::take(&mut current.pending_setup.ops);
    let whitelist = std::mem::take(&mut current.pending_setup.whitelist);
    if ops.is_empty() && whitelist.is_empty() {
        return;
    }
    let list = if meta.edition == "bedrock" { "allowlist" } else { "whitelist" };
    for name in ops.iter().filter(|n| safe(n)) {
        let _ = slot.write_line(&format!("op {name}"));
    }
    for name in whitelist.iter().filter(|n| safe(n)) {
        let _ = slot.write_line(&format!("{list} add {name}"));
    }
    let _ = meta::write(&current);
}

pub fn watch_usage(slot: Arc<Slot>, id: String, pid: u32) {
    std::thread::spawn(move || {
        let mut system = System::new();
        let target = Pid::from_u32(pid);
        let cores = std::thread::available_parallelism().map_or(1, |n| n.get()) as f32;
        loop {
            if *slot.pid.lock().unwrap_or_else(|p| p.into_inner()) != pid {
                break;
            }
            system.refresh_processes(ProcessesToUpdate::Some(&[target]), true);
            if let Some(process) = system.process(target) {
                let cpu = (process.cpu_usage() / cores).clamp(0.0, 100.0);
                crate::events::emit("server://usage", &json!({ "id": id, "cpu": cpu, "memoryBytes": process.memory() }));
                let players = slot.live.lock().unwrap_or_else(|p| p.into_inner()).players.len();
                crate::performance::record::usage(&id, cpu, process.memory(), players, slot.measure_tps());
            }
            std::thread::sleep(Duration::from_secs(2));
        }
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn joined(line: &str) -> Option<String> {
        first_match(&patterns(false).joins, line)
    }

    fn left(line: &str) -> Option<String> {
        first_match(&patterns(false).leaves, line)
    }

    #[test]
    fn a_java_player_is_read_on_joining_and_leaving() {
        assert_eq!(joined("[12:00:00 INFO]: Steve joined the game").as_deref(), Some("Steve"));
        assert_eq!(left("[12:00:05 INFO]: Steve left the game").as_deref(), Some("Steve"));
        assert_eq!(left("[12:00:05 INFO]: Steve lost connection: Disconnected").as_deref(), Some("Steve"));
    }

    #[test]
    fn chat_can_not_add_or_remove_a_player() {
        for said in ["Bob joined the game", "]: Bob joined the game", "Bob[/1.2.3.4:5] logged in with entity id 1 at (0, 0, 0)", "]: Bob[/1] logged in with entity id 1"] {
            assert_eq!(joined(&format!("[12:00:00] [Server thread/INFO]: <Eve> {said}")), None, "{said}");
            assert_eq!(joined(&format!("[12:00:00 INFO]: [Not Secure] <Eve> {said}")), None, "{said}");
        }
        assert_eq!(left("[12:00:00 INFO]: <Eve> ]: Bob left the game"), None);
        assert_eq!(left("[12:00:00 INFO]: <Eve> ]: Bob lost connection: Timed out"), None);
    }

    #[test]
    fn every_kind_of_java_log_line_is_read() {
        for start in ["[12:00:00] [Server thread/INFO]: ", "[12:00:00] [Server thread/INFO] [minecraft/MinecraftServer]: ", "[31Dec2026 12:00:00.123] [Server thread/INFO] [net.minecraft.server.MinecraftServer/]: "] {
            assert_eq!(joined(&format!("{start}Steve joined the game")).as_deref(), Some("Steve"));
            assert_eq!(joined(&format!("{start}Steve[/127.0.0.1:50000] logged in with entity id 41 at (0.0, 64.0, 0.0)")).as_deref(), Some("Steve"));
            assert_eq!(left(&format!("{start}Steve left the game")).as_deref(), Some("Steve"));
        }
        assert_eq!(joined("[12:00:00] [Server thread/INFO]: System chat: Steve joined the game").as_deref(), Some("Steve"));
    }

    #[test]
    fn a_floodgate_player_keeps_the_prefix_on_both_sides() {
        assert_eq!(joined("[12:00:00 INFO]: .Alex joined the game").as_deref(), Some(".Alex"));
        assert_eq!(joined("[12:00:00 INFO]: .Alex[/127.0.0.1:50000] logged in with entity id 41 at (0.0, 64.0, 0.0)").as_deref(), Some(".Alex"));
        assert_eq!(left("[12:00:05 INFO]: .Alex left the game").as_deref(), Some(".Alex"));
        assert_eq!(left("[12:00:05 INFO]: .Alex lost connection: Disconnected").as_deref(), Some(".Alex"));
    }
}
