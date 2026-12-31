use serde::Serialize;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{Duration, SystemTime};

use crate::{meta, paths};

mod busy;
mod read;
mod slow;
pub mod record;

pub use busy::{busy, Busy};
pub use read::{read, Run};

const PREFIX: &str = "mineshire-performance-";
const STAMP: &str = "%Y-%m-%d %H:%M:%S";
pub const KEEP_DEFAULT: u32 = 7;
const KEEP_CHOICES: [u32; 4] = [7, 30, 90, 0];

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct RunFile {
    pub name: String,
    pub date: String,
    pub number: u32,
    pub size: u64,
    pub live: bool,
    pub crashed: bool,
    pub started: Option<u64>,
    pub ended: Option<u64>,
}

pub fn dir(id: &str) -> PathBuf {
    paths::root().join("performance").join(id)
}

fn parts(name: &str) -> Option<(String, u32)> {
    let rest = name.strip_prefix(PREFIX)?.strip_suffix(".log")?;
    let (date, number) = rest.rsplit_once('-')?;
    let valid = date.len() == 10 && chrono::NaiveDate::parse_from_str(date, "%Y-%m-%d").is_ok();
    valid.then_some(()).and(number.parse().ok().filter(|n| *n > 0).map(|n| (date.to_string(), n)))
}

fn run_name(folder: &Path, date: &str) -> String {
    let used = fs::read_dir(folder)
        .map(|entries| {
            entries
                .flatten()
                .filter_map(|e| parts(&e.file_name().to_string_lossy()))
                .filter(|(d, _)| d == date)
                .map(|(_, n)| n)
                .max()
                .unwrap_or(0)
        })
        .unwrap_or(0);
    format!("{PREFIX}{date}-{}.log", used + 1)
}

pub fn list(id: &str) -> Result<Vec<RunFile>, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    let live = record::current(id);
    let Ok(entries) = fs::read_dir(dir(id)) else { return Ok(vec![]) };
    let mut runs: Vec<RunFile> = entries
        .flatten()
        .filter_map(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            let (date, number) = parts(&name)?;
            let size = e.metadata().ok().filter(|m| m.is_file())?.len();
            let (started, ended, crashed) = span_of(&e.path());
            Some(RunFile { live: live.as_deref() == Some(name.as_str()), crashed, started, ended, name, date, number, size })
        })
        .collect();
    runs.sort_by(|a, b| b.date.cmp(&a.date).then(b.number.cmp(&a.number)));
    Ok(runs)
}

fn stamp_of(line: &str) -> Option<u64> {
    let stamp = line.strip_prefix('[')?.split_once(']')?.0;
    read::time_of(stamp)
}

fn span_of(path: &Path) -> (Option<u64>, Option<u64>, bool) {
    use std::io::{BufRead, BufReader, Read, Seek, SeekFrom};
    let Ok(file) = fs::File::open(path) else { return (None, None, false) };
    let mut reader = BufReader::new(file);
    let started = reader.by_ref().lines().take(8).map_while(Result::ok).find(|l| l.starts_with('[')).and_then(|l| stamp_of(&l));
    let mut file = reader.into_inner();
    if file.seek(SeekFrom::End(-160)).is_err() {
        let _ = file.seek(SeekFrom::Start(0));
    }
    let mut bytes = Vec::new();
    let _ = file.read_to_end(&mut bytes);
    let tail = String::from_utf8_lossy(&bytes);
    let last = tail.trim_end().rsplit('\n').next().unwrap_or("");
    let ended = (last.ends_with("] crash") || last.ends_with("] stop")).then(|| stamp_of(last)).flatten();
    (started, ended, last.ends_with("] crash"))
}

pub fn path_of(id: &str, name: &str) -> Result<PathBuf, String> {
    if !paths::valid_id(id) {
        return Err("Unknown server.".into());
    }
    if parts(name).is_none() {
        return Err("That performance log doesn’t exist.".into());
    }
    Ok(dir(id).join(name))
}

pub fn prune(id: &str, keep: Option<u32>) -> usize {
    let days = keep.unwrap_or(KEEP_DEFAULT);
    if days == 0 {
        return 0;
    }
    let live = record::current(id);
    let cutoff = SystemTime::now() - Duration::from_secs(u64::from(days) * 86_400);
    let Ok(entries) = fs::read_dir(dir(id)) else { return 0 };
    entries
        .flatten()
        .filter(|e| {
            let name = e.file_name().to_string_lossy().into_owned();
            parts(&name).is_some()
                && live.as_deref() != Some(name.as_str())
                && e.metadata().and_then(|m| m.modified()).is_ok_and(|t| t < cutoff)
        })
        .filter(|e| fs::remove_file(e.path()).is_ok())
        .count()
}

pub fn keep(id: &str) -> Result<u32, String> {
    Ok(meta::read(id)?.performance_keep.unwrap_or(KEEP_DEFAULT))
}

pub fn set_keep(id: &str, days: u32) -> Result<u32, String> {
    if !KEEP_CHOICES.contains(&days) {
        return Err("Keep performance logs for 7, 30 or 90 days, or for ever.".into());
    }
    let turn = meta::turn();
    let mut server = meta::read(id)?;
    server.performance_keep = Some(days);
    meta::write(&server)?;
    drop(turn);
    prune(id, Some(days));
    Ok(days)
}

