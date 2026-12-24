use std::collections::HashMap;

use regex::Regex;
use serde::Deserialize;
use serde_json::json;

use super::plans::{download, java_for, Plan};
use super::version::{compare, newest};
use crate::addons::http::{get, get_text};

fn at_least(version: &str, minimum: &str) -> bool {
    compare(version, minimum) != std::cmp::Ordering::Less
}

fn missing(name: &str, version: &str, why: &str) -> String {
    format!("{name} doesn’t offer a download for {version} ({why}).")
}

async fn maven_sha1(url: &str) -> Result<String, String> {
    let text = get_text(&format!("{url}.sha1")).await?;
    let sha1 = text.split_whitespace().next().unwrap_or("").to_lowercase();
    if sha1.len() == 40 && sha1.chars().all(|c| c.is_ascii_hexdigit()) {
        Ok(sha1)
    } else {
        Err("The download site published no usable checksum for this file, so it wasn’t downloaded.".into())
    }
}

#[derive(Deserialize)]
struct Promotions {
    promos: HashMap<String, String>,
}

pub async fn forge(version: Option<&str>) -> Result<Plan, String> {
    let all: Promotions = get("https://files.minecraftforge.net/net/minecraftforge/forge/promotions_slim.json", &[]).await?;
    let id = match version {
        Some(v) => v.to_string(),
        None => newest(all.promos.keys().filter_map(|k| k.strip_suffix("-latest").map(String::from))).ok_or_else(|| missing("Forge", "any version", "its list is empty"))?,
    };
    if !at_least(&id, "1.12") {
        return Err(missing("Mineshire", &id, "Forge servers older than 1.12 can’t be installed yet"));
    }
    let build = all.promos.get(&format!("{id}-recommended")).or_else(|| all.promos.get(&format!("{id}-latest"))).ok_or_else(|| missing("Forge", &id, "no build is listed"))?;
    let full = format!("{id}-{build}");
    let installer = format!("forge-{full}-installer.jar");
    let url = format!("https://maven.minecraftforge.net/net/minecraftforge/forge/{full}/{installer}");
    let launch = if at_least(&id, "1.17") {
        vec![format!("@libraries/net/minecraftforge/forge/{full}/{{os}}_args.txt"), "nogui".to_string()]
    } else {
        vec!["-jar".to_string(), format!("forge-{full}.jar"), "nogui".to_string()]
    };
    let steps = vec![
        download(&url, &installer, &format!("Downloading Forge {build}"), Some(maven_sha1(&url).await?), None),
        json!({ "kind": "java", "args": ["-jar", installer, "--installServer"], "label": "Installing Forge (this takes a few minutes)" }),
    ];
    Ok(Plan { java: java_for(&id).await?, steps, launch, version: id })
}

#[derive(Deserialize)]
struct Builds {
    versions: Vec<String>,
}

pub(super) fn minecraft_of(build: &str) -> Option<String> {
    let clean = build.split('-').next().unwrap_or("");
    let mut parts = clean.split('.');
    let (a, b, c) = (parts.next()?, parts.next(), parts.next());
    let major: u32 = a.parse().ok().filter(|m| *m != 0)?;
    fn present(x: Option<&str>) -> Option<&str> {
        x.filter(|v| *v != "0")
    }
    Some(if major >= 26 {
        match present(c) {
            Some(c) => format!("{a}.{}.{c}", b.unwrap_or("0")),
            None => format!("{a}.{}", b.unwrap_or("0")),
        }
    } else {
        match present(b) {
            Some(b) => format!("1.{a}.{b}"),
            None => format!("1.{a}"),
        }
    })
}

pub async fn neoforge(version: Option<&str>) -> Result<Plan, String> {
    let all: Builds = get("https://maven.neoforged.net/api/maven/versions/releases/net/neoforged/neoforge", &[]).await?;
    let id = match version {
        Some(v) => v.to_string(),
        None => newest(all.versions.iter().filter(|b| !b.contains("-beta")).filter_map(|b| minecraft_of(b))).ok_or_else(|| missing("NeoForge", "any version", "its list is empty"))?,
    };
    let fits: Vec<&String> = all.versions.iter().filter(|b| minecraft_of(b).as_deref() == Some(id.as_str())).collect();
    let build = fits.iter().rev().find(|b| !b.contains("-beta")).or(fits.last()).ok_or_else(|| missing("NeoForge", &id, "no build is listed"))?;
    let installer = format!("neoforge-{build}-installer.jar");
    let url = format!("https://maven.neoforged.net/releases/net/neoforged/neoforge/{build}/{installer}");
    let steps = vec![
        download(&url, &installer, &format!("Downloading NeoForge {build}"), Some(maven_sha1(&url).await?), None),
        json!({ "kind": "java", "args": ["-jar", installer, "--installServer"], "label": "Installing NeoForge (this takes a few minutes)" }),
    ];
    let launch = vec![format!("@libraries/net/neoforged/neoforge/{build}/{{os}}_args.txt"), "nogui".to_string()];
    Ok(Plan { java: java_for(&id).await?, steps, launch, version: id })
}

#[derive(Deserialize)]
struct QuiltInstaller {
    url: String,
}

#[derive(Deserialize)]
struct QuiltGame {
    version: String,
    stable: bool,
}

pub async fn quilt(version: Option<&str>) -> Result<Plan, String> {
    let id = match version {
        Some(v) => v.to_string(),
        None => {
            let games: Vec<QuiltGame> = get("https://meta.quiltmc.org/v3/versions/game", &[]).await?;
            games.into_iter().find(|g| g.stable).map(|g| g.version).ok_or_else(|| missing("Quilt", "any version", "no stable game version"))?
        }
    };
    let installers: Vec<QuiltInstaller> = get("https://meta.quiltmc.org/v3/versions/installer", &[]).await?;
    let installer = installers.first().ok_or_else(|| missing("Quilt", &id, "no installer is listed"))?;
    let steps = vec![
        download(&installer.url, "quilt-installer.jar", "Downloading the Quilt installer", None, None),
        json!({ "kind": "java", "args": ["-jar", "quilt-installer.jar", "install", "server", id, "--download-server", "--install-dir=."], "label": format!("Installing Quilt for {id}") }),
    ];
    Ok(Plan { java: java_for(&id).await?, steps, launch: vec!["-jar".into(), "quilt-server-launch.jar".into(), "nogui".into()], version: id })
}

pub async fn spigot(version: Option<&str>) -> Result<Plan, String> {
    let id = match version {
        Some(v) => v.to_string(),
        None => {
            let listing = get_text("https://hub.spigotmc.org/versions/").await?;
            let found = Regex::new(r"(\d+(?:\.\d+)+)\.json").map_err(|e| e.to_string())?;
            newest(found.captures_iter(&listing).map(|c| c[1].to_string())).ok_or_else(|| missing("Spigot", "any version", "its list is empty"))?
        }
    };
    let steps = vec![
        download("https://hub.spigotmc.org/jenkins/job/BuildTools/lastSuccessfulBuild/artifact/target/BuildTools.jar", "BuildTools.jar", "Downloading BuildTools", None, None),
        json!({ "kind": "java", "args": ["-jar", "BuildTools.jar", "--rev", id], "label": format!("Building Spigot {id} (this takes several minutes)"), "compiler": true }),
    ];
    Ok(Plan { java: java_for(&id).await?.max(17), steps, launch: vec!["-jar".into(), format!("spigot-{id}.jar"), "nogui".into()], version: id })
}
