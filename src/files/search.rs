use serde::Serialize;
use std::fs;

use super::{resolve, MAX_TEXT_BYTES};

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct SearchHit {
    pub path: String,
    pub name: String,
    pub is_dir: bool,
    pub line: Option<usize>,
    pub snippet: Option<String>,
}

const SKIP_DIRS: [&str; 5] = ["libraries", "cache", "versions", ".paper-remapped", ".git"];
const NOT_TEXT: [&str; 20] = [
    "jar", "zip", "png", "jpg", "jpeg", "gif", "webp", "dat", "dat_old", "mca", "mcr", "nbt", "gz", "lock", "so",
    "dll", "exe", "bin", "ogg", "mp3",
];
const MAX_HITS: usize = 200;
const MAX_PER_FILE: usize = 3;
const MAX_SECONDS: u64 = 6;

fn snippet(line: &str, at: usize, len: usize) -> String {
    let start = line[..at].char_indices().rev().nth(50).map_or(0, |(i, _)| i);
    let end = line[at + len..].char_indices().nth(90).map_or(line.len(), |(i, _)| at + len + i);
    format!("{}{}{}", if start > 0 { "…" } else { "" }, line[start..end].trim(), if end < line.len() { "…" } else { "" })
}

pub fn search(id: &str, query: &str) -> Result<Vec<SearchHit>, String> {
    let needle = query.trim().to_lowercase();
    if needle.chars().count() < 2 {
        return Ok(Vec::new());
    }
    let base = resolve(id, "")?;
    let started = std::time::Instant::now();
    let mut names: Vec<SearchHit> = Vec::new();
    let mut inside: Vec<SearchHit> = Vec::new();
    let mut stack = vec![base.clone()];

    'walk: while let Some(dir) = stack.pop() {
        let Ok(entries) = fs::read_dir(&dir) else { continue };
        for entry in entries.flatten() {
            if names.len() + inside.len() >= MAX_HITS || started.elapsed().as_secs() >= MAX_SECONDS {
                break 'walk;
            }
            let path = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let Ok(meta) = entry.metadata() else { continue };
            let relative = path.strip_prefix(&base).map_or(name.clone(), |p| p.to_string_lossy().replace('\\', "/"));
            let is_dir = meta.is_dir();

            if !is_dir && super::is_own_file(&relative) {
                continue;
            }
            if name.to_lowercase().contains(&needle) {
                names.push(SearchHit { path: relative.clone(), name: name.clone(), is_dir, line: None, snippet: None });
            }
            if is_dir {
                if !SKIP_DIRS.contains(&name.as_str()) && !path.join("level.dat").is_file() {
                    stack.push(path);
                }
                continue;
            }
            let ext = name.rsplit_once('.').map_or(String::new(), |(_, e)| e.to_lowercase());
            if !meta.is_file() || NOT_TEXT.contains(&ext.as_str()) || meta.len() > MAX_TEXT_BYTES || meta.len() == 0 {
                continue;
            }
            let Ok(bytes) = crate::paths::read_up_to(&path, MAX_TEXT_BYTES) else { continue };
            if bytes[..bytes.len().min(4096)].contains(&0) {
                continue;
            }
            let text = String::from_utf8_lossy(&bytes);
            let mut found = 0;
            for (number, line) in text.lines().enumerate() {
                let lower = line.to_lowercase();
                if lower.len() != line.len() {
                    continue;
                }
                if let Some(at) = lower.find(&needle) {
                    if !line.is_char_boundary(at) || !line.is_char_boundary(at + needle.len()) {
                        continue;
                    }
                    inside.push(SearchHit {
                        path: relative.clone(),
                        name: name.clone(),
                        is_dir: false,
                        line: Some(number + 1),
                        snippet: Some(snippet(line, at, needle.len())),
                    });
                    found += 1;
                    if found >= MAX_PER_FILE {
                        break;
                    }
                }
            }
        }
    }
    names.sort_by(|a, b| b.is_dir.cmp(&a.is_dir).then(a.path.to_lowercase().cmp(&b.path.to_lowercase())));
    names.extend(inside);
    Ok(names)
}
