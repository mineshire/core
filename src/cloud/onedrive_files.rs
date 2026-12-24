use reqwest::{Client, Method, Response, StatusCode};
use serde_json::{json, Value};

use super::dropbox::Access;
use super::dropbox_files::parts;
use super::{beyond, sending, Remote};
use crate::paths;

const ME: &str = "https://graph.microsoft.com/v1.0/me";
const ROOT: &str = "https://graph.microsoft.com/v1.0/me/drive/special/approot";
pub const REFUSED: &str = "OneDrive didn’t accept the saved sign-in. Try again, or connect OneDrive again.";

pub use super::dropbox::path_of;
pub use super::dropbox_files::valid_path;

pub fn network(_: reqwest::Error) -> String {
    "Couldn’t reach OneDrive. Check the internet connection and try again.".to_string()
}

pub fn unreadable() -> String {
    "OneDrive answered in a way Mineshire can’t read.".to_string()
}

fn encode(text: &str) -> String {
    let mut out = String::new();
    for byte in text.bytes() {
        if byte.is_ascii_alphanumeric() || matches!(byte, b'-' | b'.' | b'_' | b'~') {
            out.push(byte as char);
        } else {
            out.push_str(&format!("%{byte:02X}"));
        }
    }
    out
}

fn at(path: &str) -> String {
    format!("{ROOT}:{}:", path.split('/').map(encode).collect::<Vec<_>>().join("/"))
}

fn explain(status: StatusCode, body: &str) -> String {
    if status == StatusCode::UNAUTHORIZED {
        return REFUSED.into();
    }
    if status == StatusCode::TOO_MANY_REQUESTS || status == StatusCode::SERVICE_UNAVAILABLE {
        return "OneDrive asked the app to slow down. Try again in a minute.".into();
    }
    if status == StatusCode::INSUFFICIENT_STORAGE || body.contains("quotaLimitReached") {
        return "Your OneDrive is full. Free some space there and try again.".into();
    }
    if body.contains("nameAlreadyExists") {
        return "A backup with that name is already in OneDrive.".into();
    }
    if status == StatusCode::NOT_FOUND {
        return "That file isn’t in OneDrive any more.".into();
    }
    format!("OneDrive answered with an error ({}).", status.as_u16())
}

async fn check(answer: Response) -> Result<Response, String> {
    if answer.status().is_success() {
        return Ok(answer);
    }
    let status = answer.status();
    Err(explain(status, &answer.text().await.unwrap_or_default()))
}

async fn send(client: &Client, access: &Access, method: Method, url: &str, body: Option<Value>) -> Result<Response, String> {
    let token = access().await?;
    let mut request = client.request(method, url).bearer_auth(token);
    if let Some(body) = body {
        request = request.json(&body);
    }
    request.send().await.map_err(network)
}

async fn ask(client: &Client, access: &Access, method: Method, url: &str, body: Option<Value>) -> Result<Value, String> {
    check(send(client, access, method, url, body).await?).await?.json().await.map_err(|_| unreadable())
}

async fn missing_or_ok(answer: Response) -> Result<bool, String> {
    if answer.status() == StatusCode::NOT_FOUND {
        return Ok(true);
    }
    check(answer).await.map(|_| false)
}

async fn children(client: &Client, access: &Access, url: &str) -> Result<Option<Vec<Value>>, String> {
    let answer = send(client, access, Method::GET, url, None).await?;
    if answer.status() == StatusCode::NOT_FOUND {
        return Ok(None);
    }
    let mut page: Value = check(answer).await?.json().await.map_err(|_| unreadable())?;
    let mut all = Vec::new();
    loop {
        all.extend(page["value"].as_array().ok_or_else(unreadable)?.iter().cloned());
        let Some(next) = page["@odata.nextLink"].as_str().filter(|next| next.starts_with("https://graph.microsoft.com/")) else { break };
        if all.len() >= 20_000 {
            break;
        }
        page = ask(client, access, Method::GET, next, None).await?;
    }
    Ok(Some(all))
}

fn backup(server_id: &str, item: &Value) -> Option<Remote> {
    if !item["file"].is_object() {
        return None;
    }
    let name = item["name"].as_str()?;
    let id = path_of(server_id, name);
    parts(&id)?;
    let created = item["createdDateTime"]
        .as_str()
        .and_then(|time| chrono::DateTime::parse_from_rfc3339(time).ok())
        .map_or(0, |time| time.timestamp_millis().max(0) as u64);
    Some(Remote { id, server_id: server_id.to_string(), file: name.to_string(), size: item["size"].as_u64().unwrap_or(0), created })
}

