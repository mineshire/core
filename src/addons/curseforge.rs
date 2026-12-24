use serde::Deserialize;

use super::http::get;
use super::kinds::Kind;
use super::{Addon, Project};

#[cfg(debug_assertions)]
const API: &str = "http://127.0.0.1:1424/v1/curseforge";
#[cfg(not(debug_assertions))]
const API: &str = "https://api.mineshire.com/v1/curseforge";

#[derive(Deserialize)]
struct Many {
    data: Vec<Mod>,
}

#[derive(Deserialize)]
struct One {
    data: Mod,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Mod {
    id: u64,
    slug: String,
    name: String,
    summary: String,
    download_count: f64,
    logo: Option<Logo>,
    authors: Vec<Author>,
    categories: Vec<Category>,
    links: Option<Links>,
    allow_mod_distribution: Option<bool>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Logo {
    thumbnail_url: Option<String>,
    url: Option<String>,
}

#[derive(Deserialize)]
struct Author {
    name: String,
}

#[derive(Deserialize)]
struct Category {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Links {
    website_url: Option<String>,
}

#[derive(Deserialize)]
struct Files {
    data: Vec<CfFile>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct CfFile {
    id: u64,
    mod_id: u64,
    display_name: String,
    file_name: String,
    release_type: u8,
    file_date: String,
    file_length: u64,
    #[serde(default)]
    hashes: Vec<Hash>,
    download_url: Option<String>,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct Hash {
    value: String,
    algo: u8,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dependency {
    mod_id: u64,
    relation_type: u8,
}

const REQUIRED: u8 = 3;
const SHA1: u8 = 1;

fn class_of(kind: &Kind) -> u32 {
    if kind.kind == "plugin" {
        5
    } else {
        6
    }
}

fn loader_of(kind: &Kind) -> Option<u32> {
    if kind.kind != "mod" {
        return None;
    }
    kind.loaders.iter().rev().find_map(|l| match *l {
        "forge" => Some(1),
        "fabric" => Some(4),
        "quilt" => Some(5),
        "neoforge" => Some(6),
        _ => None,
    })
}

fn page_of(id: u64) -> String {
    format!("https://www.curseforge.com/projects/{id}")
}

fn to_project(m: Mod) -> Project {
    let manual_only = m.allow_mod_distribution == Some(false);
    let logo = m.logo.and_then(|l| l.thumbnail_url.filter(|u| !u.is_empty()).or(l.url));
    Project {
        source: "curseforge",
        url: m.links.and_then(|l| l.website_url).filter(|u| !u.is_empty()).unwrap_or_else(|| page_of(m.id)),
        id: m.id.to_string(),
        slug: m.slug,
        title: m.name,
        description: m.summary,
        author: m.authors.first().map(|a| a.name.clone()).unwrap_or_default(),
        downloads: m.download_count as u64,
        icon: logo,
        categories: m.categories.into_iter().map(|c| c.name.to_lowercase()).collect(),
        manual_only,
    }
}

pub async fn search(query: &str, kind: &Kind, game_version: &str, limit: u32) -> Result<Vec<Project>, String> {
    let mut params = vec![("classId", class_of(kind).to_string()), ("gameVersion", game_version.to_string()), ("sortField", "2".into()), ("pageSize", limit.to_string())];
    if !query.is_empty() {
        params.push(("searchFilter", query.to_string()));
    }
    if let Some(loader) = loader_of(kind) {
        params.push(("modLoaderType", loader.to_string()));
    }
    let found: Many = get(&format!("{API}/search"), &params).await?;
    Ok(found.data.into_iter().map(to_project).collect())
}

pub async fn project(reference: &str) -> Result<Project, String> {
    let id: u64 = reference.parse().map_err(|_| "A CurseForge project is named by its number. Use the id from search_addons.".to_string())?;
    let found: One = get(&format!("{API}/projects/{id}"), &[]).await.map_err(|e| format!("CurseForge has no project {id}. ({e})"))?;
    Ok(to_project(found.data))
}

pub async fn versions(project_id: &str, kind: &Kind, game_version: &str) -> Result<Vec<Addon>, String> {
    let mut params = vec![("gameVersion", game_version.to_string()), ("pageSize", "50".into())];
    if let Some(loader) = loader_of(kind) {
        params.push(("modLoaderType", loader.to_string()));
    }
    let found: Files = get(&format!("{API}/projects/{project_id}/files"), &params).await?;
    let mut files: Vec<CfFile> = found.data.into_iter().filter(|f| f.file_name.to_lowercase().ends_with(".jar")).collect();
    files.sort_by(|a, b| {
        let rank = |f: &CfFile| u8::from(f.download_url.is_none()) * 2 + u8::from(f.release_type != 1);
        rank(a).cmp(&rank(b)).then(b.file_date.cmp(&a.file_date))
    });
    Ok(files
        .into_iter()
        .map(|f| Addon {
            required: f.dependencies.iter().filter(|d| d.relation_type == REQUIRED).map(|d| d.mod_id.to_string()).collect(),
            version_id: f.id.to_string(),
            version_name: f.display_name,
            file_name: f.file_name,
            manual_url: f.download_url.is_none().then(|| page_of(f.mod_id)),
            url: f.download_url,
            size: f.file_length,
            sha1: f.hashes.into_iter().find(|h| h.algo == SHA1).map(|h| h.value),
            sha256: None,
        })
        .collect())
}
