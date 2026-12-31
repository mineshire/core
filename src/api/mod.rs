use serde::de::DeserializeOwned;
use serde_json::Value;

mod backups;
mod exports;
mod files;
mod imports;
mod performance;
mod servers;
mod worlds;

pub struct Args(pub Value);

impl Args {
    pub fn get<T: DeserializeOwned>(&self, key: &str) -> Result<T, String> {
        let value = self.0.get(key).cloned().unwrap_or(Value::Null);
        serde_json::from_value(value).map_err(|_| format!("The request is missing or has a wrong value for “{key}”."))
    }
}

pub fn reply<T: serde::Serialize>(value: T) -> Result<Value, String> {
    serde_json::to_value(value).map_err(|e| e.to_string())
}

pub async fn call(command: &str, args: Value) -> Result<Value, String> {
    let args = Args(args);
    if let Some(done) = servers::call(command, &args).await {
        return done;
    }
    if let Some(done) = files::call(command, &args).await {
        return done;
    }
    if let Some(done) = backups::call(command, &args).await {
        return done;
    }
    if let Some(done) = imports::call(command, &args).await {
        return done;
    }
    if let Some(done) = worlds::call(command, &args).await {
        return done;
    }
    if let Some(done) = exports::call(command, &args).await {
        return done;
    }
    if let Some(done) = performance::call(command, &args).await {
        return done;
    }
    Err(format!("This device doesn’t know “{command}”."))
}

pub fn supported() -> &'static [&'static str] {
    &[
        "list_servers", "system_memory", "system_usage", "local_address", "local_addresses", "server_states", "install_server", "install_cancel", "upgrade_server", "repair_server", "start_server",
        "stop_server", "stop_when_empty", "kill_server", "send_command", "timed_bans", "ban_for", "server_logs", "server_path", "server_java", "server_icon", "delete_server", "set_pinned", "server_update",
        "server_set_icon", "players_known", "player_info", "item_picture", "duplicate_server", "files_search", "files_list", "files_read",
        "files_read_image", "files_history", "files_history_read", "files_write", "files_delete", "files_download", "files_create", "files_zip", "files_rename",
        "files_move", "files_addon_list", "files_addon_hash", "files_addon_fingerprints", "logs_list", "logs_read", "logs_delete",
        "logs_clear", "pack_files_read", "pack_files_write", "addon_records_read", "addon_records_write",
        "addon_records_set_aside", "backup_list", "backup_create", "backup_restore", "backup_delete", "backup_rename",
        "backup_keep", "backup_set_keep", "schedule_list", "schedule_set", "schedule_delete", "upload_chunk", "upload_finish",
        "upload_discard", "files_import", "import_addon", "import_datapack", "import_world", "files_download_many", "world_list",
        "world_info", "world_active", "world_activate", "world_delete", "world_new", "world_rename", "world_duplicate",
        "download_read", "server_export", "server_pack", "server_receive", "world_export", "files_pack", "world_find_pack", "world_stash_pack", "pending_settings",
        "pending_settings_done", "backup_to", "backup_set_to", "backup_cloud", "backup_send",
        "backup_fetch", "world_backup_list", "world_backup_create", "world_backup_restore", "world_backup_delete",
        "performance_list", "performance_read", "performance_busy", "performance_keep", "performance_set_keep",
    ]
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn an_unknown_command_is_refused_in_plain_words() {
        let error = crate::rt::block_on(call("format_the_disk", json!({}))).unwrap_err();
        assert!(error.contains("format_the_disk"));
    }

    #[test]
    fn a_missing_argument_names_what_is_missing() {
        let error = crate::rt::block_on(call("files_list", json!({ "path": "" }))).unwrap_err();
        assert!(error.contains("“id”"), "{error}");
    }

    #[test]
    fn every_listed_command_is_answered_by_some_handler() {
        for name in supported() {
            let answer = crate::rt::block_on(call(name, json!({})));
            if let Err(error) = answer {
                assert!(!error.contains("doesn’t know"), "{name} has no handler");
            }
        }
    }
}
