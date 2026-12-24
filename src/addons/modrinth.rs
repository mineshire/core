use serde::Deserialize;
use serde_json::json;

use super::http::get;
use super::kinds::Kind;
use super::{Addon, Project};

const API: &str = "https://api.modrinth.com/v2";

#[derive(Deserialize)]
struct Hits {
    hits: Vec<Hit>,
}

#[derive(Deserialize)]
struct Hit {
    project_id: String,
    slug: String,
    title: String,
    description: String,
    author: String,
    downloads: u64,
    icon_url: Option<String>,
    display_categories: Vec<String>,
}

#[derive(Deserialize)]
struct Details {
    id: String,
    slug: String,
    title: String,
    description: String,
    downloads: u64,
    icon_url: Option<String>,
    categories: Vec<String>,
}

#[derive(Deserialize)]
struct Member {
    role: String,
    user: User,
}

#[derive(Deserialize)]
struct User {
    username: String,
}

#[derive(Deserialize)]
struct Version {
    id: String,
    name: String,
    version_number: String,
    version_type: String,
    files: Vec<File>,
    dependencies: Vec<Dependency>,
}

#[derive(Deserialize)]
struct File {
    filename: String,
    url: String,
    primary: bool,
    size: u64,
    #[serde(default)]
    hashes: Hashes,
}

#[derive(Deserialize, Default)]
struct Hashes {
    sha1: Option<String>,
}

#[derive(Deserialize)]
struct Dependency {
    project_id: Option<String>,
    dependency_type: String,
}

fn page(slug: &str, kind: &str) -> String {
    format!("https://modrinth.com/{kind}/{slug}")
}

pub async fn search(query: &str, kind: &Kind, game_version: &str, limit: u32) -> Result<Vec<Project>, String> {
    let mut facets = vec![vec![format!("project_type:{}", kind.kind)], vec![format!("versions:{game_version}")]];
    facets.push(kind.loaders.iter().map(|l| format!("categories:{l}")).collect());
    if kind.kind == "mod" {
        facets.push(vec!["server_side:required".into(), "server_side:optional".into()]);
    }
    let params = [("query", query.to_string()), ("index", "relevance".into()), ("limit", limit.to_string()), ("facets", json!(facets).to_string())];
    let found: Hits = get(&format!("{API}/search"), &params).await?;
    Ok(found
        .hits
        .into_iter()
        .map(|h| Project {
            source: "modrinth",
            url: page(&h.slug, kind.kind),
            id: h.project_id,
            slug: h.slug,
            title: h.title,
            description: h.description,
            author: h.author,
            downloads: h.downloads,
            icon: h.icon_url,
            categories: h.display_categories,
            manual_only: false,
        })
        .collect())
}

pub async fn project(reference: &str, kind: &Kind) -> Result<Project, String> {
    let details: Details = get(&format!("{API}/project/{reference}"), &[]).await.map_err(|e| format!("Modrinth has no project “{reference}”. ({e})"))?;
    let members: Vec<Member> = get(&format!("{API}/project/{}/members", details.id), &[]).await.unwrap_or_default();
    let author = members.iter().find(|m| m.role == "Owner").or(members.first()).map(|m| m.user.username.clone()).unwrap_or_default();
    Ok(Project {
        source: "modrinth",
        url: page(&details.slug, kind.kind),
        id: details.id,
        slug: details.slug,
        title: details.title,
        description: details.description,
        author,
        downloads: details.downloads,
        icon: details.icon_url,
        categories: details.categories,
        manual_only: false,
    })
}

pub async fn versions(project_id: &str, kind: &Kind, game_version: &str) -> Result<Vec<Addon>, String> {
    let params = [("loaders", json!(kind.loaders).to_string()), ("game_versions", json!([game_version]).to_string())];
    let mut all: Vec<Version> = get(&format!("{API}/project/{project_id}/version"), &params).await?;
    all.sort_by_key(|v| v.version_type != "release");
    Ok(all
        .into_iter()
        .filter_map(|v| {
            let file = v.files.iter().find(|f| f.primary).or(v.files.first())?;
            Some(Addon {
                required: v.dependencies.iter().filter(|d| d.dependency_type == "required").filter_map(|d| d.project_id.clone()).collect(),
                version_id: v.id,
                version_name: if v.version_number.is_empty() { v.name } else { v.version_number },
                file_name: file.filename.clone(),
                url: Some(file.url.clone()),
                size: file.size,
                sha1: file.hashes.sha1.clone(),
                sha256: None,
                manual_url: None,
            })
        })
        .collect())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_file_keeps_the_checksum_it_was_published_with() {
        let file: File = serde_json::from_str(r#"{"filename":"a.jar","url":"https://cdn.modrinth.com/a.jar","primary":true,"size":1,"hashes":{"sha1":"ab","sha512":"cd"}}"#).unwrap();
        assert_eq!(file.hashes.sha1.as_deref(), Some("ab"));
    }

    #[tokio::test]
    #[ignore]
    async fn versions_carry_a_checksum_on_the_live_site() {
        let kind = super::super::kind_of("fabric").unwrap();
        let list = versions("lithium", &kind, "1.21.4").await.unwrap();
        assert_eq!(list.first().unwrap().sha1.as_deref().map(str::len), Some(40));
    }
}
