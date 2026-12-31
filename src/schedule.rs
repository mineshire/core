use chrono::Timelike;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::Duration;

use crate::runtime::{Runtime, Status};
use crate::{backups, files, meta};

pub type Starter = Arc<dyn Fn(String) + Send + Sync>;

#[derive(Serialize, Deserialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Schedule {
    pub id: String,
    pub action: String,
    #[serde(default)]
    pub name: Option<String>,
    #[serde(default)]
    pub text: Option<String>,
    pub time: String,
    pub days: Vec<u8>,
    #[serde(default = "yes")]
    pub enabled: bool,
    #[serde(default)]
    pub warn: u8,
    #[serde(default)]
    pub warn_text: Option<String>,
}

fn yes() -> bool {
    true
}

const ACTIONS: [&str; 11] = ["restart", "stop", "start", "backup", "world-backup", "save", "say", "command", "restart-empty", "stop-empty", "clean-logs"];

const MAX_NAME: usize = 48;

const MAX_TEXT: usize = 256;

const WARN_MINUTES: [u8; 5] = [0, 1, 5, 10, 15];

const MAX_WARN_TEXT: usize = 200;

const WARN_AT: [u64; 12] = [900, 600, 300, 120, 60, 30, 10, 5, 4, 3, 2, 1];

fn valid(entry: &Schedule) -> Result<(), String> {
    if !ACTIONS.contains(&entry.action.as_str()) {
        return Err("That isn’t something a schedule can do.".into());
    }
    if let Some(name) = entry.name.as_deref() {
        if name.chars().count() > MAX_NAME || name.chars().any(|c| c.is_control()) {
            return Err(format!("Keep the name to one line of at most {MAX_NAME} characters."));
        }
    }
    if matches!(entry.action.as_str(), "say" | "command") {
        let text = entry.text.as_deref().unwrap_or("").trim();
        if text.is_empty() {
            return Err(if entry.action == "say" { "Write the message to send.".into() } else { "Write the command to run.".into() });
        }
        if text.chars().count() > MAX_TEXT || text.chars().any(|c| c.is_control()) {
            return Err(format!("Keep it to one line of at most {MAX_TEXT} characters."));
        }
    }
    if !WARN_MINUTES.contains(&entry.warn) {
        return Err("Warn players 1, 5, 10 or 15 minutes before, or not at all.".into());
    }
    if entry.warn > 0 && !matches!(entry.action.as_str(), "restart" | "stop") {
        return Err("Only a restart or a stop can warn players first.".into());
    }
    if let Some(note) = entry.warn_text.as_deref() {
        if note.chars().count() > MAX_WARN_TEXT || note.chars().any(|c| c.is_control()) {
            return Err(format!("Keep the warning to one line of at most {MAX_WARN_TEXT} characters."));
        }
    }
    let (hour, minute) = entry.time.split_once(':').unwrap_or(("", ""));
    let ok = hour.len() == 2 && minute.len() == 2 && hour.parse::<u32>().is_ok_and(|h| h < 24) && minute.parse::<u32>().is_ok_and(|m| m < 60);
    if !ok {
        return Err("Set a time like 06:30.".into());
    }
    if entry.days.is_empty() || entry.days.iter().any(|d| *d > 6) {
        return Err("Pick at least one weekday.".into());
    }
    if entry.id.is_empty() || entry.id.len() > 32 || entry.id.chars().any(|c| !(c.is_ascii_alphanumeric() || c == '-')) {
        return Err("That schedule is damaged. Delete it and make a new one.".into());
    }
    Ok(())
}

pub fn list(server_id: &str) -> Result<Vec<Schedule>, String> {
    Ok(meta::read(server_id)?.schedules)
}

pub fn set(server_id: &str, entry: Schedule) -> Result<Vec<Schedule>, String> {
    valid(&entry)?;
    let _turn = meta::turn();
    let mut server = meta::read(server_id)?;
    if server.edition == "bedrock" && matches!(entry.action.as_str(), "save" | "world-backup") {
        return Err("A Bedrock server can’t save or back up its world on a schedule. Plan a full backup instead.".into());
    }
    if let Some(slot) = server.schedules.iter_mut().find(|s| s.id == entry.id) {
        *slot = entry;
    } else {
        server.schedules.push(entry);
    }
    meta::write(&server)?;
    Ok(server.schedules)
}

pub fn delete(server_id: &str, schedule_id: &str) -> Result<Vec<Schedule>, String> {
    let _turn = meta::turn();
    let mut server = meta::read(server_id)?;
    server.schedules.retain(|s| s.id != schedule_id);
    meta::write(&server)?;
    Ok(server.schedules)
}


