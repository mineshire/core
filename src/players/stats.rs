use serde::Serialize;
use serde_json::Value;
use std::path::Path;

#[derive(Serialize, Debug, Default, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct Stats {
    pub play_ticks: i64,
    pub deaths: i64,
    pub mob_kills: i64,
    pub player_kills: i64,
    pub distance_cm: i64,
    pub blocks_mined: i64,
    pub jumps: i64,
    pub damage_dealt: i64,
    pub damage_taken: i64,
}

pub fn read(world: &Path, uuid: &str) -> Option<Stats> {
    let file = ["players/stats", "stats"].iter().map(|d| world.join(d).join(format!("{uuid}.json"))).find(|p| p.is_file())?;
    parse(&crate::paths::read_own_text(&file)?)
}

fn parse(text: &str) -> Option<Stats> {
    let root: Value = serde_json::from_str(text).ok()?;
    let stats = root.get("stats")?;
    let custom = stats.get("minecraft:custom");
    let one = |key: &str| custom.and_then(|c| c.get(key)).and_then(Value::as_i64).unwrap_or(0);
    let total = |group: Option<&Value>, keep: &dyn Fn(&str) -> bool| {
        group.and_then(Value::as_object).map_or(0, |m| m.iter().filter(|(k, _)| keep(k)).filter_map(|(_, v)| v.as_i64()).fold(0, i64::saturating_add))
    };
    Some(Stats {
        play_ticks: one("minecraft:play_time").max(one("minecraft:play_one_minute")),
        deaths: one("minecraft:deaths"),
        mob_kills: one("minecraft:mob_kills"),
        player_kills: one("minecraft:player_kills"),
        distance_cm: total(custom, &|k| k.ends_with("_one_cm")),
        blocks_mined: total(stats.get("minecraft:mined"), &|_| true),
        jumps: one("minecraft:jump"),
        damage_dealt: one("minecraft:damage_dealt"),
        damage_taken: one("minecraft:damage_taken"),
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn adds_up_the_counters_the_game_writes() {
        let text = r#"{"stats":{
            "minecraft:mined":{"minecraft:stone":10,"minecraft:dirt":5},
            "minecraft:custom":{"minecraft:play_time":17281,"minecraft:walk_one_cm":100,"minecraft:fly_one_cm":50,
              "minecraft:mob_kills":43,"minecraft:jump":36,"minecraft:damage_dealt":4026,"minecraft:deaths":2}
        },"DataVersion":5023}"#;
        let stats = parse(text).unwrap();
        assert_eq!(stats.play_ticks, 17281);
        assert_eq!(stats.distance_cm, 150);
        assert_eq!(stats.blocks_mined, 15);
        assert_eq!((stats.mob_kills, stats.jumps, stats.deaths, stats.player_kills), (43, 36, 2, 0));
    }
}
