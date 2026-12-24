use std::fs;
use std::path::Path;

use super::paths;

pub fn get(path: &Path, key: &str) -> Option<String> {
    let text = fs::read_to_string(path).ok()?;
    text.lines().find_map(|line| {
        if line.trim_start().starts_with('#') {
            return None;
        }
        let (name, value) = line.split_once(['=', ':'])?;
        (name.trim() == key).then(|| value.trim().to_string())
    })
}

pub fn set(path: &Path, changes: &[(&str, &str)]) -> Result<(), String> {
    let text = if fs::symlink_metadata(path).is_ok() {
        String::from_utf8(paths::read_own(path)?).unwrap_or_default()
    } else {
        String::new()
    };
    let mut found = vec![false; changes.len()];
    let mut out: Vec<String> = Vec::new();
    for line in text.lines() {
        let mut replaced = false;
        if !line.trim_start().starts_with('#') {
            if let Some((key, _)) = line.split_once(['=', ':']) {
                for (index, (want, value)) in changes.iter().enumerate() {
                    if !found[index] && key.trim() == *want {
                        out.push(format!("{want}={value}"));
                        found[index] = true;
                        replaced = true;
                        break;
                    }
                }
            }
        }
        if !replaced {
            out.push(line.to_string());
        }
    }
    for (index, (key, value)) in changes.iter().enumerate() {
        if !found[index] {
            out.push(format!("{key}={value}"));
        }
    }
    let mut text = out.join("\n");
    text.push('\n');
    paths::replace_file(path, text.as_bytes()).map_err(|e| format!("The settings file couldn’t be written: {e}"))
}
