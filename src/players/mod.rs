
use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

mod items;
mod stats;

use super::nbt::{self, Tag};
use super::{paths, worlds};
pub use items::{Enchantment, Item};
pub use stats::Stats;
use items::{items, worn};

#[derive(Serialize, Debug, Default)]
#[serde(rename_all = "camelCase")]
pub struct PlayerInfo {
    pub uuid: Option<String>,
    pub has_data: bool,
    pub saved_at: u64,
    pub health: Option<f64>,
    pub food: Option<i64>,
    pub saturation: Option<f64>,
    pub xp_level: i64,
    pub xp_progress: f64,
    pub game_mode: Option<String>,
    pub dimension: Option<String>,
    pub position: Option<[f64; 3]>,
    pub inventory: Vec<Item>,
    pub ender_chest: Vec<Item>,
    pub effects: Vec<Effect>,
    pub death: Option<Place>,
    pub spawn: Option<Place>,
    pub stats: Option<Stats>,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Effect {
    pub id: String,
    pub amplifier: i64,
    pub duration: i64,
}

#[derive(Serialize, Debug, PartialEq)]
pub struct Place {
    pub dimension: String,
    pub pos: [i64; 3],
}

fn effects(root: &Tag) -> Vec<Effect> {
    root.get("active_effects")
        .or_else(|| root.get("ActiveEffects"))
        .and_then(Tag::list)
        .unwrap_or_default()
        .iter()
        .filter_map(|e| {
            Some(Effect {
                id: e.get("id")?.text()?.to_string(),
                amplifier: e.get("amplifier").and_then(Tag::int).unwrap_or(0),
                duration: e.get("duration").and_then(Tag::int).unwrap_or(0),
            })
        })
        .collect()
}

fn place(tag: Option<&Tag>) -> Option<Place> {
    let tag = tag?;
    let pos = match tag.get("pos")? {
        Tag::Ints(p) if p.len() == 3 => [p[0] as i64, p[1] as i64, p[2] as i64],
        _ => return None,
    };
    Some(Place { dimension: tag.get("dimension").and_then(Tag::text).unwrap_or("minecraft:overworld").to_string(), pos })
}

fn spawn(root: &Tag) -> Option<Place> {
    if let Some(found) = place(root.get("respawn")) {
        return Some(found);
    }
    let at = |key: &str| root.get(key).and_then(Tag::int);
    Some(Place {
        dimension: root.get("SpawnDimension").and_then(Tag::text).unwrap_or("minecraft:overworld").to_string(),
        pos: [at("SpawnX")?, at("SpawnY")?, at("SpawnZ")?],
    })
}

fn plain_uuid(uuid: &str) -> bool {
    (32..=36).contains(&uuid.len()) && uuid.chars().all(|c| c.is_ascii_hexdigit() || c == '-')
}

fn uuid_of(id: &str, name: &str) -> Option<String> {
    let dir = paths::server_dir(id);
    for file in ["usercache.json", "ops.json", "whitelist.json", "banned-players.json"] {
        let Some(text) = paths::read_own_text(&dir.join(file)) else { continue };
        let Ok(list) = serde_json::from_str::<Vec<serde_json::Value>>(&text) else { continue };
        let found = list.iter().find(|p| p["name"].as_str().is_some_and(|n| n.eq_ignore_ascii_case(name)));
        if let Some(uuid) = found.and_then(|p| p["uuid"].as_str()).filter(|u| plain_uuid(u)) {
            return Some(uuid.to_string());
        }
    }
    None
}

pub fn known(id: &str) -> Result<Vec<String>, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let dir = paths::server_dir(id);
    let Some(world) = world_dir(id) else { return Ok(Vec::new()) };
    let Some(saves) = ["playerdata", "players/data"].iter().map(|d| world.join(d)).find(|p| p.is_dir()) else {
        return Ok(Vec::new());
    };

    let mut names = std::collections::HashMap::new();
    for file in ["usercache.json", "ops.json", "whitelist.json", "banned-players.json"] {
        let Some(text) = paths::read_own_text(&dir.join(file)) else { continue };
        let Ok(list) = serde_json::from_str::<Vec<serde_json::Value>>(&text) else { continue };
        for p in &list {
            if let (Some(uuid), Some(name)) = (p["uuid"].as_str(), p["name"].as_str()) {
                names.entry(uuid.to_ascii_lowercase()).or_insert_with(|| name.to_string());
            }
        }
    }

