use chrono::{DateTime, Local, TimeZone};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::path::Path;
use std::time::{Duration, Instant};

use crate::runtime::{Runtime, Status};
use crate::{meta, paths};

#[derive(Serialize, Deserialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct TimedBan {
    pub name: String,
    pub since: i64,
    pub until: i64,
}

const FILE: &str = "banned-players.json";
const DATE: &str = "%Y-%m-%d %H:%M:%S %z";
const MAX_SECONDS: i64 = 366 * 24 * 60 * 60;
const MAX_REASON: usize = 200;
const CONFIRM: Duration = Duration::from_secs(10);

fn entries(dir: &Path) -> Option<Vec<Value>> {
    serde_json::from_str(&paths::read_own_text(&dir.join(FILE))?).ok()
}

fn since(entries: &[Value], name: &str) -> Option<i64> {
    let entry = entries.iter().find(|e| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)))?;
    DateTime::parse_from_str(entry["created"].as_str()?, DATE).ok().map(|d| d.timestamp())
}

fn holds(entries: &[Value], ban: &TimedBan) -> bool {
    since(entries, &ban.name) == Some(ban.since)
}

pub fn list(id: &str) -> Result<Vec<TimedBan>, String> {
    let mut bans = meta::read(id)?.timed_bans;
    if !bans.is_empty() {
        let entries = entries(&paths::server_dir(id)).unwrap_or_default();
        bans.retain(|b| holds(&entries, b));
    }
    Ok(bans)
}

fn valid(name: &str, reason: &str, seconds: i64) -> Result<(), String> {
    if name.is_empty() || name.len() > 40 || name.starts_with('@') || name.chars().any(|c| c.is_whitespace() || c.is_control()) {
        return Err("That isn’t a player name.".into());
    }
    if reason.trim().is_empty() || reason.chars().count() > MAX_REASON || reason.chars().any(char::is_control) {
        return Err(format!("Give a reason of one line and at most {MAX_REASON} characters."));
    }
    if seconds <= 0 || seconds > MAX_SECONDS {
        return Err("The ban has to end later than now and within a year.".into());
    }
    Ok(())
}

pub fn ban_for(id: &str, name: &str, reason: &str, until: i64) -> Result<(), String> {
    valid(name, reason, until.saturating_sub(Local::now().timestamp()))?;
    if meta::read(id)?.edition != "java" {
        return Err("Only a Java server keeps a ban list.".into());
    }
    let slot = Runtime::global().slot(id);
    if slot.status() != Status::Running {
        return Err("The server has to be running first.".into());
    }
    let dir = paths::server_dir(id);
    let read = || entries(&dir).and_then(|e| since(&e, name));
    let before = read();
    if before.is_some() {
        slot.write_line(&format!("pardon {name}"))?;
    }
    slot.write_line(&format!("ban {name} {}", reason.trim()))?;
    let deadline = Instant::now() + CONFIRM;
    let since = loop {
        std::thread::sleep(Duration::from_millis(100));
        match read() {
            Some(at) if Some(at) != before => break at,
            _ if Instant::now() > deadline => {
                return Err(format!("The server didn’t confirm the ban, so it has no end time. Check the console and the Banned list for {name}."));
            }
            _ => {}
        }
    };
    let _turn = meta::turn();
    let mut server = meta::read(id)?;
    server.timed_bans.retain(|b| !b.name.eq_ignore_ascii_case(name));
    server.timed_bans.push(TimedBan { name: name.into(), since, until });
    meta::write(&server)
}

fn keep(id: &str, bans: &[TimedBan]) {
    let _turn = meta::turn();
    if let Ok(mut server) = meta::read(id) {
        server.timed_bans.retain(|b| bans.contains(b));
        let _ = meta::write(&server);
    }
}

