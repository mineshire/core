mod curseforge;
mod hangar;
pub(crate) mod http;
mod kinds;
mod modrinth;
mod records;

use std::collections::HashSet;

use serde::Serialize;

use crate::{files, meta, modpack};
pub use kinds::{kind_of, noun, Kind};

#[derive(Serialize, Clone, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Project {
    pub source: &'static str,
    pub id: String,
    pub slug: String,
    pub title: String,
    pub description: String,
    pub author: String,
    pub downloads: u64,
    pub icon: Option<String>,
    pub categories: Vec<String>,
    pub url: String,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub manual_only: bool,
}

#[derive(Clone, Debug)]
pub struct Addon {
    pub version_id: String,
    pub version_name: String,
    pub file_name: String,
    pub url: Option<String>,
    pub size: u64,
    pub sha1: Option<String>,
    pub sha256: Option<String>,
    pub required: Vec<String>,
    pub manual_url: Option<String>,
}

#[derive(Serialize, Debug)]
#[serde(rename_all = "camelCase")]
pub struct Installed {
    pub title: String,
    pub file: String,
    pub version: String,
    pub source: &'static str,
}

#[derive(Serialize, Debug, Default)]
pub struct Outcome {
    pub installed: Vec<Installed>,
    pub skipped: Vec<String>,
}

pub struct Target {
    pub kind: Kind,
    pub game_version: String,
    pub software: String,
}

pub fn target(server_id: &str) -> Result<Target, String> {
    let server = meta::read(server_id)?;
    let kind = kind_of(&server.provider).ok_or_else(|| format!("Mineshire can’t add plugins or mods to {} servers.", server.provider_name))?;
    Ok(Target { kind, game_version: server.version, software: server.provider_name })
}

fn check_source(source: &str, kind: &Kind, software: &str) -> Result<&'static str, String> {
    match source {
        "modrinth" => Ok("modrinth"),
        "curseforge" if kind.modrinth_only => Err(format!("CurseForge has nothing for {software}. Use Modrinth.")),
        "curseforge" => Ok("curseforge"),
        "hangar" if kind.hangar => Ok("hangar"),
        "hangar" => Err(format!("Hangar only has plugins for Paper, Purpur, Folia and Leaf, so it has nothing for {software}.")),
        other => Err(format!("“{other}” isn’t a source. Use “modrinth”, “curseforge” or “hangar”.")),
    }
}

pub async fn search(server_id: &str, query: &str, source: Option<&str>, limit: u32) -> Result<(Vec<Project>, Vec<String>), String> {
    let target = target(server_id)?;
    let sources: Vec<&str> = match source {
        Some(one) => vec![check_source(one, &target.kind, &target.software)?],
        None if target.kind.modrinth_only => vec!["modrinth"],
        None if target.kind.hangar => vec!["modrinth", "curseforge", "hangar"],
        None => vec!["modrinth", "curseforge"],
    };
    let (mut found, mut notes) = (Vec::new(), Vec::new());
    for name in sources {
        let result = match name {
            "modrinth" => modrinth::search(query, &target.kind, &target.game_version, limit).await,
            "hangar" => hangar::search(query, &target.kind, &target.game_version, limit).await,
            _ => curseforge::search(query, &target.kind, &target.game_version, limit).await,
        };
        match result {
            Ok(mut projects) => found.append(&mut projects),
            Err(e) => notes.push(format!("{name}: {e}")),
        }
    }
    if found.is_empty() && !notes.is_empty() {
        return Err(notes.join(" "));
    }
    Ok((found, notes))
}

async fn project(source: &str, reference: &str, kind: &Kind) -> Result<Project, String> {
    match source {
        "modrinth" => modrinth::project(reference, kind).await,
        "hangar" => hangar::project(reference).await,
        _ => curseforge::project(reference).await,
    }
}

async fn versions(source: &str, project_id: &str, target: &Target) -> Result<Vec<Addon>, String> {
    match source {
        "modrinth" => modrinth::versions(project_id, &target.kind, &target.game_version).await,
        "hangar" => hangar::versions(project_id, &target.kind, &target.game_version).await,
        _ => curseforge::versions(project_id, &target.kind, &target.game_version).await,
    }
}