    let mut found: Vec<String> = fs::read_dir(saves)
        .map_err(|e| format!("The player saves couldn’t be read: {e}"))?
        .filter_map(|entry| {
            let path = entry.ok()?.path();
            if path.extension()? != "dat" {
                return None;
            }
            names.get(&path.file_stem()?.to_str()?.to_ascii_lowercase()).cloned()
        })
        .collect();
    found.sort_by_key(|n| n.to_lowercase());
    found.dedup();
    Ok(found)
}

fn world_dir(id: &str) -> Option<PathBuf> {
    Some(paths::server_dir(id).join(worlds::active_name(id).ok()?))
}

fn save_file(id: &str, uuid: &str) -> Option<PathBuf> {
    let world = world_dir(id)?;
    ["playerdata", "players/data"].iter().map(|dir| world.join(dir).join(format!("{uuid}.dat"))).find(|p| p.is_file())
}

fn mode_name(tag: Option<&Tag>) -> Option<String> {
    Some(match tag?.int()? {
        0 => "survival",
        1 => "creative",
        2 => "adventure",
        3 => "spectator",
        _ => return None,
    }
    .to_string())
}

pub fn info(id: &str, name: &str) -> Result<PlayerInfo, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let uuid = uuid_of(id, name);
    let mut info = PlayerInfo { uuid: uuid.clone(), ..PlayerInfo::default() };
    let Some(path) = uuid.as_deref().and_then(|u| save_file(id, u)) else { return Ok(info) };

    let bytes = paths::read_own(&path)?;
    let root = Tag::Compound(nbt::read_gzip(&bytes)?);

    info.has_data = true;
    info.saved_at = fs::metadata(&path)
        .and_then(|m| m.modified())
        .ok()
        .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
        .map_or(0, |d| d.as_millis() as u64);
    info.health = root.get("Health").and_then(Tag::float);
    info.food = root.get("foodLevel").and_then(Tag::int);
    info.saturation = root.get("foodSaturationLevel").and_then(Tag::float);
    info.xp_level = root.get("XpLevel").and_then(Tag::int).unwrap_or(0);
    info.xp_progress = root.get("XpP").and_then(Tag::float).unwrap_or(0.0).clamp(0.0, 1.0);
    info.game_mode = mode_name(root.get("playerGameType"));
    info.dimension = root.get("Dimension").and_then(Tag::text).map(str::to_string);
    info.position = root.get("Pos").and_then(Tag::list).and_then(|p| match p {
        [x, y, z] => Some([x.float()?, y.float()?, z.float()?]),
        _ => None,
    });
    info.inventory = items(root.get("Inventory"));
    for gear in worn(&root) {
        if !info.inventory.iter().any(|i| i.slot == gear.slot) {
            info.inventory.push(gear);
        }
    }
    info.ender_chest = items(root.get("EnderItems"));
    info.effects = effects(&root);
    info.death = place(root.get("LastDeathLocation"));
    info.spawn = spawn(&root);
    info.stats = world_dir(id).zip(uuid.as_deref()).and_then(|(world, u)| stats::read(&world, u));
    Ok(info)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::collections::HashMap;

    fn compound(pairs: Vec<(&str, Tag)>) -> Tag {
        Tag::Compound(pairs.into_iter().map(|(k, v)| (k.to_string(), v)).collect::<HashMap<_, _>>())
    }

    #[test]
    fn reads_effects_and_places() {
        let root = compound(vec![
            ("active_effects", Tag::List(vec![compound(vec![
                ("id", Tag::Text("minecraft:speed".into())),
                ("amplifier", Tag::Byte(1)),
                ("duration", Tag::Int(1200)),
            ])])),
            ("LastDeathLocation", compound(vec![("dimension", Tag::Text("minecraft:the_nether".into())), ("pos", Tag::Ints(vec![1, 64, -3]))])),
            ("respawn", compound(vec![("dimension", Tag::Text("minecraft:overworld".into())), ("pos", Tag::Ints(vec![10, 70, 20]))])),
        ]);
        assert_eq!(effects(&root), vec![Effect { id: "minecraft:speed".into(), amplifier: 1, duration: 1200 }]);
        assert_eq!(place(root.get("LastDeathLocation")), Some(Place { dimension: "minecraft:the_nether".into(), pos: [1, 64, -3] }));
        assert_eq!(spawn(&root), Some(Place { dimension: "minecraft:overworld".into(), pos: [10, 70, 20] }));
    }

    #[test]
    fn reads_the_spawn_point_of_old_saves() {
        let root = compound(vec![("SpawnX", Tag::Int(5)), ("SpawnY", Tag::Int(65)), ("SpawnZ", Tag::Int(-7))]);
        assert_eq!(spawn(&root), Some(Place { dimension: "minecraft:overworld".into(), pos: [5, 65, -7] }));
        assert_eq!(spawn(&compound(vec![])), None);
    }
}