async fn folder(client: &Client, access: &Access, server_id: &str) -> Result<Vec<Remote>, String> {
    let items = children(client, access, &format!("{}/children", at(&format!("/{server_id}")))).await?.unwrap_or_default();
    Ok(items.iter().filter_map(|item| backup(server_id, item)).collect())
}

pub async fn list(client: &Client, access: &Access) -> Result<Vec<Remote>, String> {
    let top = children(client, access, &format!("{ROOT}/children")).await?.unwrap_or_default();
    let mut all = Vec::new();
    for entry in top.iter().filter(|entry| entry["folder"].is_object()) {
        let Some(server_id) = entry["name"].as_str().filter(|name| paths::valid_id(name)) else { continue };
        all.extend(folder(client, access, server_id).await?);
    }
    all.sort_by_key(|b| std::cmp::Reverse(b.created));
    Ok(all)
}

pub async fn account(client: &Client, access: &Access) -> Result<(Option<String>, Option<String>), String> {
    let found = ask(client, access, Method::GET, ME, None).await?;
    let text = |value: &Value| value.as_str().filter(|text| !text.is_empty()).map(str::to_string);
    Ok((text(&found["mail"]).or_else(|| text(&found["userPrincipalName"])), text(&found["displayName"])))
}

pub async fn exists(client: &Client, access: &Access, server_id: &str, file: &str) -> Result<bool, String> {
    let answer = send(client, access, Method::GET, &at(&path_of(server_id, file)), None).await?;
    Ok(!missing_or_ok(answer).await?)
}

pub async fn open(client: &Client, access: &Access, server_id: &str, file: &str) -> Result<Option<String>, String> {
    if exists(client, access, server_id, file).await? {
        return Ok(None);
    }
    let url = format!("{}/createUploadSession", at(&path_of(server_id, file)));
    let body = json!({ "item": { "@microsoft.graph.conflictBehavior": "fail" } });
    let opened = ask(client, access, Method::POST, &url, Some(body)).await?;
    let link = opened["uploadUrl"].as_str().filter(|link| link.starts_with("https://")).ok_or_else(unreadable)?;
    Ok(Some(link.to_string()))
}

async fn remove(client: &Client, access: &Access, path: &str) -> Result<(), String> {
    let answer = send(client, access, Method::DELETE, &at(path), None).await?;
    missing_or_ok(answer).await.map(|_| ())
}

async fn drop_empty_folder(client: &Client, access: &Access, server_id: &str) -> Result<(), String> {
    let folder = format!("/{server_id}");
    let Some(left) = children(client, access, &format!("{}/children", at(&folder))).await? else { return Ok(()) };
    if !left.is_empty() || sending(server_id) {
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
    parts(path).ok_or("That backup doesn’t exist.")?;
    let body = json!({ "name": name, "@microsoft.graph.conflictBehavior": "fail" });
    ask(client, access, Method::PATCH, &at(path), Some(body)).await.map(|_| ())
}

pub async fn download(client: &Client, token: &str, path: &str) -> Result<Response, String> {
    parts(path).ok_or("That backup doesn’t exist.")?;
    let answer = client.get(format!("{}/content", at(path))).bearer_auth(token).send().await.map_err(network)?;
    check(answer).await
}

pub async fn prune(client: &Client, access: &Access, server_id: &str, keep: u32, protect: Option<&str>) -> Result<(), String> {
    if keep < 1 {
        return Ok(());
    }
    let mut all = folder(client, access, server_id).await?;
    all.sort_by_key(|b| std::cmp::Reverse(b.created));
    for old in beyond(&all, server_id, keep, protect) {
        remove(client, access, &old.id).await?;
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_written_safely_into_the_address() {
        assert_eq!(at("/survival-ab12/1700.zip"), format!("{ROOT}:/survival-ab12/1700.zip:"));
        assert_eq!(at("/survival-ab12/my #1?.zip"), format!("{ROOT}:/survival-ab12/my%20%231%3F.zip:"));
        assert_eq!(at("/a-1/çay.zip"), format!("{ROOT}:/a-1/%C3%A7ay.zip:"));
    }

    #[test]
    fn a_onedrive_file_becomes_a_backup() {
        let item = json!({ "name": "1700.zip", "size": 10, "file": {}, "createdDateTime": "2026-10-11T12:00:00Z" });
        let found = backup("survival-ab12", &item).unwrap();
        assert_eq!(found.id, "/survival-ab12/1700.zip");
        assert_eq!(found.created, 1_791_720_000_000);
        assert!(backup("survival-ab12", &json!({ "name": "inner", "folder": {} })).is_none());
        assert!(backup("survival-ab12", &json!({ "name": "notes.txt", "file": {} })).is_none());
    }
}
