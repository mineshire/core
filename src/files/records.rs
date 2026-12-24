use std::fs;

use super::resolve;

pub(super) const FILE: &str = "mineshire-addons.json";
const DAMAGED: &str = "mineshire-addons.damaged.json";

pub fn read_records(id: &str) -> Result<Option<String>, String> {
    let path = resolve(id, FILE)?;
    if !path.exists() {
        return Ok(None);
    }
    fs::read_to_string(&path).map(Some).map_err(|e| format!("Couldn’t read the list of installed projects: {e}"))
}

pub fn write_records(id: &str, content: &str) -> Result<(), String> {
    fs::write(resolve(id, FILE)?, content).map_err(|e| format!("Couldn’t save the list of installed projects: {e}"))
}

pub fn set_aside_records(id: &str) -> Result<(), String> {
    fs::rename(resolve(id, FILE)?, resolve(id, DAMAGED)?).map_err(|e| format!("Couldn’t set the damaged list aside: {e}"))
}
