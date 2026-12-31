use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::Write;
use std::sync::{LazyLock, Mutex};

use super::{dir, prune, run_name, STAMP};
use crate::meta::ServerMeta;

static OPEN: LazyLock<Mutex<HashMap<String, (String, File)>>> = LazyLock::new(|| Mutex::new(HashMap::new()));

fn stamp() -> String {
    chrono::Local::now().format(STAMP).to_string()
}

fn clean(text: &str) -> String {
    text.chars().map(|c| if c.is_control() { ' ' } else { c }).collect::<String>().trim().chars().take(120).collect()
}

fn write(id: &str, line: &str) {
    let mut open = OPEN.lock().unwrap_or_else(|p| p.into_inner());
    if let Some((_, file)) = open.get_mut(id) {
        let _ = writeln!(file, "[{}] {line}", stamp());
    }
}

pub fn begin(meta: &ServerMeta) {
    let folder = dir(&meta.id);
    if fs::create_dir_all(&folder).is_err() {
        return;
    }
    prune(&meta.id, meta.performance_keep);
    let name = run_name(&folder, &chrono::Local::now().format("%Y-%m-%d").to_string());
    let Ok(mut file) = OpenOptions::new().create_new(true).append(true).open(folder.join(&name)) else { return };
    let limit = (meta.memory_gb * 1024.0).round() as u64;
    let _ = writeln!(file, "# Mineshire performance log");
    let _ = writeln!(file, "# server {}", clean(&meta.name));
    let _ = writeln!(file, "# software {} {}", clean(&meta.provider_name), clean(&meta.version));
    let _ = writeln!(file, "# memory-limit {limit} MB");
    let _ = writeln!(file, "[{}] start", stamp());
    OPEN.lock().unwrap_or_else(|p| p.into_inner()).insert(meta.id.clone(), (name, file));
}

pub fn note(id: &str, kind: &str, detail: &str) {
    let detail = clean(detail);
    if detail.is_empty() {
        write(id, kind);
    } else {
        write(id, &format!("{kind} {detail}"));
    }
}

pub fn usage(id: &str, cpu: f32, memory_bytes: u64, players: usize, tps: Option<f32>) {
    let tps = tps.map_or(String::new(), |tps| format!(" tps={tps:.1}"));
    write(id, &format!("usage cpu={cpu:.1} memory={} players={players}{tps}", memory_bytes / (1024 * 1024)));
}

pub fn end(id: &str, crashed: bool) {
    write(id, if crashed { "crash" } else { "stop" });
    OPEN.lock().unwrap_or_else(|p| p.into_inner()).remove(id);
}

pub fn current(id: &str) -> Option<String> {
    OPEN.lock().unwrap_or_else(|p| p.into_inner()).get(id).map(|(name, _)| name.clone())
}
