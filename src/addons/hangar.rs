use std::collections::HashMap;

use serde::Deserialize;

use super::http::get;
use super::kinds::Kind;
use super::{Addon, Project};

const API: &str = "https://hangar.papermc.io/api/v1";
const SITE: &str = "https://hangar.papermc.io";
const PLATFORM: &str = "PAPER";

#[derive(Deserialize)]
struct Page<T> {
    result: Vec<T>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct HangarProject {
    id: u64,
    name: String,
    namespace: Namespace,
    stats: Stats,
    category: String,
    description: String,
    avatar_url: Option<String>,
}

#[derive(Deserialize)]
struct Namespace {
    owner: String,
    slug: String,
}

#[derive(Deserialize)]
struct Stats {
    downloads: u64,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Version {
    id: u64,
    name: String,
    created_at: String,
    channel: Channel,
    #[serde(default)]
    downloads: HashMap<String, Download>,
    #[serde(default)]
    plugin_dependencies: HashMap<String, Vec<Dependency>>,
}

#[derive(Deserialize)]
struct Channel {
    name: String,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Download {
    file_info: Option<FileInfo>,
    external_url: Option<String>,
    download_url: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct FileInfo {
    name: String,
    size_bytes: u64,
    sha256_hash: Option<String>,
}

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
struct Dependency {
    project_id: Option<u64>,
    required: bool,
}

fn page_of(p: &HangarProject) -> String {
    format!("{SITE}/{}/{}", p.namespace.owner, p.namespace.slug)
}

fn to_project(p: HangarProject) -> Project {
    Project {
        source: "hangar",
        url: page_of(&p),
        id: p.id.to_string(),
        slug: p.namespace.slug,
        title: p.name,
        description: p.description,
        author: p.namespace.owner,
        downloads: p.stats.downloads,
        icon: p.avatar_url,
        categories: vec![p.category.replace('_', "-")],
        manual_only: false,
    }
}

fn is_folia(kind: &Kind) -> bool {
    kind.loaders.contains(&"folia")
}

pub async fn search(query: &str, kind: &Kind, game_version: &str, limit: u32) -> Result<Vec<Project>, String> {
    let mut params = vec![("platform", PLATFORM.to_string()), ("version", game_version.to_string()), ("limit", limit.to_string())];
    if query.is_empty() {
        params.push(("sort", "-downloads".into()));
    } else {
        params.push(("query", query.to_string()));
        params.push(("prioritizeExactMatch", "true".into()));
    }
    if is_folia(kind) {
        params.push(("tag", "SUPPORTS_FOLIA".into()));
    }
    let found: Page<HangarProject> = get(&format!("{API}/projects"), &params).await?;
    Ok(found.result.into_iter().map(to_project).collect())
}

pub async fn project(reference: &str) -> Result<Project, String> {
    if reference.is_empty() || reference.contains(['/', '?', '#', '\\']) {
        return Err("A Hangar project is named by its id or slug. Use the id from search_addons.".into());
    }
    let found: HangarProject = get(&format!("{API}/projects/{reference}"), &[]).await.map_err(|e| format!("Hangar has no project “{reference}”. ({e})"))?;
    Ok(to_project(found))
}

fn is_release(channel: &str) -> bool {
    let name = channel.to_lowercase();
    name.contains("release") || name.contains("stable")
}

pub async fn versions(project_id: &str, _kind: &Kind, game_version: &str) -> Result<Vec<Addon>, String> {
    let params = [("platform", PLATFORM.to_string()), ("platformVersion", game_version.to_string()), ("limit", "50".into())];
    let found: Page<Version> = get(&format!("{API}/projects/{project_id}/versions"), &params).await?;
    let page = format!("{SITE}/");
    let mut list: Vec<(Addon, bool, String)> = found
        .result
        .into_iter()
        .filter_map(|mut v| {
            let d = v.downloads.remove(PLATFORM)?;
            let file_name = d.file_info.as_ref().map(|f| f.name.clone()).unwrap_or_else(|| format!("{}.jar", v.name));
            let url = d.download_url.filter(|_| file_name.to_lowercase().ends_with(".jar"));
            let required = v
                .plugin_dependencies
                .remove(PLATFORM)
                .unwrap_or_default()
                .into_iter()
                .filter(|x| x.required)
                .filter_map(|x| x.project_id.map(|id| id.to_string()))
                .collect();
            let addon = Addon {
                version_id: v.id.to_string(),
                version_name: v.name,
                manual_url: url.is_none().then(|| d.external_url.clone().unwrap_or_else(|| page.clone())),
                url,
                file_name,
                size: d.file_info.as_ref().map(|f| f.size_bytes).unwrap_or(0),
                sha1: None,
                sha256: d.file_info.and_then(|f| f.sha256_hash),
                required,
            };
            Some((addon, is_release(&v.channel.name), v.created_at))
        })
        .collect();
    list.sort_by(|a, b| {
        let rank = |x: &(Addon, bool, String)| u8::from(x.0.url.is_none()) * 2 + u8::from(!x.1);
        rank(a).cmp(&rank(b)).then(b.2.cmp(&a.2))
    });
    Ok(list.into_iter().map(|(a, _, _)| a).collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    async fn a_project_reference_cannot_leave_the_projects_path() {
        for bad in ["", "a/b", "../x", "x?y", "x#y", "a\\b"] {
            assert!(project(bad).await.is_err(), "{bad}");
        }
    }

    #[test]
    fn release_channels_are_told_apart() {
        assert!(is_release("Release"));
        assert!(is_release("Stable"));
        assert!(!is_release("Snapshot"));
        assert!(!is_release("Beta"));
    }

    #[tokio::test]
    #[ignore]
    async fn finds_installs_and_dependencies_on_the_live_site() {
        let kind = super::super::kind_of("paper").unwrap();
        let found = search("viabackwards", &kind, "1.21.4", 3).await.unwrap();
        assert!(found.iter().any(|p| p.title == "ViaBackwards"));
        let item = project("ViaBackwards").await.unwrap();
        assert_eq!(item.url, "https://hangar.papermc.io/ViaVersion/ViaBackwards");
        let list = versions(&item.id, &kind, "1.21.4").await.unwrap();
        let first = list.first().unwrap();
        assert!(first.url.as_deref().unwrap().starts_with("https://hangarcdn.papermc.io/"));
        assert_eq!(first.sha256.as_deref().map(str::len), Some(64));
        assert!(first.required.contains(&"31".to_string()));
        let folia = super::super::kind_of("folia").unwrap();
        assert!(!search("", &folia, "1.21.4", 3).await.unwrap().is_empty());
    }
}
