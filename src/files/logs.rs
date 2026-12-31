use serde::Serialize;
use std::fs;
use std::path::PathBuf;
use std::time::UNIX_EPOCH;

use super::resolve;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct LogFile {
    pub path: String,
    pub name: String,
    pub size: u64,
    pub modified: u64,
    pub kind: &'static str,
}

pub fn list_logs(id: &str) -> Result<Vec<LogFile>, String> {
    let mut out = Vec::new();
    for (folder, kind, keep) in [("logs", "log", [".log", ".log.gz"]), ("crash-reports", "crash", [".txt", ".txt"])] {
        let Ok(entries) = fs::read_dir(resolve(id, folder)?) else {
            continue;
        };
        for e in entries.flatten() {
            let name = e.file_name().to_string_lossy().into_owned();
            let Ok(meta) = e.metadata() else { continue };
            if meta.is_dir() || !keep.iter().any(|ext| name.ends_with(ext)) {
                continue;
            }
            out.push(LogFile {
                path: format!("{folder}/{name}"),
                name,
                size: meta.len(),
                modified: meta
                    .modified()
                    .ok()
                    .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
                    .map_or(0, |d| d.as_millis() as u64),
                kind,
            });
        }
    }
    out.sort_by_key(|a| std::cmp::Reverse(a.modified));
    Ok(out)
}

const MAX_LOG_BYTES: u64 = 12 * 1024 * 1024;

pub fn read_log(id: &str, relative: &str) -> Result<Vec<String>, String> {
    use std::io::Read;
    if !(relative.starts_with("logs/") || relative.starts_with("crash-reports/")) {
        return Err("Only logs and crash reports can be opened here.".into());
    }
    let path = resolve(id, relative)?;
    let file = path.canonicalize().and_then(|real| crate::paths::open_own(&real)).map_err(|_| "That log doesn’t exist any more.".to_string())?;
    let mut bytes = Vec::new();
    if relative.ends_with(".gz") {
        flate2::read::GzDecoder::new(file)
            .take(MAX_LOG_BYTES)
            .read_to_end(&mut bytes)
            .map_err(|e| format!("Couldn’t unpack the log: {e}"))?;
    } else {
        file.take(MAX_LOG_BYTES).read_to_end(&mut bytes).map_err(|e| e.to_string())?;
    }
    let lines = String::from_utf8_lossy(&bytes).lines().map(str::to_string).collect();
    Ok(if relative.starts_with("logs/") { crate::tps::without_answers(lines) } else { lines })
}

fn log_path(id: &str, relative: &str) -> Result<PathBuf, String> {
    if !(relative.starts_with("logs/") || relative.starts_with("crash-reports/")) {
        return Err("Only logs and crash reports can be deleted here.".into());
    }
    resolve(id, relative)
}

pub fn delete_log(id: &str, relative: &str) -> Result<(), String> {
    let path = log_path(id, relative)?;
    fs::remove_file(path).map_err(|e| {
        if relative == "logs/latest.log" {
            "The server is using this log right now. Stop the server first.".to_string()
        } else {
            format!("Couldn’t delete it: {e}")
        }
    })
}

pub fn clear_logs(id: &str, with_crashes: bool) -> Result<usize, String> {
    let mut removed = 0;
    for file in list_logs(id)? {
        let keep = file.name == "latest.log" || (file.kind == "crash" && !with_crashes);
        if keep {
            continue;
        }
        if fs::remove_file(log_path(id, &file.path)?).is_ok() {
            removed += 1;
        }
    }
    Ok(removed)
}
