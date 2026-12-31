use serde::Serialize;
use std::fs::File;
use std::io::{BufRead, BufReader};

use super::{path_of, slow, STAMP};

const MAX_POINTS: usize = 720;
const MAX_EVENTS: usize = 500;

#[derive(Serialize, Clone, Copy, Default)]
#[serde(rename_all = "camelCase")]
pub struct Sample {
    pub at: u64,
    pub cpu: f32,
    pub memory_mb: u64,
    pub players: u32,
    pub tps: Option<f32>,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Event {
    pub at: u64,
    pub kind: String,
    pub detail: String,
}

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct Session {
    pub name: String,
    pub joined: u64,
    pub left: Option<u64>,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Run {
    pub server: String,
    pub software: String,
    pub memory_limit_mb: u64,
    pub started: u64,
    pub ended: Option<u64>,
    pub crashed: bool,
    pub samples: Vec<Sample>,
    pub events: Vec<Event>,
    pub sessions: Vec<Session>,
    pub peak_cpu: f32,
    pub peak_cpu_at: u64,
    pub average_cpu: f32,
    pub peak_memory_mb: u64,
    pub peak_memory_at: u64,
    pub average_memory_mb: u64,
    pub peak_players: u32,
    pub peak_players_at: u64,
    pub joins: u32,
    pub average_tps: Option<f32>,
    pub lowest_tps: Option<f32>,
    pub lowest_tps_at: u64,
    pub slow_ms: u64,
}

pub(super) fn time_of(stamp: &str) -> Option<u64> {
    let naive = chrono::NaiveDateTime::parse_from_str(stamp, STAMP).ok()?;
    let local = naive.and_local_timezone(chrono::Local).earliest()?;
    u64::try_from(local.timestamp_millis()).ok()
}

pub(super) fn sample_of(at: u64, rest: &str) -> Option<Sample> {
    let mut sample = Sample { at, ..Sample::default() };
    for pair in rest.split_whitespace() {
        let (key, value) = pair.split_once('=')?;
        match key {
            "cpu" => sample.cpu = value.parse().ok()?,
            "memory" => sample.memory_mb = value.parse().ok()?,
            "players" => sample.players = value.parse().ok()?,
            "tps" => sample.tps = value.parse().ok(),
            _ => {}
        }
    }
    Some(sample)
}

fn thin(samples: Vec<Sample>) -> Vec<Sample> {
    if samples.len() <= MAX_POINTS {
        return samples;
    }
    let size = samples.len().div_ceil(MAX_POINTS);
    samples
        .chunks(size)
        .map(|group| Sample {
            at: group[0].at,
            cpu: group.iter().map(|s| s.cpu).sum::<f32>() / group.len() as f32,
            memory_mb: group.iter().map(|s| s.memory_mb).max().unwrap_or(0),
            players: group.iter().map(|s| s.players).max().unwrap_or(0),
            tps: group.iter().filter_map(|s| s.tps).reduce(f32::min),
        })
        .collect()
}

pub fn parse(text: impl Iterator<Item = String>) -> Run {
    let mut run = Run::default();
    let mut samples = Vec::new();
    let mut cpu_total = 0.0;
    let mut memory_total = 0u64;
    for line in text {
        if let Some(header) = line.strip_prefix("# ") {
            if let Some(name) = header.strip_prefix("server ") {
                run.server = name.to_string();
            } else if let Some(software) = header.strip_prefix("software ") {
                run.software = software.to_string();
            } else if let Some(limit) = header.strip_prefix("memory-limit ") {
                run.memory_limit_mb = limit.trim_end_matches(" MB").parse().unwrap_or(0);
            }
            continue;
        }
        let Some((stamp, rest)) = line.strip_prefix('[').and_then(|l| l.split_once("] ")) else { continue };
        let Some(at) = time_of(stamp) else { continue };
        let (kind, detail) = rest.split_once(' ').unwrap_or((rest, ""));
        match kind {
            "usage" => {
                if let Some(sample) = sample_of(at, detail) {
                    cpu_total += sample.cpu;
                    memory_total += sample.memory_mb;
                    if sample.cpu > run.peak_cpu || run.peak_cpu_at == 0 {
                        run.peak_cpu = sample.cpu;
                        run.peak_cpu_at = at;
                    }
                    if sample.memory_mb > run.peak_memory_mb || run.peak_memory_at == 0 {
                        run.peak_memory_mb = sample.memory_mb;
                        run.peak_memory_at = at;
                    }
                    if sample.players > run.peak_players || run.peak_players_at == 0 {
                        run.peak_players = sample.players;
                        run.peak_players_at = at;
                    }
                    samples.push(sample);
                }
                continue;
            }
            "start" => run.started = at,
            "stop" | "crash" => {
                run.ended = Some(at);
                run.crashed = kind == "crash";
            }
            "join" => {
                run.joins += 1;
                if !run.sessions.iter().any(|s| s.name == detail && s.left.is_none()) {
                    run.sessions.push(Session { name: detail.to_string(), joined: at, left: None });
                }
            }
            "leave" => {
                if let Some(open) = run.sessions.iter_mut().rev().find(|s| s.name == detail && s.left.is_none()) {
                    open.left = Some(at);
                }
            }
            _ => {}
        }
        if run.events.len() < MAX_EVENTS {
            run.events.push(Event { at, kind: kind.to_string(), detail: detail.to_string() });
        }
    }
    if !samples.is_empty() {
        run.average_cpu = cpu_total / samples.len() as f32;
        run.average_memory_mb = memory_total / samples.len() as u64;
    }
    if run.started == 0 {
        run.started = samples.first().map_or(0, |s| s.at);
    }
    if let Some(end) = run.ended {
        for open in run.sessions.iter_mut().filter(|s| s.left.is_none()) {
            open.left = Some(end);
        }
    }
    slow::add(&mut run, &samples);
    run.samples = thin(samples);
    run
}

pub fn read(id: &str, name: &str) -> Result<Run, String> {
    let file = File::open(path_of(id, name)?).map_err(|_| "That performance log doesn’t exist any more.".to_string())?;
    Ok(parse(BufReader::new(file).lines().map_while(Result::ok)))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> impl Iterator<Item = String> + '_ {
        text.lines().map(str::to_string)
    }

    #[test]
    fn a_run_is_read_back_with_its_samples_events_and_peaks() {
        let run = parse(lines(
            "# Mineshire performance log\n# server Survival\n# software Paper 1.21.4\n# memory-limit 4096 MB\n\
             [2026-12-18 20:00:00] start\n\
             [2026-12-18 20:00:10] usage cpu=10.0 memory=900 players=0\n\
             [2026-12-18 20:00:30] ready\n\
             [2026-12-18 20:01:00] join Steve\n\
             [2026-12-18 20:01:10] usage cpu=30.0 memory=1500 players=1\n\
             [2026-12-18 20:02:00] crash\n\
             a broken line\n",
        ));
        assert_eq!(run.server, "Survival");
        assert_eq!(run.software, "Paper 1.21.4");
        assert_eq!(run.memory_limit_mb, 4096);
        assert_eq!(run.samples.len(), 2);
        assert_eq!(run.peak_memory_mb, 1500);
        assert_eq!(run.peak_players, 1);
        assert_eq!(run.joins, 1);
        assert!((run.average_cpu - 20.0).abs() < 0.01);
        assert_eq!(run.average_memory_mb, 1200);
        assert_eq!(run.peak_memory_at - run.started, 70_000);
        assert_eq!(run.peak_cpu_at, run.peak_memory_at);
        assert!(run.crashed);
        assert_eq!(run.ended.unwrap() - run.started, 120_000);
        let kinds: Vec<&str> = run.events.iter().map(|e| e.kind.as_str()).collect();
        assert_eq!(kinds, ["start", "ready", "join", "crash"]);
        assert_eq!(run.events[2].detail, "Steve");
        assert_eq!(run.sessions.len(), 1);
        assert_eq!(run.sessions[0].left.unwrap() - run.sessions[0].joined, 60_000);
    }

    #[test]
    fn sessions_close_on_leave_and_stay_open_while_running() {
        let run = parse(lines(
            "[2026-12-18 20:00:00] start\n\
             [2026-12-18 20:01:00] join Steve\n\
             [2026-12-18 20:02:00] join Alex\n\
             [2026-12-18 20:05:00] leave Steve\n\
             [2026-12-18 20:06:00] join Steve\n",
        ));
        let mine: Vec<(&str, bool)> = run.sessions.iter().map(|s| (s.name.as_str(), s.left.is_some())).collect();
        assert_eq!(mine, [("Steve", true), ("Alex", false), ("Steve", false)]);
        assert_eq!(run.sessions[0].left.unwrap() - run.sessions[0].joined, 240_000);
    }

    #[test]
    fn a_run_without_an_end_is_still_open() {
        let run = parse(lines("[2026-12-18 20:00:00] start\n[2026-12-18 20:00:10] usage cpu=1.0 memory=10 players=0\n"));
        assert!(run.ended.is_none());
        assert!(!run.crashed);
    }

    #[test]
    fn a_long_run_is_thinned_without_losing_its_peaks() {
        let mut text = String::new();
        for i in 0..5000u32 {
            let memory = if i == 4321 { 9000 } else { 1000 };
            text.push_str(&format!("[2026-12-18 {:02}:{:02}:{:02}] usage cpu=5.0 memory={memory} players=0\n", (i / 3600) % 24, (i / 60) % 60, i % 60));
        }
        let run = parse(lines(&text));
        assert!(run.samples.len() <= MAX_POINTS);
        assert_eq!(run.samples.iter().map(|s| s.memory_mb).max(), Some(9000));
        assert_eq!(run.peak_memory_mb, 9000);
    }
}
