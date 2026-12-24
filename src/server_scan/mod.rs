use regex::Regex;
use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};

use super::meta::Launch;
use super::{download, paths, runtime};

mod detect;

use detect::*;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LaunchChoice {
    pub label: String,
    pub launch: Launch,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Inspection {
    pub token: String,
    pub root: String,
    pub folder_name: String,
    pub from_zip: bool,
    pub bytes: u64,
    pub files: u64,
    pub edition: String,
    pub launches: Vec<LaunchChoice>,
    pub provider: Option<String>,
    pub version: Option<String>,
    pub port: Option<u16>,
    pub max_players: Option<u32>,
    pub online_mode: Option<bool>,
    pub memory_gb: Option<f64>,
    pub eula_accepted: bool,
    pub worlds: u32,
    pub plugins: u32,
    pub mods: u32,
    pub has_icon: bool,
    pub notes: Vec<String>,
}

pub fn staging(token: &str) -> PathBuf {
    paths::cache_dir().join(format!("import-{token}"))
}

fn is_zip(path: &Path) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case("zip"))
}

fn has_extension(path: &Path, ext: &str) -> bool {
    path.extension().is_some_and(|e| e.eq_ignore_ascii_case(ext))
}

fn looks_like_server(dir: &Path) -> bool {
    let Ok(entries) = fs::read_dir(dir) else { return false };
    entries.flatten().any(|e| {
        let name = e.file_name().to_string_lossy().to_lowercase();
        name == "server.properties"
            || name == "eula.txt"
            || name == "bedrock_server.exe"
            || name == "bedrock_server"
            || name.ends_with(".jar")
    })
}

fn find_root(base: &Path, depth: u8) -> Option<PathBuf> {
    if looks_like_server(base) {
        return Some(base.to_path_buf());
    }
    if depth == 0 {
        return None;
    }
    let mut inner = fs::read_dir(base)
        .ok()?
        .flatten()
        .filter(|e| e.file_type().is_ok_and(|t| t.is_dir()))
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            !name.starts_with('.') && name != "__MACOSX"
        });
    let only = inner.next()?;
    if inner.next().is_some() {
        return None;
    }
    find_root(&only.path(), depth - 1)
}

fn count(dir: &Path, bytes: &mut u64, files: &mut u64) {
    let Ok(entries) = fs::read_dir(dir) else { return };
    for entry in entries.flatten() {
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() {
            continue;
        }
        if kind.is_dir() {
            count(&entry.path(), bytes, files);
        } else {
            *files += 1;
            *bytes += entry.metadata().map(|m| m.len()).unwrap_or(0);
        }
    }
}

