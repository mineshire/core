use serde::{Deserialize, Serialize};
use std::fs;
use std::path::Path;
use crate::host::Host;

use super::meta::{self, ServerMeta};
use super::server_scan::staging;
use super::{java, paths};

#[derive(Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ImportRequest {
    pub meta: ServerMeta,
    pub root: String,
    pub token: String,
    pub accept_eula: bool,
}

#[derive(Serialize, Clone)]
#[serde(rename_all = "camelCase")]
struct Progress<'a> {
    id: &'a str,
    step: usize,
    steps: usize,
    label: &'a str,
    fraction: f64,
}

fn junk(name: &str) -> bool {
    matches!(name.to_lowercase().as_str(), ".ds_store" | "thumbs.db" | "desktop.ini")
}

fn total_files(dir: &Path) -> u64 {
    let Ok(entries) = fs::read_dir(dir) else { return 0 };
    entries
        .flatten()
        .map(|e| match e.file_type() {
            Ok(t) if t.is_dir() => total_files(&e.path()),
            Ok(t) if t.is_file() => 1,
            _ => 0,
        })
        .sum()
}

fn copy_tree(from: &Path, to: &Path, tick: &mut impl FnMut()) -> Result<(), String> {
    fs::create_dir_all(to).map_err(|e| format!("The copy couldn’t start: {e}"))?;
    for entry in fs::read_dir(from).map_err(|e| format!("The folder couldn’t be read: {e}"))?.flatten() {
        let name = entry.file_name().to_string_lossy().into_owned();
        let Ok(kind) = entry.file_type() else { continue };
        if kind.is_symlink() || junk(&name) {
            continue;
        }
        let target = to.join(&name);
        if kind.is_dir() {
            copy_tree(&entry.path(), &target, tick)?;
        } else {
            fs::copy(entry.path(), &target).map_err(|e| format!("“{name}” couldn’t be copied: {e}"))?;
            tick();
        }
    }
    Ok(())
}

fn set_property(file: &Path, key: &str, value: &str) -> Result<(), String> {
    let text = fs::read_to_string(file).unwrap_or_default();
    let line = format!("{key}={value}");
    let mut found = false;
    let mut lines: Vec<String> = text
        .lines()
        .map(|l| {
            if l.trim_start().starts_with(&format!("{key}=")) {
                found = true;
                line.clone()
            } else {
                l.to_string()
            }
        })
        .collect();
    if !found {
        lines.push(line);
    }
    fs::write(file, lines.join("\n") + "\n").map_err(|e| format!("Couldn’t write server.properties: {e}"))
}

pub async fn run(app: &Host, request: ImportRequest) -> Result<(), String> {
    let id = request.meta.id.clone();
    if !paths::valid_id(&id) {
        return Err("That server id isn’t valid.".into());
    }
    let target = paths::server_dir(&id);
    if target.exists() {
        return Err("A server with this id already exists.".into());
    }
    let root = std::path::PathBuf::from(&request.root);
    if !root.is_dir() {
        return Err("The server folder can’t be found any more.".into());
    }
    if !request.token.is_empty() && !root.starts_with(staging(&request.token)) {
        return Err("That doesn’t belong to this import.".into());
    }

    let result = place(app, &request, &root, &target).await;
    if result.is_err() {
        let _ = fs::remove_dir_all(&target);
    } else if !request.token.is_empty() {
        let _ = fs::remove_dir_all(staging(&request.token));
    }
    result
}

async fn place(app: &Host, request: &ImportRequest, root: &Path, target: &Path) -> Result<(), String> {
    let meta = &request.meta;
    let steps = 1 + usize::from(meta.java_major.is_some());
    let tell = |n: usize, label: &str, fraction: f64| {
        let _ = app.emit("install://progress", Progress { id: &meta.id, step: n, steps, label, fraction });
    };

    let mut n = 0;
    let mut provided = false;
    if let Some(major) = meta.java_major {
        n += 1;
        let label = format!("Getting Java {major}");
        tell(n, &label, 0.0);
        provided = java::pick(major, false, false, |f| tell(n, &label, f)).await?.provided;
    }

    n += 1;
    let label = "Copying the server’s files";
    tell(n, label, 0.0);
    if let Some(parent) = target.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let copy_to = paths::cache_dir().join(format!("import-copy-{}", meta.id));
    let _ = fs::remove_dir_all(&copy_to);
    let (from, to, app, id) = (root.to_path_buf(), copy_to.clone(), *app, meta.id.clone());
    let copied = crate::rt::spawn_blocking(move || {
        let total = total_files(&from).max(1);
        let (mut done, mut last) = (0u64, 0.0f64);
        let result = copy_tree(&from, &to, &mut || {
            done += 1;
            let fraction = done as f64 / total as f64;
            if fraction - last >= 0.01 || done == total {
                last = fraction;
                let _ = app.emit("install://progress", Progress { id: &id, step: n, steps, label, fraction });
            }
        });
        if result.is_err() {
            let _ = fs::remove_dir_all(&to);
        }
        result
    })
    .await
    .map_err(|e| e.to_string())?;
    copied?;
    fs::rename(&copy_to, target).map_err(|e| {
        let _ = fs::remove_dir_all(&copy_to);
        format!("The server couldn’t be put in place: {e}")
    })?;

    let properties = target.join("server.properties");
    set_property(&properties, "server-port", &meta.port.to_string())?;
    set_property(&properties, "max-players", &meta.max_players.to_string())?;
    if request.accept_eula && meta.edition == "java" {
        fs::write(target.join("eula.txt"), "eula=true\n").map_err(|e| format!("Couldn’t write eula.txt: {e}"))?;
    }

    let mut saved = meta.clone();
    saved.has_icon = target.join("server-icon.png").is_file();
    saved.provided_java = saved.java_major.filter(|_| provided);
    meta::write(&saved)?;
    tell(n, label, 1.0);
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn set_property_replaces_and_appends_and_keeps_the_rest() {
        let file = std::env::temp_dir().join(format!("mineshire-props-{}.properties", std::process::id()));
        fs::write(&file, "#comment\nserver-port=25565\nmotd=Hello\n").unwrap();
        set_property(&file, "server-port", "25570").unwrap();
        set_property(&file, "max-players", "8").unwrap();
        let text = fs::read_to_string(&file).unwrap();
        assert_eq!(text, "#comment\nserver-port=25570\nmotd=Hello\nmax-players=8\n");
        let _ = fs::remove_file(&file);
    }

    #[test]
    fn copy_tree_copies_files_and_counts_them() {
        let base = std::env::temp_dir().join(format!("mineshire-copy-{}", std::process::id()));
        let (from, to) = (base.join("from"), base.join("to"));
        let _ = fs::remove_dir_all(&base);
        fs::create_dir_all(from.join("a")).unwrap();
        fs::write(from.join("a").join("one.txt"), "1").unwrap();
        fs::write(from.join("two.txt"), "2").unwrap();
        fs::write(from.join("Thumbs.db"), "junk").unwrap();
        let mut ticks = 0;
        copy_tree(&from, &to, &mut || ticks += 1).unwrap();
        assert_eq!(ticks, 2);
        assert!(to.join("a").join("one.txt").is_file() && !to.join("Thumbs.db").exists());
        let _ = fs::remove_dir_all(&base);
    }
}
