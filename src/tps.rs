use regex::Regex;
use std::sync::LazyLock;
use std::time::{Duration, Instant};

use crate::meta::ServerMeta;

const FIRST: Duration = Duration::from_secs(4);
const BUSY: Duration = Duration::from_secs(10);
const EMPTY: Duration = Duration::from_secs(60);
const LOST: Duration = Duration::from_secs(60);
const FRESH: Duration = Duration::from_secs(75);
const TAIL: Duration = Duration::from_secs(2);
const MAX_MISSES: u8 = 2;

static ANSI: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"\x1b\[[0-9;]*[A-Za-z]").unwrap());
static PREFIX: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^\[[^\]]*\](?: \[[^\]]*\])*: (?:System chat: )?").unwrap());
static BUKKIT: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^TPS from last [^:]+: \*?(\d+(?:[.,]\d+)?)").unwrap());
static FORGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Overall: Mean tick time: [\d.,]+ ms\. Mean TPS: (\d+(?:[.,]\d+)?)").unwrap());
static FORGE_WORLD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Dim \S+ \(.*\): Mean tick time: ").unwrap());
static TARGET: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Target tick rate: (\d+(?:[.,]\d+)?) per second").unwrap());
static AVERAGE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^Average time per tick: (\d+(?:[.,]\d+)?)ms").unwrap());
static REGION: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"^ - Lowest Region TPS: (\d+(?:[.,]\d+)?)").unwrap());

#[derive(Clone, Copy, PartialEq, Debug)]
enum Line {
    Other,
    Part,
    Reading(f32),
}

struct Reader {
    report: bool,
    target: f32,
}

impl Default for Reader {
    fn default() -> Self {
        Reader { report: false, target: 20.0 }
    }
}

fn number(pattern: &Regex, text: &str) -> Option<f32> {
    pattern.captures(text)?[1].replace(',', ".").parse().ok()
}

impl Reader {
    fn read(&mut self, raw: &str) -> Line {
        let line = ANSI.replace_all(raw, "");
        let prefix = PREFIX.find(&line).map_or(0, |m| m.end());
        let text = &line[prefix..];
        if prefix > 0 {
            self.report = text == "Server Health Report";
        }
        if self.report {
            return number(&REGION, text).map_or(Line::Part, Line::Reading);
        }
        if let Some(tps) = number(&BUKKIT, text).or_else(|| number(&FORGE, text)) {
            return Line::Reading(tps);
        }
        if let Some(target) = number(&TARGET, text) {
            self.target = target;
            return Line::Part;
        }
        if let Some(average) = number(&AVERAGE, text) {
            return Line::Reading(if average > 0.0 { (1000.0 / average).min(self.target) } else { self.target });
        }
        let part = FORGE_WORLD.is_match(text)
            || text.starts_with("Percentiles: P50: ")
            || text.starts_with("Current Memory Usage: ")
            || matches!(
                text,
                "The game is running normally" | "The game is running, but can't keep up with the target tick rate" | "The game is frozen" | "The game is sprinting"
            );
        if part { Line::Part } else { Line::Other }
    }
}

pub fn without_answers(lines: Vec<String>) -> Vec<String> {
    let mut reader = Reader::default();
    lines.into_iter().filter(|line| reader.read(line) == Line::Other).collect()
}

fn since_1_20_3(version: &str) -> bool {
    let mut parts = version.split(['.', '-']).map(|p| p.parse::<u32>());
    match (parts.next(), parts.next(), parts.next()) {
        (Some(Ok(1)), Some(Ok(minor)), patch) => (minor, patch.and_then(Result::ok).unwrap_or(0)) >= (20, 3),
        (Some(Ok(major)), ..) => major > 1,
        _ => false,
    }
}

fn question(meta: &ServerMeta) -> Option<&'static str> {
    if meta.edition != "java" {
        return None;
    }
    match meta.provider.as_str() {
        "paper" | "purpur" | "leaf" | "folia" | "spigot" => Some("tps"),
        _ if since_1_20_3(&meta.version) => Some("tick query"),
        "forge" => Some("forge tps"),
        _ => None,
    }
}

#[derive(Default)]
pub struct Meter {
    question: Option<&'static str>,
    reader: Reader,
    next: Option<Instant>,
    asked: Option<Instant>,
    answered: Option<Instant>,
    value: Option<f32>,
    misses: u8,
}

impl Meter {
    pub fn begin(meta: &ServerMeta) -> Self {
        Meter { question: question(meta), ..Meter::default() }
    }

    #[cfg(test)]
    fn measures(&self) -> bool {
        self.question.is_some()
    }

    pub fn value(&self, now: Instant) -> Option<f32> {
        self.value.filter(|_| self.answered.is_some_and(|at| now - at < FRESH))
    }

    pub fn due(&mut self, now: Instant, empty: bool) -> Option<&'static str> {
        let question = self.question?;
        if let Some(asked) = self.asked {
            if now - asked < LOST {
                return None;
            }
            self.asked = None;
            self.misses += 1;
            if self.misses >= MAX_MISSES && self.value.is_none() {
                self.question = None;
                return None;
            }
        }
        let wait = if empty { EMPTY } else { BUSY };
        let next = match self.answered {
            Some(at) => at + wait,
            None => *self.next.get_or_insert(now + FIRST),
        };
        if now < next {
            return None;
        }
        self.asked = Some(now);
        self.reader = Reader::default();
        Some(question)
    }

    pub fn unasked(&mut self) {
        *self = Meter::default();
    }

    pub fn takes(&mut self, line: &str, now: Instant) -> bool {
        let tail = self.asked.is_none() && self.answered.is_some_and(|at| now - at < TAIL);
        if self.asked.is_none() && !tail {
            return false;
        }
        match self.reader.read(line) {
            Line::Other => false,
            Line::Part => true,
            Line::Reading(_) if tail => false,
            Line::Reading(tps) => {
                self.value = Some(tps);
                self.answered = Some(now);
                self.asked = None;
                self.misses = 0;
                true
            }
        }
    }
}

#[cfg(test)]
#[path = "tps_tests.rs"]
mod tests;
