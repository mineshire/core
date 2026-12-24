use futures_util::stream::try_unfold;
use reqwest::header::CONTENT_LENGTH;
use reqwest::{Body, Client, Url};
use serde::Serialize;
use sha2::{Digest, Sha256};
use std::path::Path;
use std::time::Duration;
use crate::host::Host;
use tokio::io::AsyncReadExt;

use crate::net::ipv4_only;

pub const MAX: u64 = 100 * 1024 * 1024;

#[derive(Serialize)]
pub struct PackFile {
    pub name: String,
    pub size: u64,
    pub sha256: String,
}

async fn check(path: &Path) -> Result<(String, u64), String> {
    let meta = tokio::fs::metadata(path).await.map_err(|e| format!("That file couldn’t be read: {e}"))?;
    if !meta.is_file() {
        return Err("Choose the pack’s .zip file.".into());
    }
    if meta.len() == 0 {
        return Err("That file is empty.".into());
    }
    if meta.len() > MAX {
        return Err("A pack can be 100 MB at most.".into());
    }
    let mut head = [0u8; 4];
    let mut file = tokio::fs::File::open(path).await.map_err(|e| format!("That file couldn’t be read: {e}"))?;
    file.read_exact(&mut head).await.map_err(|_| "That is not a zip file.".to_string())?;
    if &head != b"PK\x03\x04" {
        return Err("That is not a zip file. Zip the contents of the pack folder and choose that .zip.".into());
    }
    let name = path.file_stem().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Pack".into());
    Ok((name, meta.len()))
}

pub async fn inspect(path: &Path) -> Result<PackFile, String> {
    let (name, size) = check(path).await?;
    let mut file = tokio::fs::File::open(path).await.map_err(|e| format!("That file couldn’t be read: {e}"))?;
    let mut hasher = Sha256::new();
    let mut buffer = vec![0u8; 1024 * 1024];
    loop {
        let n = file.read(&mut buffer).await.map_err(|e| format!("That file couldn’t be read: {e}"))?;
        if n == 0 {
            break;
        }
        hasher.update(&buffer[..n]);
    }
    let sha256 = hasher.finalize().iter().map(|b| format!("{b:02x}")).collect();
    Ok(PackFile { name, size, sha256 })
}

fn storage_address(url: &str) -> Result<Url, String> {
    let url = Url::parse(url).map_err(|_| "The upload address is not valid.".to_string())?;
    let host = url.host_str().unwrap_or("");
    if url.scheme() != "https" || !host.ends_with(".r2.cloudflarestorage.com") {
        return Err("The upload address is not valid.".into());
    }
    Ok(url)
}

fn progress(app: &Host, id: &str, fraction: f64) {
    let _ = app.emit("packs://progress", serde_json::json!({ "id": id, "fraction": fraction }));
}

pub async fn upload(app: &Host, id: &str, path: &Path, url: &str) -> Result<(), String> {
    let url = storage_address(url)?;
    let (_, size) = check(path).await?;
    let file = tokio::fs::File::open(path).await.map_err(|e| format!("That file couldn’t be read: {e}"))?;

    let stream = {
        let (app, id) = (*app, id.to_string());
        try_unfold((file, 0u64, 0u64), move |(mut file, sent, shown)| {
            let (app, id) = (app, id.clone());
            async move {
                let mut buffer = vec![0u8; 256 * 1024];
                let n = file.read(&mut buffer).await?;
                if n == 0 {
                    return Ok::<_, std::io::Error>(None);
                }
                buffer.truncate(n);
                let sent = sent + n as u64;
                let percent = sent * 100 / size;
                if percent > shown {
                    progress(&app, &id, sent as f64 / size as f64);
                }
                Ok(Some((buffer, (file, sent, percent.max(shown)))))
            }
        })
    };

    let client = Client::builder()
        .local_address(ipv4_only())
        .connect_timeout(Duration::from_secs(15))
        .read_timeout(Duration::from_secs(120))
        .build()
        .map_err(|e| e.to_string())?;
    progress(app, id, 0.0);
    let answer = client
        .put(url)
        .header(CONTENT_LENGTH, size)
        .body(Body::wrap_stream(stream))
        .send()
        .await
        .map_err(|_| "The pack couldn’t be sent. Check your internet connection and try again.".to_string())?;
    let status = answer.status();
    if status.is_success() {
        progress(app, id, 1.0);
        return Ok(());
    }
    Err(match status.as_u16() {
        403 => "The upload link has run out. Try again.".to_string(),
        code => format!("The file storage didn’t take the pack (it answered {code}). Try again in a moment."),
    })
}

fn folder_zip() -> std::path::PathBuf {
    crate::paths::cache_dir().join("pack-upload.zip")
}

pub async fn zip_folder(dir: &Path) -> Result<(String, std::path::PathBuf), String> {
    if !dir.is_dir() {
        return Err("Choose the pack’s folder.".into());
    }
    if !dir.join("pack.mcmeta").is_file() {
        return Err("That folder has no pack.mcmeta at the top. Choose the folder that holds it.".into());
    }
    let name = dir.file_name().map(|n| n.to_string_lossy().to_string()).unwrap_or_else(|| "Pack".into());
    let (source, dest) = (dir.to_path_buf(), folder_zip());
    crate::rt::spawn_blocking(move || -> Result<(), String> {
        if let Some(parent) = dest.parent() {
            std::fs::create_dir_all(parent).map_err(|e| format!("The zip couldn’t be written: {e}"))?;
        }
        let out = std::fs::File::create(&dest).map_err(|e| format!("The zip couldn’t be written: {e}"))?;
        let mut zip = zip::ZipWriter::new(out);
        let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
        for entry in std::fs::read_dir(&source).map_err(|e| format!("That folder couldn’t be read: {e}"))?.flatten() {
            crate::zipfiles::add(&mut zip, &entry.path(), &entry.file_name().to_string_lossy(), options)?;
        }
        zip.finish().map_err(|e| format!("The zip couldn’t be finished: {e}"))?;
        Ok(())
    })
    .await
    .map_err(|e| e.to_string())?
    .inspect_err(|_| {
        let _ = std::fs::remove_file(folder_zip());
    })?;
    Ok((name, folder_zip()))
}

pub fn clear_folder_zip() {
    let _ = std::fs::remove_file(folder_zip());
}
