use reqwest::{Client, Response, StatusCode};
use serde_json::{json, Value};

use super::dropbox::{header_json, path_of, Access, CONTENT};
use super::{beyond, sending, Remote};
use crate::paths;

const API: &str = "https://api.dropboxapi.com/2";
pub const REFUSED: &str = "Dropbox didn’t accept the saved sign-in. Try again, or connect Dropbox again.";

pub fn network(_: reqwest::Error) -> String {
    "Couldn’t reach Dropbox. Check the internet connection and try again.".to_string()
}

pub fn unreadable() -> String {
    "Dropbox answered in a way Mineshire can’t read.".to_string()
}

fn explain(status: StatusCode, body: &str) -> String {
    if status == StatusCode::UNAUTHORIZED {
        return REFUSED.into();
    }
    if status == StatusCode::TOO_MANY_REQUESTS || body.contains("too_many_write_operations") {
        return "Dropbox asked the app to slow down. Try again in a minute.".into();
    }
    if body.contains("insufficient_space") {
        return "Your Dropbox is full. Free some space there and try again.".into();
    }
    if body.contains("not_found") {
        return "That file isn’t in Dropbox any more.".into();
    }
    format!("Dropbox answered with an error ({}).", status.as_u16())
}

async fn check(answer: Response) -> Result<Response, String> {
    if answer.status().is_success() {
        return Ok(answer);
    }
    let status = answer.status();
    Err(explain(status, &answer.text().await.unwrap_or_default()))
}

async fn send(client: &Client, access: &Access, path: &str, body: Option<Value>) -> Result<Response, String> {
    let token = access().await?;
    let mut request = client.post(format!("{API}{path}")).bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.map_err(network)
}

async fn ask(client: &Client, access: &Access, path: &str, body: Option<Value>) -> Result<Value, String> {
    check(send(client, access, path, body).await?).await?.json().await.map_err(|_| unreadable())
}

async fn missing_or_ok(answer: Response) -> Result<bool, String> {
    if answer.status().is_success() {
        return Ok(false);
    }
    let status = answer.status();
    let body = answer.text().await.unwrap_or_default();
    if status == StatusCode::CONFLICT && body.contains("not_found") {
        return Ok(true);
    }
    Err(explain(status, &body))
}

pub(super) fn parts(path: &str) -> Option<(&str, &str)> {
    let (server, file) = path.strip_prefix('/')?.split_once('/')?;
    (paths::valid_id(server) && !file.contains(['/', '\\']) && file.to_lowercase().ends_with(".zip")).then_some((server, file))
}

pub fn valid_path(path: &str) -> bool {
    parts(path).is_some()
}

fn backup(entry: &Value) -> Option<Remote> {
    if entry[".tag"] != "file" {
        return None;
    }
    let id = entry["path_lower"].as_str()?;
    let (server, _) = parts(id)?;
    let created = entry["server_modified"]
        .as_str()
        .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
        .map_or(0, |time| time.timestamp_millis().max(0) as u64);
    Some(Remote {
        id: id.to_string(),
        server_id: server.to_string(),
        file: entry["name"].as_str()?.to_string(),
        size: entry["size"].as_u64().unwrap_or(0),
        created,
    })
}

async fn folder(client: &Client, access: &Access, path: &str) -> Result<Vec<Remote>, String> {
    let answer = send(client, access, "/files/list_folder", Some(json!({ "path": path, "recursive": true }))).await?;
    let status = answer.status();
    if status == StatusCode::CONFLICT {
        let body = answer.text().await.unwrap_or_default();
        return if body.contains("not_found") { Ok(Vec::new()) } else { Err(explain(status, &body)) };
    }
    let mut page: Value = check(answer).await?.json().await.map_err(|_| unreadable())?;
    let mut all = Vec::new();
    loop {
        all.extend(page["entries"].as_array().ok_or_else(unreadable)?.iter().filter_map(backup));
        if page["has_more"] != true || all.len() >= 20_000 {
            break;
        }
        let cursor = page["cursor"].clone();
        page = ask(client, access, "/files/list_folder/continue", Some(json!({ "cursor": cursor }))).await?;
    }
    all.sort_by_key(|b| std::cmp::Reverse(b.created));
    Ok(all)
}