pub fn watch(start: Starter) {
    std::thread::spawn(move || {
        let mut fired: HashMap<String, String> = HashMap::new();
        loop {
            std::thread::sleep(Duration::from_secs(30));
            crate::bans::lift_ended();
            let now = chrono::Local::now();
            for server in meta::list() {
                for entry in server.schedules.iter().filter(|s| s.enabled) {
                    let ahead = i64::from(lead(entry));
                    let at = now + chrono::Duration::minutes(if ahead > 0 { ahead + 1 } else { 0 });
                    let weekday = at.format("%w").to_string().parse::<u8>().unwrap_or(7);
                    if !entry.days.contains(&weekday) {
                        continue;
                    }
                    let (hour, minute) = entry.time.split_once(':').unwrap_or(("", ""));
                    let hour: u32 = hour.parse().unwrap_or(24);
                    let minute: u32 = minute.parse().unwrap_or(60);
                    if at.hour() != hour || at.minute() != minute {
                        continue;
                    }
                    let stamp = at.format("%Y-%m-%d %H:%M").to_string();
                    let key = format!("{}:{}", server.id, entry.id);
                    if fired.get(&key).is_some_and(|done| done == &stamp) {
                        continue;
                    }
                    fired.insert(key, stamp);
                    let due = at.with_second(0).and_then(|t| t.with_nanosecond(0)).unwrap_or(at);
                    let wait = (due - now).to_std().unwrap_or_default();
                    let (start, id, plan) = (start.clone(), server.id.clone(), entry.clone());
                    std::thread::spawn(move || {
                        if plan.warn == 0 || countdown(&id, &plan, std::time::Instant::now() + wait) {
                            fire(&start, &id, &plan.action, plan.text.as_deref());
                        }
                    });
                }
            }
        }
    });
}

fn lead(entry: &Schedule) -> u8 {
    if matches!(entry.action.as_str(), "restart" | "stop") {
        entry.warn
    } else {
        0
    }
}

fn still_planned(server_id: &str, schedule_id: &str) -> bool {
    meta::read(server_id).is_ok_and(|m| m.schedules.iter().any(|s| s.id == schedule_id && s.enabled))
}

fn warning(action: &str, left: u64, note: Option<&str>) -> String {
    let verb = if action == "stop" { "stops" } else { "restarts" };
    let span = match left {
        60.. if left % 60 == 0 && left / 60 == 1 => "1 minute".to_string(),
        60.. if left % 60 == 0 => format!("{} minutes", left / 60),
        1 => "1 second".to_string(),
        _ => format!("{left} seconds"),
    };
    let base = format!("The server {verb} in {span}.");
    match note.map(str::trim).filter(|n| !n.is_empty()) {
        Some(note) => format!("{base} {note}"),
        None => base,
    }
}

fn countdown(server_id: &str, plan: &Schedule, due: std::time::Instant) -> bool {
    let slot = Runtime::global().slot(server_id);
    let marks: Vec<u64> = WARN_AT.iter().copied().filter(|s| *s <= u64::from(plan.warn) * 60).collect();
    for (index, left) in marks.iter().copied().enumerate() {
        let wait = due.saturating_duration_since(std::time::Instant::now()).checked_sub(Duration::from_secs(left));
        match wait {
            Some(wait) => std::thread::sleep(wait),
            None if index > 0 => continue,
            None => {}
        }
        if !still_planned(server_id, &plan.id) {
            return false;
        }
        if slot.status() == Status::Running {
            let _ = slot.write_line(&console_line("say", &warning(&plan.action, left, plan.warn_text.as_deref())));
        }
    }
    std::thread::sleep(due.saturating_duration_since(std::time::Instant::now()));
    still_planned(server_id, &plan.id)
}

fn nobody_online(server_id: &str) -> bool {
    Runtime::global().slot(server_id).live.lock().unwrap_or_else(|p| p.into_inner()).players.is_empty()
}

fn console_line(action: &str, text: &str) -> String {
    let text = text.trim().trim_start_matches('/').trim();
    if action == "say" {
        format!("say {text}")
    } else {
        text.to_string()
    }
}

