use reqwest::header::CONTENT_RANGE;
use reqwest::{Client, Response, StatusCode};
use serde_json::Value;

use super::source::Pieces;
use super::upload::{fill, pause, Sent, TRIES};

const CHUNK: usize = 32 * 320 * 1024;

enum Answer {
    Done(u64),
    Have(u64),
    Again(String),
    No(String),
}

fn next_of(body: &Value) -> Option<u64> {
    body["nextExpectedRanges"].as_array()?.first()?.as_str()?.split('-').next()?.parse().ok()
}

async fn read(answer: Response, end: u64) -> Answer {
    let status = answer.status();
    let body: Value = serde_json::from_str(&answer.text().await.unwrap_or_default()).unwrap_or(Value::Null);
    if status == StatusCode::OK || status == StatusCode::CREATED {
        if let Some(next) = next_of(&body) {
            return Answer::Have(next);
        }
        return Answer::Done(body["size"].as_u64().unwrap_or(end));
    }
    if status == StatusCode::ACCEPTED {
        return next_of(&body).map_or_else(|| Answer::No("OneDrive answered in a way Mineshire can’t read.".into()), Answer::Have);
    }
    let code = body["error"]["code"].as_str().unwrap_or_default();
    if status == StatusCode::INSUFFICIENT_STORAGE || code == "quotaLimitReached" {
        return Answer::No("Your OneDrive is full. Free some space there and try again.".into());
    }
    if status == StatusCode::CONFLICT || code == "nameAlreadyExists" {
        return Answer::No("A backup with that name is already in OneDrive.".into());
    }
    if status == StatusCode::NOT_FOUND {
        return Answer::No("OneDrive closed the upload before it finished. Try again.".into());
    }
    if status == StatusCode::RANGE_NOT_SATISFIABLE || status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS {
        return Answer::Again(format!("OneDrive answered with an error ({}).", status.as_u16()));
    }
    Answer::No(format!("OneDrive didn’t take the file ({}).", status.as_u16()))
}

fn unreachable() -> Answer {
    Answer::Again("Couldn’t reach OneDrive. Check the internet connection and try again.".into())
}

async fn put(client: &Client, url: &str, range: String, body: Vec<u8>, end: u64) -> Answer {
    match client.put(url).header(CONTENT_RANGE, range).header("Content-Length", body.len()).body(body).send().await {
        Ok(answer) => read(answer, end).await,
        Err(_) => unreachable(),
    }
}

async fn status(client: &Client, url: &str, end: u64) -> Answer {
    match client.get(url).send().await {
        Ok(answer) => read(answer, end).await,
        Err(_) => unreachable(),
    }
}

pub async fn send(client: &Client, url: &str, path: &str, total: u64, mut pieces: Pieces, told: impl Fn(u64)) -> Result<Sent, String> {
    if total == 0 {
        return Err("That backup is empty, so it wasn’t sent.".into());
    }
    let mut held: Vec<u8> = Vec::with_capacity(CHUNK + CHUNK / 8);
    let (mut offset, mut failures, mut ended) = (0u64, 0u32, false);
    loop {
        fill(&mut pieces, &mut held, &mut ended, CHUNK).await?;
        let length = held.len().min(CHUNK);
        let end = offset + length as u64;
        if length == 0 || end > total || (ended && held.len() <= CHUNK && end != total) {
            return Err("The backup changed while it was being sent. Try again.".into());
        }
        let range = format!("bytes {offset}-{}/{total}", end - 1);
        let mut answer = put(client, url, range, held[..length].to_vec(), total).await;
        let next = loop {
            match answer {
                Answer::Done(size) => return Ok(Sent { id: path.to_string(), size }),
                Answer::Have(next) => break next,
                Answer::Again(reason) => {
                    failures += 1;
                    if failures >= TRIES {
                        return Err(reason);
                    }
                    pause(failures).await;
                    answer = status(client, url, total).await;
                }
                Answer::No(reason) => return Err(reason),
            }
        };
        let moved = next.checked_sub(offset).filter(|moved| *moved <= length as u64).ok_or("OneDrive lost part of the file. Try again.")?;
        if moved == 0 {
            failures += 1;
            if failures >= TRIES {
                return Err("OneDrive stopped taking the file. Try again in a while.".into());
            }
            pause(failures).await;
        } else {
            failures = 0;
            held.drain(..moved as usize);
            offset = next;
            told(offset);
        }
    }
}

#[cfg(test)]
#[path = "onedrive_tests.rs"]
mod tests;