pub fn lift_ended() {
    let now = Local::now().timestamp();
    for server in meta::list().into_iter().filter(|s| !s.timed_bans.is_empty()) {
        let slot = Runtime::global().slot(&server.id);
        if slot.status() != Status::Running {
            continue;
        }
        let Some(entries) = entries(&paths::server_dir(&server.id)) else { continue };
        let left: Vec<TimedBan> = server
            .timed_bans
            .iter()
            .filter(|b| holds(&entries, b) && (b.until > now || slot.write_line(&format!("pardon {}", b.name)).is_err()))
            .cloned()
            .collect();
        if left.len() < server.timed_bans.len() {
            keep(&server.id, &left);
        }
    }
}

pub fn before_start(id: &str) {
    let Ok(server) = meta::read(id) else { return };
    let dir = paths::server_dir(id);
    if server.timed_bans.is_empty() {
        return;
    }
    let Some(mut entries) = entries(&dir) else { return };
    let left = settle(&mut entries, &server.timed_bans, Local::now().timestamp());
    let saved = serde_json::to_vec_pretty(&entries).is_ok_and(|text| paths::replace_file(&dir.join(FILE), &text).is_ok());
    if saved {
        keep(id, &left);
    }
}

fn settle(entries: &mut Vec<Value>, bans: &[TimedBan], now: i64) -> Vec<TimedBan> {
    let mut left = Vec::new();
    for ban in bans.iter().filter(|b| holds(entries, b)).cloned().collect::<Vec<_>>() {
        let named = |e: &Value| e["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(&ban.name));
        if ban.until <= now {
            entries.retain(|e| !named(e));
            continue;
        }
        if let (Some(entry), Some(end)) = (entries.iter_mut().find(|e| named(e)), Local.timestamp_opt(ban.until, 0).single()) {
            entry["expires"] = Value::String(end.format(DATE).to_string());
        }
        left.push(ban);
    }
    left
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    const CREATED: &str = "2026-12-31 16:47:00 +0300";

    fn banned(name: &str) -> Value {
        json!({ "uuid": "u", "name": name, "created": CREATED, "source": "Server", "expires": "forever", "reason": "Griefing" })
    }

    fn timed(name: &str, minutes: i64) -> TimedBan {
        let since = DateTime::parse_from_str(CREATED, DATE).unwrap().timestamp();
        TimedBan { name: name.into(), since, until: since + minutes * 60 }
    }

    #[test]
    fn an_ended_ban_leaves_the_file_and_the_others_stay() {
        let mut entries = vec![banned("Steve"), banned("Alex"), banned("Herobrine")];
        let bans = [timed("steve", 60), timed("Alex", 1440)];
        let left = settle(&mut entries, &bans, bans[0].until);
        assert_eq!(left, [bans[1].clone()]);
        assert_eq!(entries.iter().map(|e| e["name"].as_str().unwrap()).collect::<Vec<_>>(), ["Alex", "Herobrine"]);
        let end = DateTime::parse_from_str(entries[0]["expires"].as_str().unwrap(), DATE).unwrap();
        assert_eq!(end.timestamp(), bans[1].until);
        assert_eq!(entries[1]["expires"], "forever");
    }

    #[test]
    fn a_newer_ban_of_the_same_player_is_never_lifted() {
        let mut newer = banned("Steve");
        newer["created"] = json!("2027-01-02 10:00:00 +0300");
        let mut entries = vec![newer];
        assert!(settle(&mut entries, &[timed("Steve", 60)], i64::MAX).is_empty());
        assert_eq!(entries.len(), 1);
    }

    #[test]
    fn names_reasons_and_lengths_that_could_do_harm_are_refused() {
        assert!(valid("Steve", "Griefing", 60).is_ok());
        assert!(valid(".Bedrock_Steve", "Griefing", MAX_SECONDS).is_ok());
        assert!(valid("@a", "Griefing", 60).is_err());
        assert!(valid("Steve Alex", "Griefing", 60).is_err());
        assert!(valid("Steve", " ", 60).is_err());
        assert!(valid("Steve", "one\nop Steve", 60).is_err());
        assert!(valid("Steve", "Griefing", 0).is_err());
        assert!(valid("Steve", "Griefing", MAX_SECONDS + 1).is_err());
    }
}
