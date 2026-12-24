
use super::*;
use crate::nbt::{self, Tag};

#[derive(Serialize, Clone, Default)]
#[serde(rename_all = "camelCase")]
pub struct Details {
    pub seed: Option<String>,
    pub level_type: Option<String>,
    pub game_mode: Option<String>,
    pub difficulty: Option<String>,
    pub hardcore: Option<bool>,
    pub version: Option<String>,
    pub last_played: Option<i64>,
    pub days: Option<i64>,
    pub spawn: Option<(i64, i64, i64)>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct WorldInfo {
    pub generated: bool,
    pub seed: Option<String>,
    pub level_type: Option<String>,
}

const GAME_MODES: [&str; 4] = ["survival", "creative", "adventure", "spectator"];
const DIFFICULTIES: [&str; 4] = ["peaceful", "easy", "normal", "hard"];

fn named(tag: Option<&Tag>, names: &[&str]) -> Option<String> {
    let tag = tag?;
    if let Some(text) = tag.text() {
        return Some(text.trim_start_matches("minecraft:").to_lowercase());
    }
    names.get(usize::try_from(tag.int()?).ok()?).map(|n| (*n).to_string())
}

fn spawn_of(data: &Tag) -> Option<(i64, i64, i64)> {
    if let Some(Tag::Ints(pos)) = data.get("spawn").and_then(|s| s.get("pos")) {
        if let [x, y, z] = pos[..] {
            return Some((i64::from(x), i64::from(y), i64::from(z)));
        }
    }
    Some((data.get("SpawnX")?.int()?, data.get("SpawnY")?.int()?, data.get("SpawnZ")?.int()?))
}

fn level_type_of(settings: Option<&Tag>) -> Option<String> {
    let generator = settings?.get("dimensions")?.get("minecraft:overworld")?.get("generator")?;
    if generator.get("type").and_then(Tag::text) == Some("minecraft:flat") {
        return Some("flat".to_string());
    }
    let preset = generator.get("settings").and_then(Tag::text)?;
    Some(
        match preset.trim_start_matches("minecraft:") {
            "large_biomes" => "large_biomes",
            "amplified" => "amplified",
            _ => "normal",
        }
        .to_string(),
    )
}

pub fn details_of(folder: &Path) -> Option<Details> {
    let bytes = paths::read_own(&folder.join("level.dat")).ok()?;
    let root = Tag::Compound(nbt::read_gzip(&bytes).ok()?);
    let data = root.get("Data")?;
    let settings = data.get("WorldGenSettings");

    let seed = settings
        .and_then(|s| s.get("seed"))
        .or_else(|| data.get("RandomSeed"))
        .and_then(Tag::int)
        .map(|n| n.to_string());

    Some(Details {
        seed,
        level_type: level_type_of(settings),
        game_mode: named(data.get("GameType"), &GAME_MODES),
        difficulty: named(data.get("Difficulty"), &DIFFICULTIES),
        hardcore: data.get("hardcore").and_then(Tag::int).map(|v| v != 0),
        version: data.get("Version").and_then(|v| v.get("Name")).and_then(Tag::text).map(str::to_string),
        last_played: data.get("LastPlayed").and_then(Tag::int).filter(|ms| *ms > 0),
        days: data.get("DayTime").or_else(|| data.get("Time")).and_then(Tag::int).map(|ticks| ticks / 24_000),
        spawn: spawn_of(data),
    })
}

pub fn info(id: &str) -> Result<WorldInfo, String> {
    let folder = dir(id)?.join(active_name(id)?);
    Ok(match details_of(&folder) {
        Some(d) => WorldInfo { generated: true, seed: d.seed, level_type: d.level_type },
        None if folder.join("level.dat").is_file() => WorldInfo { generated: true, seed: None, level_type: None },
        None => WorldInfo { generated: false, seed: None, level_type: None },
    })
}
