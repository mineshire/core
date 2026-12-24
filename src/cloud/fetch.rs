use futures_util::StreamExt;
use serde_json::json;
use std::time::Duration;
use tokio::io::AsyncWriteExt;

use super::super::{backups, events};
use super::{dropbox_files, onedrive_files, Cloud};

pub async fn fetch(cloud: Cloud, server_id: &str, id: &str, file: &str, token: &str) -> Result<(), String> {
    let known = match cloud {
        Cloud::Drive => !id.is_empty() && id.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_'),
        Cloud::Dropbox | Cloud::OneDrive => dropbox_files::valid_path(id),
    };
    if !known {
        return Err("That backup doesn’t exist.".into());
    }
    let destination = backups::resolve(server_id, file)?;
    if destination.exists() {
        return Err("A backup with that name is already there.".into());
    }
    let client = reqwest::Client::builder()
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(60))
        .build()
        .map_err(|e| e.to_string())?;
    let from = cloud.name();
    let answer = match cloud {
        Cloud::Drive => {
            let answer = client
                .get(format!("https://www.googleapis.com/drive/v3/files/{id}"))
                .bearer_auth(token)
                .query(&[("alt", "media")])
                .send()
                .await
                .map_err(|_| "Couldn’t reach Google Drive. Check the internet connection and try again.".to_string())?;
            if !answer.status().is_success() {
                return Err(format!("Google Drive didn’t hand over the backup ({}).", answer.status().as_u16()));
            }
            answer
        }
        Cloud::Dropbox => dropbox_files::download(&client, token, id).await?,
        Cloud::OneDrive => onedrive_files::download(&client, token, id).await?,
    };
    let total = answer.content_length();
    let fail = |e: std::io::Error| format!("The backup couldn’t be saved: {e}");
    if let Some(parent) = destination.parent() {
        tokio::fs::create_dir_all(parent).await.map_err(fail)?;
    }
    let partial = destination.with_extension("zip.part");
    let result: Result<(), String> = async {
        let mut out = tokio::fs::File::create(&partial).await.map_err(fail)?;
        let mut stream = answer.bytes_stream();
        let (mut done, mut told) = (0u64, 0.0);
        while let Some(chunk) = stream.next().await {
            let chunk = chunk.map_err(|_| format!("The download from {from} was interrupted."))?;
            out.write_all(&chunk).await.map_err(fail)?;
            done += chunk.len() as u64;
            let fraction = total.filter(|t| *t > 0).map_or(0.0, |t| done as f64 / t as f64);
            if fraction - told >= 0.01 {
                told = fraction;
                events::emit("drive://progress", &json!({ "serverId": server_id, "file": file, "kind": "download", "fraction": fraction, "cloud": cloud }));
            }
        }
        out.flush().await.map_err(fail)?;
        if total.is_some_and(|total| total != done) {
            return Err(format!("The download from {from} stopped early."));
        }
        tokio::fs::rename(&partial, &destination).await.map_err(fail)
    }
    .await;
    if result.is_err() {
        let _ = tokio::fs::remove_file(&partial).await;
    }
    result
}