pub async fn list(client: &Client, access: &Access) -> Result<Vec<Remote>, String> {
    folder(client, access, "").await
}

pub async fn account(client: &Client, access: &Access) -> Result<(Option<String>, Option<String>), String> {
    let found = ask(client, access, "/users/get_current_account", None).await?;
    let text = |value: &Value| value.as_str().map(str::to_string);
    Ok((text(&found["email"]), text(&found["name"]["display_name"])))
}

pub async fn exists(client: &Client, access: &Access, server_id: &str, file: &str) -> Result<bool, String> {
    let answer = send(client, access, "/files/get_metadata", Some(json!({ "path": path_of(server_id, file) }))).await?;
    Ok(!missing_or_ok(answer).await?)
}

async fn remove(client: &Client, access: &Access, path: &str) -> Result<(), String> {
    let answer = send(client, access, "/files/delete_v2", Some(json!({ "path": path }))).await?;
    missing_or_ok(answer).await.map(|_| ())
}

fn empty(page: &Value) -> bool {
    page["has_more"] == false && page["entries"].as_array().is_some_and(Vec::is_empty)
}

async fn drop_empty_folder(client: &Client, access: &Access, server_id: &str) -> Result<(), String> {
    let folder = format!("/{server_id}");
    let page = ask(client, access, "/files/list_folder", Some(json!({ "path": folder }))).await?;
    if !empty(&page) || sending(server_id) {
        return Ok(());
    }
    remove(client, access, &folder).await
}

pub async fn delete(client: &Client, access: &Access, path: &str) -> Result<(), String> {
    let (server, _) = parts(path).ok_or("That backup doesn’t exist.")?;
    remove(client, access, path).await?;
    let _ = drop_empty_folder(client, access, server).await;
    Ok(())
}

pub async fn rename(client: &Client, access: &Access, path: &str, name: &str) -> Result<(), String> {
    let (server, _) = parts(path).ok_or("That backup doesn’t exist.")?;
    let target = path_of(server, name);
    ask(client, access, "/files/move_v2", Some(json!({ "from_path": path, "to_path": target, "autorename": false }))).await.map(|_| ())
}

pub async fn download(client: &Client, token: &str, path: &str) -> Result<Response, String> {
    let answer = client
        .post(format!("{CONTENT}/download"))
        .bearer_auth(token)
        .header("Dropbox-API-Arg", header_json(&json!({ "path": path })))
        .send()
        .await
        .map_err(network)?;
    check(answer).await
}

pub async fn prune(client: &Client, access: &Access, server_id: &str, keep: u32, protect: Option<&str>) -> Result<(), String> {
    if keep < 1 {
        return Ok(());
    }
    let all = folder(client, access, &format!("/{server_id}")).await?;
    for old in beyond(&all, server_id, keep, protect) {
        remove(client, access, &old.id).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_backups_in_a_server_folder_are_accepted() {
        assert!(valid_path("/survival-ab12/1700.zip"));
        assert!(!valid_path("/1700.zip"));
        assert!(!valid_path("/survival-ab12/inner/1700.zip"));
        assert!(!valid_path("/../1700.zip"));
        assert!(!valid_path("/survival-ab12/notes.txt"));
    }

    #[test]
    fn only_a_folder_with_nothing_left_counts_as_empty() {
        assert!(empty(&json!({ "entries": [], "has_more": false })));
        assert!(!empty(&json!({ "entries": [], "has_more": true })));
        assert!(!empty(&json!({ "entries": [{ ".tag": "file" }], "has_more": false })));
        assert!(!empty(&json!({})));
    }

    #[test]
    fn a_dropbox_file_becomes_a_backup() {
        let entry = json!({ ".tag": "file", "name": "1700.zip", "path_lower": "/survival-ab12/1700.zip", "size": 10, "server_modified": "2026-10-11T12:00:00Z" });
        let found = backup(&entry).unwrap();
        assert_eq!(found.server_id, "survival-ab12");
        assert_eq!(found.created, 1_791_720_000_000);
        assert!(backup(&json!({ ".tag": "folder", "path_lower": "/survival-ab12" })).is_none());
    }
}
