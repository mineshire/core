use reqwest::{Client, StatusCode};
use serde_json::{json, Value};

use super::source::Pieces;
use super::upload::{fill, pause, Sent, TRIES};
use super::Pending;

pub const CONTENT: &str = "https://content.dropboxapi.com/2/files";
const CHUNK: usize = 8 * 1024 * 1024;

pub type Access = Box<dyn Fn() -> Pending<'static, String> + Send + Sync>;

pub fn path_of(server_id: &str, file: &str) -> String {
    format!("/{server_id}/{file}")
}

pub fn header_json(value: &Value) -> String {
    let mut out = String::new();
    for letter in value.to_string().chars() {
        if letter.is_ascii() && letter != '\u{7f}' {
            out.push(letter);
        } else {
            for unit in letter.encode_utf16(&mut [0u16; 2]) {
                out.push_str(&format!("\\u{unit:04x}"));
            }
        }
    }
    out
}

enum Answer {
    Done(Value),
    Have(u64),
    Again(String),
    No(String),
}

fn read(status: StatusCode, body: &str) -> Answer {
    if status.is_success() {
        return Answer::Done(serde_json::from_str(body).unwrap_or(Value::Null));
    }
    if body.contains("insufficient_space") {
        return Answer::No("Your Dropbox is full. Free some space there and try again.".into());
    }
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS || body.contains("too_many_write_operations") {
        return Answer::Again(format!("Dropbox answered with an error ({}).", status.as_u16()));
    }
    if status == StatusCode::UNAUTHORIZED {
        return Answer::No("Dropbox didn’t accept the saved sign-in. Connect Dropbox again.".into());
    }
    let error = serde_json::from_str::<Value>(body).map(|body| body["error"].clone()).unwrap_or(Value::Null);
    match error["correct_offset"].as_u64().or_else(|| error["lookup_failed"]["correct_offset"].as_u64()) {
        Some(offset) => Answer::Have(offset),
        None => Answer::No(format!("Dropbox didn’t take the file ({}).", status.as_u16())),
    }
}

async fn post(client: &Client, url: &str, access: &Access, argument: &Value, body: Vec<u8>) -> Result<Answer, String> {
    let token = access().await?;
    let request = client
        .post(url)
        .bearer_auth(token)
        .header("Dropbox-API-Arg", header_json(argument))
        .header("Content-Type", "application/octet-stream")
        .header("Content-Length", body.len())
        .body(body);
    Ok(match request.send().await {
        Ok(answer) => {
            let status = answer.status();
            read(status, &answer.text().await.unwrap_or_default())
        }
        Err(_) => Answer::Again("Couldn’t reach Dropbox. Check the internet connection and try again.".into()),
    })
}

async fn open(client: &Client, base: &str, access: &Access) -> Result<String, String> {
    let url = format!("{base}/upload_session/start");
    let mut failures = 0;
    loop {
        match post(client, &url, access, &json!({ "close": false }), Vec::new()).await? {
            Answer::Done(body) => {
                return body["session_id"].as_str().map(str::to_string).ok_or_else(|| "Dropbox answered in a way Mineshire can’t read.".to_string())
            }
            Answer::Again(reason) => {
                failures += 1;
                if failures >= TRIES {
                    return Err(reason);
                }
                pause(failures).await;
            }
            Answer::Have(_) => return Err("Dropbox didn’t start the upload. Try again.".into()),
            Answer::No(reason) => return Err(reason),
        }
    }
}

pub async fn send(client: &Client, base: &str, access: &Access, path: &str, mut pieces: Pieces, told: impl Fn(u64)) -> Result<Sent, String> {
    let session = open(client, base, access).await?;
    let mut held: Vec<u8> = Vec::with_capacity(CHUNK + CHUNK / 8);
    let (mut offset, mut failures, mut ended) = (0u64, 0u32, false);
    loop {
        fill(&mut pieces, &mut held, &mut ended, CHUNK).await?;
        let last = ended && held.len() <= CHUNK;
        let length = if last { held.len() } else { CHUNK };
        let cursor = json!({ "session_id": session, "offset": offset });
        let (url, argument) = if last {
            let commit = json!({ "path": path, "mode": "add", "autorename": false, "mute": true });
            (format!("{base}/upload_session/finish"), json!({ "cursor": cursor, "commit": commit }))
        } else {
            (format!("{base}/upload_session/append_v2"), json!({ "cursor": cursor, "close": false }))
        };
        match post(client, &url, access, &argument, held[..length].to_vec()).await? {
            Answer::Done(body) if last => {
                let id = body["path_lower"].as_str().unwrap_or(path).to_string();
                return Ok(Sent { id, size: body["size"].as_u64().unwrap_or(offset + length as u64) });
            }
            Answer::Done(_) => {
                failures = 0;
                held.drain(..length);
                offset += length as u64;
                told(offset);
            }
            Answer::Have(next) => {
                let moved = next.checked_sub(offset).filter(|moved| *moved <= length as u64).ok_or("Dropbox lost part of the file. Try again.")?;
                if moved == 0 {
                    failures += 1;
                    if failures >= TRIES {
                        return Err("Dropbox stopped taking the file. Try again in a while.".into());
                    }
                    pause(failures).await;
                }
                held.drain(..moved as usize);
                offset = next;
                told(offset);
            }
            Answer::Again(reason) => {
                failures += 1;
                if failures >= TRIES {
                    return Err(reason);
                }
                pause(failures).await;
            }
            Answer::No(reason) => return Err(reason),
        }
    }
}

#[cfg(test)]
#[path = "dropbox_tests.rs"]
mod tests;
