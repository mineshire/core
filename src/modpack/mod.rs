use futures_util::stream::{self, StreamExt};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs;
use std::io::Read;
use std::path::{Path, PathBuf};

use super::{download, paths};

mod formats;
mod sides;

pub use sides::drop_client_only;

use formats::{curseforge, modrinth};

const PARALLEL: usize = 6;

const MAX_MANIFEST: u64 = 16 * 1024 * 1024;
const MAX_OVERRIDES: u64 = 4 * 1024 * 1024 * 1024;

const HOSTS: [&str; 8] = [
    "cdn.modrinth.com",
    "github.com",
    "raw.githubusercontent.com",
    "gitlab.com",
    "edge.forgecdn.net",
    "mediafilez.forgecdn.net",
    "media.forgecdn.net",
    "hangarcdn.papermc.io",
];

pub fn allowed_host(url: &str) -> bool {
    let Some(rest) = url.strip_prefix("https://") else { return false };
    let host = rest.split(['/', '?', '#']).next().unwrap_or("");
    HOSTS.contains(&host)
}

#[derive(Serialize, Deserialize, Debug, Clone)]
#[serde(rename_all = "camelCase")]
pub struct FetchFile {
    pub url: String,
    pub path: String,
    #[serde(default)]
    pub sha1: Option<String>,
    #[serde(default)]
    pub sha256: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct CurseRef {
    pub project_id: u64,
    pub file_id: u64,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct PackInfo {
    pub name: String,
    pub mc_version: String,
    pub loader: String,
    pub loader_version: Option<String>,
    pub files: Vec<FetchFile>,
    pub curse_files: Vec<CurseRef>,
    pub overrides: Vec<String>,
    pub client_only: u32,
    pub client_files: Vec<FetchFile>,
    pub client_overrides: Vec<String>,
}

fn open(archive: &Path) -> Result<zip::ZipArchive<fs::File>, String> {
    let file = fs::File::open(archive).map_err(|e| e.to_string())?;
    zip::ZipArchive::new(file).map_err(|_| "That isn’t a valid modpack file.".to_string())
}

fn read_entry(zip: &mut zip::ZipArchive<fs::File>, name: &str) -> Result<Option<String>, String> {
    match zip.by_name(name) {
        Ok(mut entry) => {
            let mut text = String::new();
            (&mut entry)
                .take(MAX_MANIFEST + 1)
                .read_to_string(&mut text)
                .map_err(|e| format!("Couldn’t read {name}: {e}"))?;
            if text.len() as u64 > MAX_MANIFEST {
                return Err("This modpack’s file list is far larger than a modpack should be.".into());
            }
            Ok(Some(text))
        }
        Err(zip::result::ZipError::FileNotFound) => Ok(None),
        Err(e) => Err(format!("Couldn’t read the modpack: {e}")),
    }
}

pub fn inspect(archive: &Path) -> Result<PackInfo, String> {
    let mut zip = open(archive)?;
    if let Some(text) = read_entry(&mut zip, "modrinth.index.json")? {
        return modrinth(&text);
    }
    if let Some(text) = read_entry(&mut zip, "manifest.json")? {
        return curseforge(&text);
    }
    Err("This file isn’t a Modrinth or CurseForge modpack.".into())
}

pub fn extract_overrides(archive: &Path, into: &Path, folders: &[String]) -> Result<u32, String> {
    extract_overrides_listed(archive, into, folders).map(|written| written.len() as u32)
}

pub fn extract_overrides_listed(archive: &Path, into: &Path, folders: &[String]) -> Result<Vec<String>, String> {
    let mut zip = open(archive)?;
    let mut written = Vec::new();
    let mut budget = MAX_OVERRIDES;
    for folder in folders {
        let prefix = format!("{}/", folder.trim_matches('/'));
        for i in 0..zip.len() {
            let mut entry = zip.by_index(i).map_err(|e| e.to_string())?;
            let name = entry.name().replace('\\', "/");
            let Some(relative) = name.strip_prefix(&prefix) else { continue };
            if relative.is_empty() || entry.is_dir() {
                continue;
            }
            let dest = paths::inside(into, relative)?;
            paths::stays_inside(into, &dest)?;
            if let Some(parent) = dest.parent() {
                fs::create_dir_all(parent).map_err(|e| e.to_string())?;
            }
            let mut out = fs::File::create(&dest).map_err(|e| format!("Couldn’t write {relative}: {e}"))?;
            let copied = std::io::copy(&mut (&mut entry).take(budget + 1), &mut out)
                .map_err(|e| format!("Couldn’t write {relative}: {e}"))?;
            if copied > budget {
                return Err("This modpack’s own files are far larger than a modpack should be, so Mineshire stopped.".into());
            }
            budget -= copied;
            written.push(relative.to_string());
        }
    }
    Ok(written)
}

fn arrived_whole(path: &Path, want: &download::Checksum) -> Result<bool, String> {
    let mut file = fs::File::open(path).map_err(|e| e.to_string())?;
    let mut hasher = want.hasher();
    let mut buffer = [0u8; 64 * 1024];
    loop {
        match file.read(&mut buffer).map_err(|e| e.to_string())? {
            0 => return Ok(hasher.matches(want)),
            n => hasher.update(&buffer[..n]),
        }
    }
}

async fn fetch_one(dir: PathBuf, file: FetchFile, group: Option<u64>) -> Result<(), String> {
    if !allowed_host(&file.url) {
        return Err(format!("“{}” points at a host Mineshire doesn’t download from.", file.path));
    }
    let dest = paths::inside(&dir, &file.path)?;
    paths::stays_inside(&dir, &dest)?;
    let want = download::Checksum::from_options(file.sha1.as_deref(), file.sha256.as_deref())?;
    let mut last = String::new();
    for _ in 0..2 {
        let fetched = match group {
            Some(group) => download::tracked(&file.path, &file.url, &dest, group).await,
            None => download::quiet(&file.url, &dest).await,
        };
        match fetched {
            Ok(_) => {
                let Some(want) = want.clone() else { return Ok(()) };
                let path = dest.clone();
                if crate::rt::spawn_blocking(move || arrived_whole(&path, &want)).await.map_err(|e| e.to_string())?? {
                    return Ok(());
                }
                let _ = fs::remove_file(&dest);
                last = format!("“{}” arrived damaged (its checksum doesn’t match).", file.path);
            }
            Err(e) if e == download::CANCELLED => return Err(e),
            Err(e) => last = format!("“{}”: {e}", file.path),
        }
    }
    Err(last)
}

pub async fn fetch_all(dir: &Path, files: &[FetchFile], label: Option<&str>, progress: impl Fn(f64)) -> Result<(), String> {
    let batch = label.map(|l| download::Batch::start(l, dir, files.len()));
    let total = files.len().max(1);
    let mut done = 0;
    let group = batch.as_ref().map(|b| b.id());
    let jobs: Vec<_> = files.iter().cloned().map(|f| fetch_one(dir.to_path_buf(), f, group)).collect();
    let mut running = stream::iter(jobs).buffer_unordered(PARALLEL);
    let mut result = Ok(());
    while let Some(next) = running.next().await {
        if let Err(e) = next {
            result = Err(e);
            break;
        }
        done += 1;
        if let Some(b) = &batch {
            b.step(done);
        }
        progress(done as f64 / total as f64);
    }
    if let Some(b) = &batch {
        b.end(&result);
    }
    result
}

#[cfg(test)]
mod tests;
