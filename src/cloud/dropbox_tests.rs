use super::*;
use crate::cloud::source::Piece;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

#[derive(Clone, Copy)]
enum Trouble {
    None,
    Busy(usize),
    LostReply(usize),
}

async fn request(socket: &mut tokio::net::TcpStream) -> (String, Vec<u8>) {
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
    (head, raw)
}

async fn reply(socket: &mut tokio::net::TcpStream, status: &str, body: &str) {
    let text = format!("HTTP/1.1 {status}\r\nconnection: close\r\ncontent-type: application/json\r\ncontent-length: {}\r\n\r\n{body}", body.len());
    socket.write_all(text.as_bytes()).await.unwrap();
}

async fn dropbox(listener: TcpListener, trouble: Trouble) -> Vec<u8> {
    let mut kept: Vec<u8> = Vec::new();
    let mut requests = 0;
    loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (head, body) = request(&mut socket).await;
        requests += 1;
        if matches!(trouble, Trouble::Busy(at) if at == requests) {
            reply(&mut socket, "503 Busy", "").await;
            continue;
        }
        if head.starts_with("post /upload_session/start") {
            reply(&mut socket, "200 OK", r#"{"session_id":"abc"}"#).await;
            continue;
        }
        let argument: Value = head.lines().find_map(|l| l.strip_prefix("dropbox-api-arg: ")).map(|a| serde_json::from_str(a).unwrap()).unwrap();
        let offset = argument["cursor"]["offset"].as_u64().unwrap() as usize;
        let finishing = head.starts_with("post /upload_session/finish");
        if offset != kept.len() {
            let wrong = json!({ ".tag": "incorrect_offset", "correct_offset": kept.len() });
            let error = if finishing { json!({ ".tag": "lookup_failed", "lookup_failed": wrong }) } else { wrong };
            reply(&mut socket, "409 Conflict", &json!({ "error": error }).to_string()).await;
            continue;
        }
        if !finishing {
            assert_eq!(body.len() % (4 * 1024 * 1024), 0);
        }
        kept.extend_from_slice(&body);
        if matches!(trouble, Trouble::LostReply(at) if at == requests) {
            reply(&mut socket, "503 Busy", "").await;
            continue;
        }
        if finishing {
            let made = json!({ "path_lower": argument["commit"]["path"], "size": kept.len() });
            reply(&mut socket, "200 OK", &made.to_string()).await;
            return kept;
        }
        reply(&mut socket, "200 OK", "{}").await;
    }
}

fn access() -> Access {
    Box::new(|| Box::pin(async { Ok("token".to_string()) }))
}

async fn round(size: usize, trouble: Trouble) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let base = format!("http://{}", listener.local_addr().unwrap());
    let server = tokio::spawn(dropbox(listener, trouble));
    let (out, pieces) = tokio::sync::mpsc::channel(4);
    let data: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    let feed = data.clone();
    tokio::spawn(async move {
        for part in feed.chunks(300_000) {
            out.send(Ok(Piece::Data(part.to_vec()))).await.unwrap();
        }
        out.send(Ok(Piece::End)).await.unwrap();
    });
    let client = Client::new();
    let sent = send(&client, &base, &access(), "/server-ab12/1.zip", pieces, |_| {}).await.unwrap();
    assert_eq!(sent.size, size as u64);
    assert_eq!(sent.id, "/server-ab12/1.zip");
    assert_eq!(server.await.unwrap(), data);
}

#[tokio::test]
async fn a_file_of_unknown_length_arrives_whole() {
    round(100, Trouble::None).await;
    round(CHUNK, Trouble::None).await;
    round(CHUNK * 2 + 12_345, Trouble::None).await;
}

#[tokio::test]
async fn a_busy_answer_is_tried_again() {
    round(CHUNK + 5, Trouble::Busy(1)).await;
    round(CHUNK + 5, Trouble::Busy(2)).await;
    round(CHUNK + 5, Trouble::Busy(3)).await;
}

#[tokio::test]
async fn a_piece_whose_answer_was_lost_is_not_sent_twice() {
    round(CHUNK * 2 + 5, Trouble::LostReply(2)).await;
}

#[test]
fn names_outside_ascii_are_escaped_for_the_header() {
    assert_eq!(header_json(&json!({ "path": "/a/ğ.zip" })), r#"{"path":"/a/\u011f.zip"}"#);
    assert_eq!(header_json(&json!("\u{1f600}")), r#""\ud83d\ude00""#);
}