fn analyse(root: &Path, mut found: Inspection) -> Result<Inspection, String> {
    found.root = root.to_string_lossy().into_owned();
    found.folder_name = root.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_else(|| "Imported server".into());
    count(root, &mut found.bytes, &mut found.files);

    let props = read_properties(root);
    found.port = props.get("server-port").and_then(|v| v.parse().ok());
    found.max_players = props.get("max-players").and_then(|v| v.parse().ok());
    found.online_mode = props.get("online-mode").map(|v| v == "true");
    found.eula_accepted = fs::read_to_string(root.join("eula.txt")).is_ok_and(|t| t.lines().any(|l| l.trim() == "eula=true"));
    found.has_icon = root.join("server-icon.png").is_file();
    found.plugins = count_jars(&root.join("plugins"));
    found.mods = count_jars(&root.join("mods"));
    let level = props.get("level-name").cloned().unwrap_or_else(|| "world".into());
    found.worlds = fs::read_dir(root)
        .map(|e| e.flatten().filter(|d| d.path().join("level.dat").is_file()).count() as u32)
        .unwrap_or(0);
    if found.worlds == 0 && root.join(&level).is_dir() {
        found.worlds = 1;
    }

    if root.join("bedrock_server.exe").is_file() || root.join("bedrock_server").is_file() {
        found.edition = "bedrock".into();
        found.provider = Some("bedrock".into());
        found.launches.push(LaunchChoice { label: "Bedrock server program".into(), launch: Launch::Native { exe: "bedrock_server".into() } });
        found.notes.push("Mineshire can’t tell which Bedrock version this is. Choose it yourself.".into());
        return Ok(found);
    }

    found.edition = "java".into();
    let mut scripts = Vec::new();
    let (script_jar, memory) = read_script(root, &mut scripts);
    found.memory_gb = memory;
    let mut jars: Vec<String> = fs::read_dir(root)
        .map(|e| e.flatten().filter(|f| has_extension(&f.path(), "jar")).map(|f| f.file_name().to_string_lossy().into_owned()).collect())
        .unwrap_or_default();
    jars.retain(|j| !j.to_lowercase().contains("installer"));
    jars.sort();

    let modern = modern_loader(root);
    if let Some((id, folder, build)) = &modern {
        found.provider = Some((*id).into());
        found.version = if *id == "neoforge" { neoforge_minecraft(build) } else { build.split('-').next().map(String::from) };
        found.launches.push(LaunchChoice {
            label: format!("{} {build} (its launch files)", if *id == "neoforge" { "NeoForge" } else { "Forge" }),
            launch: Launch::Java { args: vec![format!("@{folder}/{{os}}_args.txt"), "nogui".into()] },
        });
    }
    if let Some(first) = script_jar.as_ref().and_then(|s| jars.iter().position(|j| j == s)) {
        let jar = jars.remove(first);
        jars.insert(0, jar);
    }
    for jar in &jars {
        let tail = if Some(jar) == script_jar.as_ref() { " (what its start script runs)" } else { "" };
        found.launches.push(LaunchChoice { label: format!("{jar}{tail}"), launch: Launch::Java { args: vec!["-jar".into(), jar.clone(), "nogui".into()] } });
    }
    if found.launches.is_empty() {
        return Err("This server has no .jar file to start it with. Look for the server jar and put it in the folder.".into());
    }

    if found.provider.is_none() {
        if root.join(".fabric").is_dir() {
            found.provider = Some("fabric".into());
        }
        if let Ok(text) = fs::read_to_string(root.join("version_history.json")) {
            found.provider = found.provider.or_else(|| provider_in(&text).map(String::from));
            found.version = found.version.or_else(|| Regex::new(r"MC: ([\d.]+)").ok()?.captures(&text).map(|c| c[1].to_string()));
        }
    }
    if found.version.is_none() {
        if let Ok(log) = fs::read_to_string(root.join("logs").join("latest.log")) {
            let head: String = log.lines().take(200).collect::<Vec<_>>().join("\n");
            found.version = Regex::new(r"Starting minecraft server version ([\w.\-]+)").ok().and_then(|re| re.captures(&head).map(|c| c[1].to_string()));
        }
    }
    let named = script_jar.as_deref().or(jars.first().map(String::as_str));
    if found.provider.is_none() {
        found.provider = named.and_then(provider_in).map(String::from);
    }
    if found.version.is_none() {
        found.version = named.and_then(version_in);
    }
    if found.provider.is_none() && jars.iter().any(|j| j.to_lowercase() == "server.jar" || j.to_lowercase().starts_with("minecraft_server")) {
        found.provider = Some("vanilla".into());
    }
    if !scripts.is_empty() {
        found.notes.push(format!("Mineshire starts the server itself, so the start script ({}) isn’t used.", scripts.join(", ")));
    }
    Ok(found)
}

pub fn inspect(source: &Path) -> Result<Inspection, String> {
    if !source.exists() {
        return Err("That can’t be found any more.".into());
    }
    let ours = paths::servers_dir();
    if source.starts_with(&ours) {
        return Err("That is already one of your Mineshire servers.".into());
    }

    let mut found = Inspection::default();
    let base = if source.is_dir() {
        source.to_path_buf()
    } else if is_zip(source) {
        found.token = runtime::now_ms().to_string();
        found.from_zip = true;
        let dir = staging(&found.token);
        let _ = fs::remove_dir_all(&dir);
        download::unpack(source, &dir)?;
        dir
    } else {
        return Err("Pick a server folder or a .zip file.".into());
    };

    let token = found.token.clone();
    let result = find_root(&base, 2)
        .ok_or_else(|| "This doesn’t look like a Minecraft server: there is no server.properties and no server file in it.".to_string())
        .and_then(|root| analyse(&root, found));
    if result.is_err() && !token.is_empty() {
        let _ = fs::remove_dir_all(staging(&token));
    }
    result
}

pub fn discard(token: &str) {
    if !token.is_empty() && token.chars().all(|c| c.is_ascii_digit()) {
        let _ = fs::remove_dir_all(staging(token));
    }
}

#[cfg(test)]
mod tests;