fn fire(start: &Starter, server_id: &str, action: &str, text: Option<&str>) {
    let runtime = Runtime::global();
    let status = runtime.slot(server_id).status();
    let running = status != Status::Stopped;
    let ready = status == Status::Running;
    crate::performance::record::note(server_id, "schedule", action);
    match action {
        "save" if ready => {
            let _ = runtime.slot(server_id).write_line("save-all");
        }
        "say" | "command" if ready => {
            if let Some(text) = text {
                let _ = runtime.slot(server_id).write_line(&console_line(action, text));
            }
        }
        "restart-empty" | "stop-empty" if running && (!ready || !nobody_online(server_id)) => {}
        "clean-logs" => {
            let _ = files::clear_logs(server_id, false);
        }
        "restart" | "restart-empty" if running => {
            if crate::runtime::stop(server_id).is_err() {
                return;
            }
            let (start, id) = (start.clone(), server_id.to_string());
            std::thread::spawn(move || {
                let deadline = std::time::Instant::now() + Duration::from_secs(180);
                while std::time::Instant::now() < deadline
                    && Runtime::global().slot(&id).status() != Status::Stopped
                {
                    std::thread::sleep(Duration::from_secs(2));
                }
                std::thread::sleep(Duration::from_secs(3));
                crate::runtime::wait_until_free(&id, crate::runtime::LONGEST_WAIT);
                start(id);
            });
        }
        "stop" | "stop-empty" if running => {
            let _ = crate::runtime::stop(server_id);
        }
        "start" if !running => {
            crate::runtime::wait_until_free(server_id, crate::runtime::LONGEST_WAIT);
            start(server_id.to_string());
        }
        "backup" | "world-backup" => {
            let made = if action == "backup" {
                crate::rt::block_on(backups::create(crate::host::Host, server_id.to_string(), running, None, false)).map(|b| b.file)
            } else {
                crate::worlds::active_name(server_id).and_then(|name| crate::worlds::create(server_id, &name, running)).map(|b| b.file)
            };
            match made {
                Ok(file) => crate::events::emit("schedule://backup-done", &serde_json::json!({ "serverId": server_id, "file": file })),
                Err(reason) => crate::events::emit("schedule://backup-skipped", &serde_json::json!({ "serverId": server_id, "reason": reason })),
            }
        }
        _ => {}
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn plan(action: &str, text: Option<&str>) -> Schedule {
        Schedule { id: "abc123".into(), action: action.into(), name: None, text: text.map(str::to_string), time: "06:30".into(), days: vec![1], enabled: true, warn: 0, warn_text: None }
    }

    #[test]
    fn every_listed_action_is_accepted() {
        for action in ACTIONS {
            let text = matches!(action, "say" | "command").then_some("hello");
            assert!(valid(&plan(action, text)).is_ok(), "{action}");
        }
    }

    #[test]
    fn say_and_command_need_one_short_line() {
        assert!(valid(&plan("say", None)).is_err());
        assert!(valid(&plan("command", Some("   "))).is_err());
        assert!(valid(&plan("say", Some("two\nlines"))).is_err());
        assert!(valid(&plan("command", Some(&"x".repeat(MAX_TEXT + 1)))).is_err());
        assert!(valid(&plan("nothing", None)).is_err());
    }

    #[test]
    fn a_name_is_one_short_line() {
        let mut named = plan("restart", None);
        named.name = Some("Night restart".into());
        assert!(valid(&named).is_ok());
        named.name = Some("x".repeat(MAX_NAME + 1));
        assert!(valid(&named).is_err());
        named.name = Some("a
b".into());
        assert!(valid(&named).is_err());
    }

    #[test]
    fn old_plans_without_a_text_still_load() {
        let old = r#"{"id":"a1","action":"restart","time":"06:00","days":[1,2]}"#;
        let entry: Schedule = serde_json::from_str(old).unwrap();
        assert!(entry.text.is_none() && entry.enabled);
    }

    #[test]
    fn only_a_restart_or_a_stop_warns_and_only_for_set_minutes() {
        let mut restart = plan("restart", None);
        restart.warn = 5;
        restart.warn_text = Some("Back in a minute!".into());
        assert!(valid(&restart).is_ok());
        restart.warn = 7;
        assert!(valid(&restart).is_err());
        restart.warn = 5;
        restart.warn_text = Some("x".repeat(MAX_WARN_TEXT + 1));
        assert!(valid(&restart).is_err());
        let mut save = plan("save", None);
        save.warn = 5;
        assert!(valid(&save).is_err());
    }

    #[test]
    fn warnings_say_how_long_is_left_and_carry_the_note() {
        assert_eq!(warning("restart", 300, None), "The server restarts in 5 minutes.");
        assert_eq!(warning("stop", 60, Some("  ")), "The server stops in 1 minute.");
        assert_eq!(warning("restart", 30, Some("Grab your stuff!")), "The server restarts in 30 seconds. Grab your stuff!");
        assert_eq!(warning("stop", 1, None), "The server stops in 1 second.");
    }

    #[test]
    fn console_lines_lose_the_chat_slash() {
        assert_eq!(console_line("command", "/weather clear"), "weather clear");
        assert_eq!(console_line("say", " Restart soon "), "say Restart soon");
    }

    #[test]
    fn a_start_plan_starts_a_stopped_server_and_a_stop_plan_leaves_it_be() {
        let started = Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
        let seen = started.clone();
        let starter: Starter = Arc::new(move |id| seen.lock().unwrap().push(id));
        fire(&starter, "plan-test-x1", "stop", None);
        fire(&starter, "plan-test-x1", "save", None);
        assert!(started.lock().unwrap().is_empty());
        fire(&starter, "plan-test-x1", "start", None);
        assert_eq!(started.lock().unwrap().as_slice(), ["plan-test-x1"]);
    }
}
