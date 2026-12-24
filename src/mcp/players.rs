use serde_json::{json, Value};

use super::permissions::Permission::{Commands, Read};
use super::tool::{forward, opt, optional_text, req, text, tool, Tool, ID};

pub const TOOLS: &[Tool] = &[
    forward("player_info", "player_info", Read, "What Mineshire knows about one player of a server.", &[ID, req("name", "string", "The player’s name.")]),
    tool("player_action", Commands, "Runs a player command on a running server: give or take operator rights, add or remove someone from the whitelist, kick, ban or pardon.", &[
        ID,
        req("action", "string", "op, deop, whitelist_add, whitelist_remove, kick, ban or pardon."),
        req("player", "string", "The player’s name."),
        opt("reason", "string", "Shown to the player for kick and ban."),
    ]),
];

fn valid_player(name: &str) -> bool {
    (1..=17).contains(&name.chars().count()) && name.chars().all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '.')
}

fn clean_reason(reason: Option<String>) -> Result<String, String> {
    let reason = reason.unwrap_or_default();
    let reason = reason.trim();
    if reason.chars().count() > 100 || reason.chars().any(char::is_control) {
        return Err("Keep the reason to one line of at most 100 characters.".into());
    }
    Ok(reason.to_string())
}

fn command(action: &str, player: &str, reason: &str) -> Result<String, String> {
    let with_reason = |base: &str| if reason.is_empty() { format!("{base} {player}") } else { format!("{base} {player} {reason}") };
    Ok(match action {
        "op" => format!("op {player}"),
        "deop" => format!("deop {player}"),
        "whitelist_add" => format!("whitelist add {player}"),
        "whitelist_remove" => format!("whitelist remove {player}"),
        "pardon" => format!("pardon {player}"),
        "kick" => with_reason("kick"),
        "ban" => with_reason("ban"),
        other => return Err(format!("“{other}” isn’t an action. Use op, deop, whitelist_add, whitelist_remove, kick, ban or pardon.")),
    })
}

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    if name != "player_action" {
        return None;
    }
    Some(async {
        let id = text(args, "id")?;
        let player = text(args, "player")?;
        if !valid_player(&player) {
            return Err("A player name has 1 to 16 letters, digits or underscores.".into());
        }
        let line = command(&text(args, "action")?, &player, &clean_reason(optional_text(args, "reason"))?)?;
        crate::api::call("send_command", json!({ "id": id, "command": line })).await?;
        Ok(json!({ "ok": true, "ran": line }))
    }
    .await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_name_cannot_smuggle_a_second_command() {
        assert!(valid_player("Steve_01"));
        assert!(valid_player(".Bedrock"));
        assert!(!valid_player("Steve\nstop"));
        assert!(!valid_player("Steve stop"));
        assert!(!valid_player(""));
    }

    #[test]
    fn a_reason_stays_on_one_line() {
        assert!(clean_reason(Some("griefing\nstop".into())).is_err());
        assert_eq!(clean_reason(Some("  spam ".into())).unwrap(), "spam");
        assert!(clean_reason(Some("x".repeat(101))).is_err());
    }

    #[test]
    fn each_action_builds_the_matching_command() {
        assert_eq!(command("op", "A", "").unwrap(), "op A");
        assert_eq!(command("ban", "A", "spam").unwrap(), "ban A spam");
        assert_eq!(command("kick", "A", "").unwrap(), "kick A");
        assert_eq!(command("whitelist_add", "A", "").unwrap(), "whitelist add A");
        assert!(command("stop", "A", "").is_err());
    }
}