fn pick(all: Vec<Addon>, wanted: Option<&str>, title: &str, game_version: &str) -> Result<Addon, String> {
    match wanted {
        Some(version) => all
            .into_iter()
            .find(|a| a.version_id == version || a.version_name == version)
            .ok_or_else(|| format!("{title} has no version “{version}” for Minecraft {game_version}.")),
        None => all.into_iter().next().ok_or_else(|| format!("{title} has no version made for Minecraft {game_version} on this server’s software.")),
    }
}

fn safe_name(name: &str) -> bool {
    !name.is_empty() && !name.contains(['/', '\\', ':']) && name.to_lowercase().ends_with(".jar")
}

pub async fn install(server_id: &str, source: &str, reference: &str, version: Option<&str>) -> Result<Outcome, String> {
    let target = target(server_id)?;
    let source = check_source(source, &target.kind, &target.software)?;
    let mut outcome = Outcome::default();
    let mut seen = HashSet::new();
    let mut queue = vec![(reference.to_string(), version.map(String::from), true)];
    while let Some((reference, wanted, asked)) = queue.pop() {
        let item = match project(source, &reference, &target.kind).await {
            Ok(item) => item,
            Err(e) if asked => return Err(e),
            Err(e) => {
                outcome.skipped.push(format!("A needed project ({reference}) couldn’t be looked up: {e}"));
                continue;
            }
        };
        if !seen.insert(item.id.clone()) || seen.len() > 12 {
            continue;
        }
        let step = async {
            if item.manual_only {
                return Err(format!("The author of {} only allows downloads from {}. Download it there and add it with write_file or by hand.", item.title, item.url));
            }
            let addon = pick(versions(source, &item.id, &target).await?, wanted.as_deref(), &item.title, &target.game_version)?;
            let Some(url) = addon.url.clone() else {
                return Err(format!("{} can’t be downloaded by Mineshire. Get it from {}.", item.title, addon.manual_url.clone().unwrap_or_else(|| item.url.clone())));
            };
            if !modpack::allowed_host(&url) || !safe_name(&addon.file_name) {
                return Err(format!("The download for {} was refused: it doesn’t come from a trusted site.", item.title));
            }
            files::save_url(server_id, &url, target.kind.folder, &addon.file_name, addon.sha1.as_deref(), addon.sha256.as_deref()).await?;
            records::remember(server_id, target.kind.folder, &item, &addon).await;
            Ok(addon)
        }
        .await;
        match step {
            Ok(addon) => {
                queue.extend(addon.required.iter().map(|id| (id.clone(), None, false)));
                outcome.installed.push(Installed { title: item.title, file: addon.file_name, version: addon.version_name, source: item.source });
            }
            Err(e) if asked => return Err(e),
            Err(e) => outcome.skipped.push(e),
        }
    }
    Ok(outcome)
}

pub async fn remove(server_id: &str, file: &str) -> Result<(), String> {
    let target = target(server_id)?;
    if !safe_name(file) {
        return Err("Give the file name of the plugin or mod, like “EssentialsX.jar”.".into());
    }
    files::delete(server_id, &format!("{}/{file}", target.kind.folder))?;
    records::forget(server_id, target.kind.folder, file).await;
    Ok(())
}

pub async fn installed(server_id: &str) -> Result<serde_json::Value, String> {
    let target = target(server_id)?;
    let entries = files::list_addons(server_id, target.kind.folder, ".jar")?;
    let known = records::read(server_id).await;
    let rows: Vec<serde_json::Value> = entries
        .iter()
        .map(|e| {
            let record = known.get(&format!("{}/{}", target.kind.folder, e.name));
            serde_json::json!({
                "file": e.name,
                "sizeBytes": e.size,
                "project": record.and_then(|r| r["project"]["title"].as_str()),
                "source": record.and_then(|r| r["project"]["source"].as_str()),
                "version": record.and_then(|r| r["versionNumber"].as_str()),
            })
        })
        .collect();
    Ok(serde_json::json!({ "folder": target.kind.folder, "kind": noun(&target.kind), "items": rows }))
}
