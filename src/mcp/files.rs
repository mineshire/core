use serde_json::{json, Value};

use super::permissions::Permission::{FilesRead, FilesWrite};
use super::tool::{forward, opt, req, tool, Tool, ID};
use crate::files::launch::{check_write, holds_restart_script, starts_programs, REFUSED};

pub const TOOLS: &[Tool] = &[
    tool("list_files", FilesRead, "Lists the files and folders inside a server’s folder. Leave path empty for the top level.", &[ID, opt("path", "string", "A folder inside the server, like “plugins”. Empty for the top.")]),
    tool("read_file", FilesRead, "Reads a text file of a server, such as server.properties or a plugin’s config.", &[ID, req("path", "string", "The file’s path inside the server, like “server.properties”."), opt("maxMb", "integer", "Largest file to read, in megabytes, 1 to 10. Default 2.")]),
    forward("search_files", "files_search", FilesRead, "Finds files in a server by name and by what is written inside them.", &[ID, req("query", "string", "The text to look for.")]),
    forward("list_logs", "logs_list", FilesRead, "Lists the server’s saved log and crash report files.", &[ID]),
    forward("read_log", "logs_read", FilesRead, "Reads one saved log or crash report. Use a path from list_logs.", &[ID, req("path", "string", "The path from list_logs.")]),
    tool("write_file", FilesWrite, "Writes a text file in a server, replacing what was there. Stop the server first for files it keeps open.", &[ID, req("path", "string", "The file’s path inside the server."), req("content", "string", "The whole new content of the file.")]),
    tool("create_file", FilesWrite, "Makes an empty file or a folder in a server.", &[ID, req("folder", "string", "The folder to make it in. Empty for the top level."), req("name", "string", "The new name, with no path in it."), req("isDir", "boolean", "True for a folder, false for a file.")]),
    tool("rename_file", FilesWrite, "Renames a file or folder in a server.", &[ID, req("path", "string", "The current path."), req("newName", "string", "The new name, with no path in it.")]),
    tool("move_file", FilesWrite, "Moves a file or folder into another folder of the same server.", &[ID, req("path", "string", "The current path."), req("folder", "string", "The folder to move it into.")]),
    forward("delete_file", "files_delete", FilesWrite, "Deletes a file or a folder with everything in it. This can’t be undone.", &[ID, req("path", "string", "The path to delete.")]),
];

fn joined(folder: &str, name: &str) -> String {
    if folder.is_empty() {
        name.to_string()
    } else {
        format!("{folder}/{name}")
    }
}

fn leaf(path: &str) -> &str {
    path.rsplit(['/', '\\']).next().unwrap_or(path)
}

fn targets(name: &str, args: &Value) -> Vec<String> {
    let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("").to_string();
    match name {
        "write_file" => vec![text("path")],
        "create_file" => vec![joined(&text("folder"), &text("name"))],
        "rename_file" => {
            let path = text("path");
            let parent = path.rsplit_once(['/', '\\']).map_or("", |(p, _)| p).to_string();
            vec![path, joined(&parent, &text("newName"))]
        }
        "move_file" => vec![text("path"), joined(&text("folder"), leaf(&text("path")))],
        _ => Vec::new(),
    }
}

const MAX_READ_MB: u64 = 10;

pub async fn call(name: &str, args: &Value) -> Option<Result<Value, String>> {
    let mut args = args.clone();
    let command = match name {
        "list_files" => "files_list",
        "read_file" => "files_read",
        "write_file" => "files_write",
        "create_file" => "files_create",
        "rename_file" => "files_rename",
        "move_file" => "files_move",
        _ => return None,
    };
    if targets(name, &args).iter().any(|path| starts_programs(path)) {
        return Some(Err(REFUSED.into()));
    }
    if matches!(name, "rename_file" | "move_file") && targets(name, &args).last().is_some_and(|path| holds_restart_script(path)) {
        return Some(Err(REFUSED.into()));
    }
    match name {
        "write_file" => {
            let text = |key: &str| args.get(key).and_then(Value::as_str).unwrap_or("");
            if let Err(error) = check_write(text("id"), text("path"), text("content")) {
                return Some(Err(error));
            }
        }
        "list_files" if args.get("path").is_none_or(Value::is_null) => args["path"] = json!(""),
        "read_file" => {
            let asked = args.get("maxMb").and_then(Value::as_u64).unwrap_or(2);
            args["maxMb"] = json!(asked.clamp(1, MAX_READ_MB));
        }
        _ => {}
    }
    Some(crate::api::call(command, args).await)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_move_is_checked_at_its_destination_too() {
        let args = json!({ "path": "notes.txt", "folder": "libraries/x" });
        assert!(targets("move_file", &args).iter().any(|p| starts_programs(p)));
        let args = json!({ "path": "notes.txt", "newName": "go.sh" });
        assert!(targets("rename_file", &args).iter().any(|p| starts_programs(p)));
    }

    #[test]
    fn a_restart_script_can_not_be_set_through_a_settings_file() {
        let id = "zz-restart-script";
        let dir = crate::paths::server_dir(id);
        std::fs::create_dir_all(dir.join("config")).unwrap();
        let ask = |name: &str, args: Value| crate::rt::block_on(call(name, &args)).unwrap();
        let set = ask("write_file", json!({ "id": id, "path": "config/paper-global.yml", "content": "watchdog:\n  restart-script: notes.txt\n" }));
        let other = ask("write_file", json!({ "id": id, "path": "config/paper-global.yml", "content": "watchdog:\n  early-warning-delay: 1\n" }));
        let renamed = ask("rename_file", json!({ "id": id, "path": "notes.yml", "newName": "spigot.yml" }));
        let _ = std::fs::remove_dir_all(dir);
        assert!(set.is_err() && renamed.is_err());
        assert!(other.is_ok(), "{other:?}");
    }
}
