use serde::Serialize;
use std::collections::BTreeMap;
use std::fs;
use std::path::Path;

use super::dir_size;
use super::pack::{self, WorldPack};

#[derive(Serialize, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
pub struct WorldDatapack {
    pub name: String,
    pub size: u64,
}

#[derive(Serialize, Clone, Debug, PartialEq, Default)]
#[serde(rename_all = "camelCase")]
pub struct WorldContents {
    pub datapacks: Vec<WorldDatapack>,
    pub pack: Option<WorldPack>,
}

fn in_zip(source: &Path) -> Result<Vec<WorldDatapack>, String> {
    let mut zip = pack::open(source)?;
    let list = pack::names(&mut zip)?;
    let Some(root) = pack::world_root(&list) else { return Ok(Vec::new()) };
    let prefix = if root.is_empty() { "datapacks/".to_string() } else { format!("{root}/datapacks/") };
    let mut found: BTreeMap<String, (u64, bool)> = BTreeMap::new();
    for (i, name) in list.iter().enumerate() {
        let Some(rest) = name.strip_prefix(&prefix) else { continue };
        if rest.is_empty() || name.ends_with('/') {
            continue;
        }
        let (head, tail) = rest.split_once('/').unwrap_or((rest, ""));
        let size = zip.by_index_raw(i).map(|e| e.size()).unwrap_or(0);
        let entry = found.entry(head.to_string()).or_insert((0, false));
        entry.0 += size;
        entry.1 |= tail == "pack.mcmeta";
    }
    Ok(found
        .into_iter()
        .filter(|(name, (_, meta))| *meta || name.to_lowercase().ends_with(".zip"))
        .map(|(name, (size, _))| WorldDatapack { name, size })
        .collect())
}

fn in_folder(source: &Path) -> Vec<WorldDatapack> {
    if !source.join("level.dat").is_file() {
        return Vec::new();
    }
    let mut all = Vec::new();
    for entry in fs::read_dir(source.join("datapacks")).into_iter().flatten().flatten() {
        let path = entry.path();
        let name = entry.file_name().to_string_lossy().into_owned();
        if path.is_dir() {
            if path.join("pack.mcmeta").is_file() {
                all.push(WorldDatapack { name, size: dir_size(&path) });
            }
        } else if name.to_lowercase().ends_with(".zip") {
            all.push(WorldDatapack { size: entry.metadata().map(|m| m.len()).unwrap_or(0), name });
        }
    }
    all.sort_by(|a, b| a.name.cmp(&b.name));
    all
}

pub fn contents(source: &Path) -> Result<WorldContents, String> {
    let datapacks = if source.is_dir() { in_folder(source) } else { in_zip(source)? };
    let pack = pack::find_pack(source).ok().flatten();
    Ok(WorldContents { datapacks, pack })
}
