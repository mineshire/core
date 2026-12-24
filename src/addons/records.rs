use serde_json::{json, Map, Value};
use tokio::sync::Mutex;

use super::{Addon, Project};
use crate::files;

static LOCK: Mutex<()> = Mutex::const_new(());

async fn load(server_id: &str) -> Result<Map<String, Value>, String> {
    let Some(text) = files::read_records(server_id)? else { return Ok(Map::new()) };
    if text.trim().is_empty() {
        return Ok(Map::new());
    }
    match serde_json::from_str::<Value>(&text) {
        Ok(Value::Object(map)) => Ok(map),
        _ => {
            files::set_aside_records(server_id)?;
            Ok(Map::new())
        }
    }
}

pub async fn read(server_id: &str) -> Map<String, Value> {
    load(server_id).await.unwrap_or_default()
}

async fn change(server_id: &str, edit: impl FnOnce(&mut Map<String, Value>)) {
    let _held = LOCK.lock().await;
    let Ok(mut records) = load(server_id).await else { return };
    edit(&mut records);
    if let Ok(text) = serde_json::to_string_pretty(&Value::Object(records)) {
        let _ = files::write_records(server_id, &text);
    }
}

pub async fn remember(server_id: &str, folder: &str, project: &Project, addon: &Addon) {
    let record = json!({ "project": project, "versionId": addon.version_id, "versionNumber": addon.version_name });
    let key = format!("{folder}/{}", addon.file_name);
    change(server_id, |records| {
        records.insert(key, record);
    })
    .await;
}

pub async fn forget(server_id: &str, folder: &str, file: &str) {
    let key = format!("{folder}/{file}");
    change(server_id, |records| {
        records.remove(&key);
    })
    .await;
}
