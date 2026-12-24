use std::collections::HashMap;

use serde::Deserialize;
use serde_json::{json, Value};

use super::version::newest;
use crate::addons::http::get;

pub struct Plan {
    pub java: u32,
    pub steps: Vec<Value>,
    pub launch: Vec<String>,
    pub version: String,
}

pub const SOFTWARE: [(&str, &str); 9] = [
    ("vanilla", "Vanilla"),
    ("paper", "Paper"),
    ("folia", "Folia"),
    ("purpur", "Purpur"),
    ("spigot", "Spigot"),
    ("fabric", "Fabric"),
    ("quilt", "Quilt"),
    ("forge", "Forge"),
    ("neoforge", "NeoForge"),
];

pub fn download(url: &str, file: &str, label: &str, sha1: Option<String>, sha256: Option<String>) -> Value {
    json!({ "kind": "download", "url": url, "file": file, "label": label, "sha1": sha1, "sha256": sha256 })
}

pub fn jar(java: u32, url: String, label: String, sha1: Option<String>, sha256: Option<String>, version: String) -> Plan {
    Plan { java, steps: vec![download(&url, "server.jar", &label, sha1, sha256)], launch: vec!["-jar".into(), "server.jar".into(), "nogui".into()], version }
}

const MANIFEST: &str = "https://piston-meta.mojang.com/mc/game/version_manifest_v2.json";

#[derive(Deserialize)]
struct Manifest {
    latest: Latest,
    versions: Vec<Entry>,
}

#[derive(Deserialize)]
struct Latest {
    release: String,
}

#[derive(Deserialize)]
struct Entry {
    id: String,
    url: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Release {
    java_version: Option<JavaVersion>,
    downloads: Option<Downloads>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct JavaVersion {
    major_version: u32,
}

#[derive(Deserialize)]
struct Downloads {
    server: Option<Download>,
}

#[derive(Deserialize)]
struct Download {
    url: String,
    sha1: Option<String>,
}

async fn release(version: Option<&str>) -> Result<(String, Release), String> {
    let manifest: Manifest = get(MANIFEST, &[]).await?;
    let id = version.map(String::from).unwrap_or(manifest.latest.release);
    let entry = manifest.versions.iter().find(|v| v.id == id).ok_or_else(|| format!("Mojang doesn’t list Minecraft {id}."))?;
    Ok((id, get(&entry.url, &[]).await?))
}

pub async fn java_for(version: &str) -> Result<u32, String> {
    let (_, file) = release(Some(version)).await?;
    Ok(file.java_version.map_or(8, |j| j.major_version))
}

fn missing(name: &str, version: &str, why: &str) -> String {
    format!("{name} doesn’t offer a download for {version} ({why}).")
}

pub async fn plan(software: &str, version: Option<&str>) -> Result<Plan, String> {
    match software {
        "vanilla" => vanilla(version).await,
        "paper" => papermc("paper", "Paper", version).await,
        "folia" => papermc("folia", "Folia", version).await,
        "purpur" => purpur(version).await,
        "fabric" => fabric(version).await,
        "quilt" => super::loaders::quilt(version).await,
        "forge" => super::loaders::forge(version).await,
        "neoforge" => super::loaders::neoforge(version).await,
        "spigot" => super::loaders::spigot(version).await,
        other => Err(format!("Mineshire can create {} servers this way. “{other}” isn’t one of them.", SOFTWARE.map(|s| s.0).join(", "))),
    }
}

async fn vanilla(version: Option<&str>) -> Result<Plan, String> {
    let (id, file) = release(version).await?;
    let server = file.downloads.and_then(|d| d.server).ok_or_else(|| missing("Mojang", &id, "no server file is listed"))?;
    Ok(jar(file.java_version.map_or(8, |j| j.major_version), server.url, format!("Downloading Minecraft {id}"), server.sha1, None, id))
}

#[derive(Deserialize)]
struct PaperProject {
    versions: HashMap<String, Vec<String>>,
}

#[derive(Deserialize)]
struct Build {
    downloads: HashMap<String, BuildFile>,
}

#[derive(Deserialize)]
struct BuildFile {
    url: String,
    checksums: Option<Checksums>,
}

#[derive(Deserialize)]
struct Checksums {
    sha256: Option<String>,
}

async fn papermc(project: &str, name: &str, version: Option<&str>) -> Result<Plan, String> {
    let id = match version {
        Some(v) => v.to_string(),
        None => {
            let all: PaperProject = get(&format!("https://fill.papermc.io/v3/projects/{project}"), &[]).await?;
            newest(all.versions.into_values().flatten()).ok_or_else(|| missing(name, "any version", "its version list is empty"))?
        }
    };
    let build: Build = get(&format!("https://fill.papermc.io/v3/projects/{project}/versions/{id}/builds/latest"), &[]).await.map_err(|e| missing(name, &id, &e))?;
    let file = build.downloads.get("server:default").ok_or_else(|| missing(name, &id, "no server file in its latest build"))?;
    Ok(jar(java_for(&id).await?, file.url.clone(), format!("Downloading {name} {id}"), None, file.checksums.as_ref().and_then(|c| c.sha256.clone()), id))
}

#[derive(Deserialize)]
struct PurpurProject {
    versions: Vec<String>,
}

async fn purpur(version: Option<&str>) -> Result<Plan, String> {
    let id = match version {
        Some(v) => v.to_string(),
        None => {
            let all: PurpurProject = get("https://api.purpurmc.org/v2/purpur", &[]).await?;
            newest(all.versions).ok_or_else(|| missing("Purpur", "any version", "its version list is empty"))?
        }
    };
    Ok(jar(java_for(&id).await?, format!("https://api.purpurmc.org/v2/purpur/{id}/latest/download"), format!("Downloading Purpur {id}"), None, None, id))
}

#[derive(Deserialize)]
struct Stable {
    version: String,
    stable: bool,
}

#[derive(Deserialize)]
struct Game {
    version: String,
    stable: bool,
}

fn first_stable(list: &[Stable], what: &str) -> Result<String, String> {
    list.iter().find(|v| v.stable).map(|v| v.version.clone()).ok_or_else(|| missing("Fabric", "any version", &format!("no stable {what}")))
}

async fn fabric(version: Option<&str>) -> Result<Plan, String> {
    let id = match version {
        Some(v) => v.to_string(),
        None => {
            let games: Vec<Game> = get("https://meta.fabricmc.net/v2/versions/game", &[]).await?;
            games.into_iter().find(|g| g.stable).map(|g| g.version).ok_or_else(|| missing("Fabric", "any version", "no stable game version"))?
        }
    };
    let loaders: Vec<Stable> = get("https://meta.fabricmc.net/v2/versions/loader", &[]).await?;
    let installers: Vec<Stable> = get("https://meta.fabricmc.net/v2/versions/installer", &[]).await?;
    let (loader, installer) = (first_stable(&loaders, "loader")?, first_stable(&installers, "installer")?);
    let url = format!("https://meta.fabricmc.net/v2/versions/loader/{id}/{loader}/{installer}/server/jar");
    Ok(jar(java_for(&id).await?, url, format!("Downloading Fabric {id}"), None, None, id))
}
