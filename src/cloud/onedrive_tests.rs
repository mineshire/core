use super::*;
use crate::cloud::source::Piece;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::TcpListener;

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

async fn onedrive(listener: TcpListener, hiccup: usize) -> Vec<u8> {
    let mut kept: Vec<u8> = Vec::new();
    let mut requests = 0;
    loop {
        let (mut socket, _) = listener.accept().await.unwrap();
        let (head, body) = request(&mut socket).await;
        requests += 1;
        assert!(!head.contains("authorization:"));
        if head.starts_with("get ") {
            reply(&mut socket, "200 OK", &format!(r#"{{"nextExpectedRanges":["{}-"]}}"#, kept.len())).await;
            continue;
        }
        if requests == hiccup {
            reply(&mut socket, "503 Busy", "").await;
            continue;
        }
        let range = head.lines().find_map(|l| l.strip_prefix("content-range: bytes ")).unwrap().to_string();
        let (span, total) = range.split_once('/').unwrap();
        let total: usize = total.trim().parse().unwrap();
        let start: usize = span.split_once('-').unwrap().0.parse().unwrap();
        assert_eq!(start, kept.len());
        kept.extend_from_slice(&body);
        if kept.len() == total {
            reply(&mut socket, "201 Created", &format!(r#"{{"id":"ABC!1","size":{total}}}"#)).await;
            return kept;
        }
        assert_eq!(body.len() % (320 * 1024), 0);
        reply(&mut socket, "202 Accepted", &format!(r#"{{"nextExpectedRanges":["{}-"]}}"#, kept.len())).await;
    }
}

fn feed(data: Vec<u8>) -> Pieces {
    let (out, pieces) = tokio::sync::mpsc::channel(4);
    tokio::spawn(async move {
        for part in data.chunks(300_000) {
            out.send(Ok(Piece::Data(part.to_vec()))).await.unwrap();
        }
        out.send(Ok(Piece::End)).await.unwrap();
    });
    pieces
}

async fn round(size: usize, hiccup: usize) {
    let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
    let url = format!("http://{}/up", listener.local_addr().unwrap());
    let server = tokio::spawn(onedrive(listener, hiccup));
    let data: Vec<u8> = (0..size).map(|n| (n % 251) as u8).collect();
    let sent = send(&Client::new(), &url, "/survival-ab12/1700.zip", size as u64, feed(data.clone()), |_| {}).await.unwrap();
    assert_eq!(sent.size, size as u64);
    assert_eq!(sent.id, "/survival-ab12/1700.zip");
    assert_eq!(server.await.unwrap(), data);
}

#[tokio::test]
async fn a_file_arrives_whole_in_pieces_onedrive_accepts() {
    round(100, 0).await;
    round(CHUNK, 0).await;
    round(CHUNK * 2 + 12_345, 0).await;
}

#[tokio::test]
async fn a_hiccup_is_resumed_from_where_onedrive_stands() {
    round(CHUNK * 2 + 5, 2).await;
    round(CHUNK + 5, 1).await;
}

#[tokio::test]
async fn a_file_that_does_not_match_its_size_is_not_finished() {
    let error = send(&Client::new(), "http://127.0.0.1:9/up", "/a-1/b.zip", 50, feed(vec![1; 10]), |_| {}).await.unwrap_err();
    assert!(error.contains("changed"), "{error}");
    let error = send(&Client::new(), "http://127.0.0.1:9/up", "/a-1/b.zip", 0, feed(Vec::new()), |_| {}).await.unwrap_err();
    assert!(error.contains("empty"), "{error}");
}

const _: () = assert!(CHUNK % (320 * 1024) == 0 && CHUNK < 60 * 1024 * 1024);
