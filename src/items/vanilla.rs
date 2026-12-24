use serde::Deserialize;
use std::collections::HashMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{LazyLock, Mutex};
use std::time::{Duration, Instant};

use super::packs::Pack;
use crate::addons::http::get;
use crate::download::{self, Checksum};
use crate::paths;

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";
const KEPT: [&str; 4] = ["items/", "models/", "textures/item/", "textures/block/"];
const RETRY_AFTER: Duration = Duration::from_secs(600);

static PREPARING: tokio::sync::Mutex<()> = tokio::sync::Mutex::const_new(());
static FAILED: LazyLock<Mutex<HashMap<String, (Instant, String)>>> = LazyLock::new(Default::default);

#[derive(Deserialize)]
struct Manifest {
    versions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    url: String,
}

#[derive(Deserialize)]
struct Release {
    downloads: Option<Downloads>,
}

#[derive(Deserialize)]
struct Downloads {
    client: Option<Download>,
}

#[derive(Deserialize)]
struct Download {
    url: String,
    sha1: Option<String>,
}

fn folder() -> PathBuf {
    paths::root().join("item-assets")
}

fn safe_version(version: &str) -> bool {
    !version.is_empty() && version.len() <= 64 && version != "." && version != ".." && version.chars().all(|c| c.is_ascii_alphanumeric() || "._-".contains(c))
}

fn ready(version: &str) -> Option<Pack> {
    let game = paths::game_dir().join("versions").join(version).join(format!("{version}.jar"));
    if game.is_file() {
        return Some(Pack::Zip(game));
    }
    let kept = folder().join(format!("{version}.zip"));
    kept.is_file().then_some(Pack::Zip(kept))
}

pub async fn pack(version: &str) -> Result<Pack, String> {
    if !safe_version(version) {
        return Err(format!("“{version}” isn’t a Minecraft version Mineshire can read pictures for."));
    }
    if let Some(found) = ready(version) {
        return Ok(found);
    }
    let _one = PREPARING.lock().await;
    if let Some(found) = ready(version) {
        return Ok(found);
    }
    if let Some((when, why)) = FAILED.lock().unwrap_or_else(|p| p.into_inner()).get(version) {
        if when.elapsed() < RETRY_AFTER {
            return Err(why.clone());
        }
    }
    let result = prepare(version).await;
    if let Err(why) = &result {
        FAILED.lock().unwrap_or_else(|p| p.into_inner()).insert(version.to_string(), (Instant::now(), why.clone()));
    }
    result
}

async fn prepare(version: &str) -> Result<Pack, String> {
    let manifest: Manifest = get(MANIFEST, &[]).await?;
    let entry = manifest.versions.iter().find(|v| v.id == version).ok_or_else(|| format!("Mojang doesn’t list Minecraft {version}."))?;
    let release: Release = get(&entry.url, &[]).await?;
    let client = release.downloads.and_then(|d| d.client).ok_or_else(|| format!("Mojang lists no game file for Minecraft {version}."))?;
    if !client.url.starts_with("https://piston-data.mojang.com/") && !client.url.starts_with("https://launcher.mojang.com/") {
        return Err("Mojang pointed the game file at an address Mineshire doesn’t trust.".into());
    }
    let want = Checksum::from_options(client.sha1.as_deref(), None)?;
    fs::create_dir_all(folder()).map_err(|e| e.to_string())?;
    let jar = folder().join(format!("{version}.jar"));
    let label = format!("Item pictures for Minecraft {version}");
    download::file_checked(&label, &client.url, &jar, want.as_ref(), |_| {}).await?;
    let into = folder().join(format!("{version}.zip"));
    let done = crate::rt::spawn_blocking({
        let (jar, into) = (jar.clone(), into.clone());
        move || extract(&jar, &into)
    })
    .await
    .map_err(|e| e.to_string())
    .and_then(|r| r);
    let _ = fs::remove_file(&jar);
    done.map(|_| Pack::Zip(into))
}

fn wanted(name: &str) -> bool {
    name.strip_prefix("assets/minecraft/").is_some_and(|rest| KEPT.iter().any(|k| rest.starts_with(k))) && (name.ends_with(".json") || name.ends_with(".png"))
}

pub(super) fn extract(jar: &Path, into: &Path) -> Result<(), String> {
    let fail = |e: String| format!("The game file for item pictures couldn’t be unpacked. ({e})");
    let mut zip = zip::ZipArchive::new(fs::File::open(jar).map_err(|e| fail(e.to_string()))?).map_err(|e| fail(e.to_string()))?;
    download::vet_zip(&mut zip)?;
    let part = into.with_extension("part");
    let mut out = zip::ZipWriter::new(fs::File::create(&part).map_err(|e| fail(e.to_string()))?);
    let options = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated);
    for i in 0..zip.len() {
        let mut entry = zip.by_index(i).map_err(|e| fail(e.to_string()))?;
        if entry.is_dir() || entry.enclosed_name().is_none() || !wanted(entry.name()) {
            continue;
        }
        let name = entry.name().to_string();
        out.start_file(name, options).map_err(|e| fail(e.to_string()))?;
        io::copy(&mut entry, &mut out).map_err(|e| fail(e.to_string()))?;
    }
    out.finish().map_err(|e| fail(e.to_string()))?;
    fs::rename(&part, into).map_err(|e| fail(e.to_string()))
}

pub(super) fn prune_in(dir: &Path, used: &[String]) {
    for entry in fs::read_dir(dir).into_iter().flatten().flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        if name.strip_suffix(".zip").is_some_and(|version| !used.iter().any(|u| u == version)) {
            let _ = fs::remove_file(entry.path());
        }
    }
}

pub fn prune() {
    let used: Vec<String> = crate::meta::list().into_iter().map(|m| m.version).collect();
    prune_in(&folder(), &used);
}
