use reqwest::header::{CONTENT_RANGE, RANGE};
use reqwest::{Client, Response, StatusCode};
use std::time::Duration;

use super::source::{Piece, Pieces};

const CHUNK: usize = 8 * 1024 * 1024;
pub(super) const TRIES: u32 = 7;
const LONGEST_WAIT: u64 = 60;

#[derive(Debug)]
pub struct Sent {
    pub id: String,
    pub size: u64,
}

enum Answer {
    Done(Sent),
    Have(u64),
    Again(String),
}

async fn read(answer: Response, size: u64) -> Result<Answer, String> {
    let status = answer.status();
    if status.is_success() {
        let body: serde_json::Value = answer.json().await.map_err(|_| "Google Drive answered in a way Mineshire can’t read.".to_string())?;
        let id = body["id"].as_str().unwrap_or_default().to_string();
        let size = body["size"].as_str().and_then(|s| s.parse().ok()).unwrap_or(size);
        return Ok(Answer::Done(Sent { id, size }));
    }
    if status.as_u16() == 308 {
        let next = answer
            .headers()
            .get(RANGE)
            .and_then(|v| v.to_str().ok())
            .and_then(|v| v.rsplit('-').next())
            .and_then(|v| v.parse::<u64>().ok())
            .map_or(0, |last| last + 1);
        return Ok(Answer::Have(next));
    }
    let body = answer.text().await.unwrap_or_default();
    if body.contains("storageQuotaExceeded") {
        return Err("Your Google Drive is full. Free some space there and try again.".into());
    }
    if status.is_server_error() || status == StatusCode::TOO_MANY_REQUESTS || body.contains("ateLimitExceeded") {
        return Ok(Answer::Again(format!("Google Drive answered with an error ({}).", status.as_u16())));
    }
    Err(format!("Google Drive didn’t take the file ({}).", status.as_u16()))
}

async fn put(client: &Client, url: &str, range: String, body: Vec<u8>, size: u64) -> Result<Answer, String> {
    match client.put(url).header(CONTENT_RANGE, range).header("Content-Length", body.len()).body(body).send().await {
        Ok(answer) => read(answer, size).await,
        Err(_) => Ok(Answer::Again("Couldn’t reach Google Drive. Check the internet connection and try again.".to_string())),
    }
}

pub(super) async fn pause(failures: u32) {
    let wait = if cfg!(test) { 0 } else { (1u64 << failures.min(6)).min(LONGEST_WAIT) };
    tokio::time::sleep(Duration::from_secs(wait)).await;
}

pub(super) async fn fill(pieces: &mut Pieces, held: &mut Vec<u8>, ended: &mut bool, limit: usize) -> Result<(), String> {
    while !*ended && held.len() <= limit {
        match pieces.recv().await {
            Some(Ok(Piece::Data(data))) => held.extend_from_slice(&data),
            Some(Ok(Piece::End)) => *ended = true,
            Some(Err(error)) => return Err(error),
            None => return Err("The backup stopped before it was whole.".into()),
        }
    }
    Ok(())
}

