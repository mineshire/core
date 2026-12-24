use std::collections::BTreeMap;
use std::fs;

use super::resolve;

pub(super) const FILE: &str = "mineshire-pack.json";

type Baseline = BTreeMap<String, Vec<String>>;

fn load(id: &str) -> Result<Baseline, String> {
    let path = resolve(id, FILE)?;
    match super::read_real(&path, super::MAX_RECORDS) {
        Ok(bytes) => Ok(serde_json::from_slice(&bytes).unwrap_or_default()),
        Err(_) => Ok(Baseline::new()),
    }
}

pub fn read_pack_files(id: &str, folder: &str) -> Result<Option<Vec<String>>, String> {
    Ok(load(id)?.remove(folder))
}

pub fn write_pack_files(id: &str, folder: &str) -> Result<Vec<String>, String> {
    let dir = resolve(id, folder)?;
    let mut names: Vec<String> = fs::read_dir(&dir)
        .map(|entries| {
            entries
                .flatten()
                .filter(|e| e.metadata().is_ok_and(|m| m.is_file()))
                .map(|e| e.file_name().to_string_lossy().into_owned())
                .collect()
        })
        .unwrap_or_default();
    names.sort();
    let mut all = load(id)?;
    all.insert(folder.to_string(), names.clone());
    let text = serde_json::to_string_pretty(&all).map_err(|e| e.to_string())?;
    fs::write(resolve(id, FILE)?, text).map_err(|e| format!("Couldn’t save the pack’s file list: {e}"))?;
    Ok(names)
}