pub fn forget(id: &str) {
    if paths::valid_id(id) {
        let _ = fs::remove_dir_all(dir(id));
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_mineshire_performance_logs_are_read_as_runs() {
        assert_eq!(parts("mineshire-performance-2026-12-18-2.log"), Some(("2026-12-18".into(), 2)));
        for name in [
            "latest.log",
            "mineshire-performance-2026-12-18.log",
            "mineshire-performance-2026-12-18-0.log",
            "mineshire-performance-2026-13-40-1.log",
            "mineshire-performance-../x-1.log",
            "mineshire-performance-2026-12-18-1.log.gz",
        ] {
            assert!(parts(name).is_none(), "{name}");
        }
    }

    #[test]
    fn a_new_run_takes_the_next_number_of_its_day() {
        let folder = std::env::temp_dir().join(format!("mineshire-perf-names-{}", std::process::id()));
        let _ = fs::remove_dir_all(&folder);
        fs::create_dir_all(&folder).unwrap();
        assert_eq!(run_name(&folder, "2026-12-18"), "mineshire-performance-2026-12-18-1.log");
        fs::write(folder.join("mineshire-performance-2026-12-18-1.log"), "").unwrap();
        fs::write(folder.join("mineshire-performance-2026-12-18-2.log"), "").unwrap();
        fs::write(folder.join("mineshire-performance-2026-12-17-5.log"), "").unwrap();
        assert_eq!(run_name(&folder, "2026-12-18"), "mineshire-performance-2026-12-18-3.log");
        assert_eq!(run_name(&folder, "2026-12-19"), "mineshire-performance-2026-12-19-1.log");
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_recorded_run_is_listed_and_read_back() {
        let id = format!("perf-test-{:x}", std::process::id());
        let server: crate::meta::ServerMeta = serde_json::from_value(serde_json::json!({
            "id": id, "name": "Perf test", "provider": "paper", "providerName": "Paper", "edition": "java",
            "version": "1.21.4", "createdAt": 0, "port": 25565, "maxPlayers": 20, "memoryGb": 2.0,
            "jvmArgs": [], "launch": { "kind": "java", "args": [] }, "javaMajor": 21, "restartOnCrash": true,
        }))
        .unwrap();
        forget(&id);
        record::begin(&server);
        record::note(&id, "ready", "");
        record::note(&id, "join", "Steve\n[x] crash");
        record::usage(&id, 12.5, 1500 * 1024 * 1024, 1, Some(12.34));
        let open = list(&id).unwrap();
        assert_eq!(open.len(), 1);
        assert!(open[0].live && !open[0].crashed);
        record::end(&id, true);

        let runs = list(&id).unwrap();
        assert!(!runs[0].live && runs[0].crashed);
        assert!(runs[0].started.is_some() && runs[0].ended >= runs[0].started);
        let run = read(&id, &runs[0].name).unwrap();
        assert_eq!(run.server, "Perf test");
        assert_eq!(run.memory_limit_mb, 2048);
        assert_eq!(run.peak_memory_mb, 1500);
        assert_eq!(run.joins, 1);
        assert_eq!(run.lowest_tps, Some(12.3));
        assert!(run.crashed);
        assert_eq!(run.events.iter().find(|e| e.kind == "join").unwrap().detail, "Steve [x] crash");
        forget(&id);
        assert!(list(&id).unwrap().is_empty());
    }

    #[test]
    fn a_short_finished_run_still_has_its_start_and_end() {
        let folder = std::env::temp_dir().join(format!("perf-span-{:x}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("mineshire-performance-2026-12-18-1.log");
        fs::write(&file, "# s\n[2026-12-18 20:00:00] start\n[2026-12-18 20:05:00] crash\n").unwrap();
        let (started, ended, crashed) = span_of(&file);
        assert_eq!(ended.unwrap() - started.unwrap(), 300_000);
        assert!(crashed);
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_tail_cut_inside_a_letter_still_finds_the_end() {
        let folder = std::env::temp_dir().join(format!("perf-utf8-{:x}", std::process::id()));
        fs::create_dir_all(&folder).unwrap();
        let file = folder.join("mineshire-performance-2026-12-18-1.log");
        for offset in 0..4 {
            let text = format!("# s\n[2026-12-18 20:00:00] start\n[2026-12-18 20:04:00] world-backup {}{}\n[2026-12-18 20:05:00] stop\n", "ü".repeat(100), "x".repeat(offset));
            fs::write(&file, text).unwrap();
            let (started, ended, crashed) = span_of(&file);
            assert_eq!(ended.unwrap() - started.unwrap(), 300_000, "offset {offset}");
            assert!(!crashed);
        }
        let _ = fs::remove_dir_all(&folder);
    }

    #[test]
    fn a_path_outside_the_logs_is_refused() {
        assert!(path_of("srv-1", "../server.json").is_err());
        assert!(path_of("srv-1", "mineshire-performance-2026-12-18-1.log").is_ok());
        assert!(path_of("../srv", "mineshire-performance-2026-12-18-1.log").is_err());
    }
}