pub async fn send(client: &Client, url: &str, mut pieces: Pieces, told: impl Fn(u64)) -> Result<Sent, String> {
    let mut held: Vec<u8> = Vec::with_capacity(CHUNK + CHUNK / 8);
    let (mut offset, mut failures, mut ended) = (0u64, 0u32, false);
    loop {
        fill(&mut pieces, &mut held, &mut ended, CHUNK).await?;
        let last = ended && held.len() <= CHUNK;
        let length = if last { held.len() } else { CHUNK };
        if length == 0 {
            return Err("Google Drive didn’t confirm the file. Try again.".into());
        }
        let end = offset + length as u64;
        let total = if last { end.to_string() } else { "*".to_string() };
        let range = format!("bytes {offset}-{}/{total}", end - 1);
        let mut answer = put(client, url, range, held[..length].to_vec(), end).await?;
        let next = loop {
            match answer {
                Answer::Done(sent) => return Ok(sent),
                Answer::Have(next) => break next,
                Answer::Again(reason) => {
                    failures += 1;
                    if failures >= TRIES {
                        return Err(reason);
                    }
                    pause(failures).await;
                    answer = put(client, url, format!("bytes */{total}"), Vec::new(), end).await?;
                }
            }
        };
        let moved = next.checked_sub(offset).filter(|moved| *moved <= length as u64).ok_or("Google Drive lost part of the file. Try again.")?;
        if moved == 0 {
            failures += 1;
            if failures >= TRIES {
                return Err("Google Drive stopped taking the file. Try again in a while.".into());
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
mod tests {
    use super::*;
    use tokio::io::{AsyncReadExt, AsyncWriteExt};
    use tokio::net::TcpListener;

    async fn drive(listener: TcpListener, hiccup: usize) -> Vec<u8> {
        let mut kept: Vec<u8> = Vec::new();
        let mut requests = 0;
        loop {
            let (mut socket, _) = listener.accept().await.unwrap();
            let mut raw = Vec::new();
            let mut buffer = vec![0u8; 64 * 1024];
            let (head, length) = loop {
                let read = socket.read(&mut buffer).await.unwrap();
                raw.extend_from_slice(&buffer[..read]);
                if let Some(at) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let head = String::from_utf8_lossy(&raw[..at]).to_lowercase();
                    let length: usize = head.lines().find_map(|l| l.strip_prefix("content-length: ")).map_or(0, |v| v.trim().parse().unwrap());
                    raw.drain(..at + 4);
                    break (head, length);
                }
            };
            while raw.len() < length {
                let read = socket.read(&mut buffer).await.unwrap();
                raw.extend_from_slice(&buffer[..read]);
            }
            requests += 1;
            let range = head.lines().find_map(|l| l.strip_prefix("content-range: bytes ")).unwrap().to_string();
            let (span, total) = range.split_once('/').unwrap();
            if requests == hiccup {
                socket.write_all(b"HTTP/1.1 503 Busy\r\nconnection: close\r\ncontent-length: 0\r\n\r\n").await.unwrap();
                continue;
            }
            if span != "*" {
                let start: usize = span.split_once('-').unwrap().0.parse().unwrap();
                assert_eq!(start, kept.len());
                if total.trim() == "*" {
                    assert_eq!(length % (256 * 1024), 0);
                }
                kept.extend_from_slice(&raw[..length]);
            }
            if total.trim().parse::<usize>().is_ok_and(|total| total == kept.len()) {
                let body = format!("{{\"id\":\"made\",\"size\":\"{}\"}}", kept.len());
                let reply = format!("HTTP/1.1 200 OK\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len());
                socket.write_all(reply.as_bytes()).await.unwrap();
                return kept;
            }
            let have = if kept.is_empty() { String::new() } else { format!("range: bytes=0-{}\r\n", kept.len() - 1) };
            let reply = format!("HTTP/1.1 308 Resume Incomplete\r\nconnection: close\r\n{have}content-length: 0\r\n\r\n");
            socket.write_all(reply.as_bytes()).await.unwrap();
        }
    }

    async fn round(size: usize, hiccup: usize) {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let url = format!("http://{}/up", listener.local_addr().unwrap());
        let server = tokio::spawn(drive(listener, hiccup));
        let (out, pieces) = tokio::sync::mpsc::channel(4);
        let data: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
        let feed = data.clone();
        tokio::spawn(async move {
            for part in feed.chunks(300_000) {
                out.send(Ok(Piece::Data(part.to_vec()))).await.unwrap();
            }
            out.send(Ok(Piece::End)).await.unwrap();
        });
        let client = Client::builder().redirect(reqwest::redirect::Policy::none()).build().unwrap();
        let sent = send(&client, &url, pieces, |_| {}).await.unwrap();
        assert_eq!(sent.size, size as u64);
        assert_eq!(server.await.unwrap(), data);
    }

    #[tokio::test]
    async fn a_file_of_unknown_length_arrives_whole() {
        round(100, 0).await;
        round(CHUNK, 0).await;
        round(CHUNK * 2 + 12_345, 0).await;
    }

    #[tokio::test]
    async fn a_hiccup_in_the_middle_is_resumed() {
        round(CHUNK * 2 + 5, 2).await;
        round(CHUNK + 5, 1).await;
    }

    #[tokio::test]
    async fn a_source_that_dies_is_not_finished() {
        let (out, pieces) = tokio::sync::mpsc::channel(4);
        out.send(Ok(Piece::Data(vec![1, 2, 3]))).await.unwrap();
        drop(out);
        let client = Client::new();
        assert!(send(&client, "http://127.0.0.1:9/up", pieces, |_| {}).await.is_err());
    }
}
