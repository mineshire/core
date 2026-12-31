use super::*;

fn meta(provider: &str, version: &str, edition: &str) -> ServerMeta {
    serde_json::from_value(serde_json::json!({
        "id": "tps-test", "name": "T", "provider": provider, "providerName": provider, "edition": edition,
        "version": version, "createdAt": 0, "port": 25565, "maxPlayers": 20, "memoryGb": 2.0,
        "jvmArgs": [], "launch": { "kind": "java", "args": [] }, "javaMajor": 21, "restartOnCrash": true,
    }))
    .unwrap()
}

fn answer(lines: &[&str]) -> (Vec<Line>, Option<f32>) {
    let mut reader = Reader::default();
    let read: Vec<Line> = lines.iter().map(|l| reader.read(l)).collect();
    let tps = read.iter().find_map(|l| if let Line::Reading(tps) = l { Some(*tps) } else { None });
    (read, tps)
}

const PAPER: &str = "[16:16:56 INFO]: \x1b[38;2;255;170;0mTPS from last 1m, 5m, 15m: \x1b[0m\x1b[38;2;85;255;85m19.9\x1b[0m, \x1b[38;2;85;255;85m19.8\x1b[0m, \x1b[38;2;85;255;85m19.7\x1b[0m";
const VANILLA: [&str; 4] = [
    "[16:16:30] [Server thread/INFO]: System chat: The game is running, but can't keep up with the target tick rate",
    "[16:16:30] [Server thread/INFO]: System chat: Target tick rate: 20.0 per second.",
    "Average time per tick: 80.0ms (Target: 50.0ms)",
    "[16:16:30] [Server thread/INFO]: System chat: Percentiles: P50: 0.7ms P95: 4.0ms P99: 14.2ms. Sample: 100",
];
const FORGE_ANSWER: [&str; 2] = [
    "\x1b[m\x1b[32m[16:16:53] [Server thread/INFO] [minecraft/MinecraftServer]: Dim minecraft:overworld (minecraft:overworld): Mean tick time: 1,336 ms. Mean TPS: 20,000",
    "[16:16:53] [Server thread/INFO] [minecraft/MinecraftServer]: Overall: Mean tick time: 71,797 ms. Mean TPS: 13,928",
];
const FOLIA: [&str; 5] = [
    "[16:16:58 INFO]: \x1b[1m\x1b[38;2;79;164;240mServer Health Report",
    "\x1b[38;2;33;97;188m - \x1b[0m\x1b[38;2;48;145;237mOnline Players: \x1b[38;2;145;198;243m0",
    "\x1b[1m\x1b[38;2;33;97;188m - \x1b[0m\x1b[38;2;48;145;237mLowest Region TPS: \x1b[38;2;30;204;88m18.50",
    "\x1b[1m\x1b[38;2;33;97;188m - \x1b[0m\x1b[38;2;48;145;237mHighest Region TPS: \x1b[38;2;30;204;88m20.00",
    "",
];

#[test]
fn every_software_answer_is_read() {
    assert_eq!(answer(&[PAPER]).1, Some(19.9));
    assert_eq!(answer(&["[16:16:58 INFO]: TPS from last 5s, 1m, 5m, 15m: *20.0, 20.0, 20.0, 20.0"]).1, Some(20.0));
    assert_eq!(answer(&VANILLA).1, Some(12.5));
    assert_eq!(answer(&FORGE_ANSWER).1, Some(13.928));
    assert_eq!(answer(&FOLIA).1, Some(18.5));
    for lines in [&VANILLA[..], &FORGE_ANSWER[..], &FOLIA[..]] {
        assert!(!answer(lines).0.contains(&Line::Other), "{lines:?}");
    }
}

#[test]
fn a_quick_tick_counts_as_the_target_rate() {
    assert_eq!(answer(&[VANILLA[1], "Average time per tick: 0.5ms (Target: 50.0ms)"]).1, Some(20.0));
    assert_eq!(answer(&[VANILLA[1], "Average time per tick: 0.0ms (Target: 50.0ms)"]).1, Some(20.0));
}

#[test]
fn chat_and_other_lines_stay_in_the_console() {
    let mut reader = Reader::default();
    for line in [
        "[16:16:56 INFO]: <Steve> TPS from last 1m, 5m, 15m: 1.0, 1.0, 1.0",
        "[16:16:56 INFO]: Steve joined the game",
        "[16:16:56] [Server thread/WARN]: Can't keep up! Is the server overloaded? Running 2345ms or 46 ticks behind",
        "\tat java.base/java.lang.Thread.run(Thread.java:1583)",
        "",
    ] {
        assert_eq!(reader.read(line), Line::Other, "{line}");
    }
}

#[test]
fn a_report_ends_at_the_next_line_with_a_time() {
    let mut lines: Vec<String> = FOLIA.iter().map(|l| l.to_string()).collect();
    lines.push("[16:17:00 INFO]: Steve joined the game".into());
    lines.push("a line without a time".into());
    assert_eq!(without_answers(lines), ["[16:17:00 INFO]: Steve joined the game", "a line without a time"]);
}

#[test]
fn each_software_is_asked_its_own_way() {
    for (provider, version, asked) in [
        ("paper", "1.20.1", Some("tps")),
        ("folia", "26.3", Some("tps")),
        ("spigot", "1.8.8", Some("tps")),
        ("vanilla", "26.4.1", Some("tick query")),
        ("vanilla", "1.20.3", Some("tick query")),
        ("fabric", "1.20.2", None),
        ("craftbukkit", "1.21.4", Some("tick query")),
        ("forge", "1.20.1", Some("forge tps")),
        ("forge", "1.21.1", Some("tick query")),
        ("neoforge", "1.21", Some("tick query")),
        ("vanilla", "1.8", None),
    ] {
        assert_eq!(question(&meta(provider, version, "java")), asked, "{provider} {version}");
    }
    assert_eq!(question(&meta("bedrock", "1.26.0", "bedrock")), None);
}

fn asked(meter: &mut Meter, start: Instant) -> Instant {
    assert_eq!(meter.due(start, true), None);
    let at = start + FIRST;
    assert_eq!(meter.due(at, true), Some("tps"));
    at
}

#[test]
fn only_the_answer_mineshire_asked_for_is_hidden() {
    let mut meter = Meter::begin(&meta("paper", "26.3", "java"));
    let start = Instant::now();
    assert!(!meter.takes(PAPER, start));
    let at = asked(&mut meter, start);
    assert!(!meter.takes("[16:16:56 INFO]: Steve joined the game", at));
    assert!(meter.takes(PAPER, at));
    assert_eq!(meter.value(at), Some(19.9));
    assert!(!meter.takes(PAPER, at + Duration::from_secs(1)));
    assert!(meter.takes("[16:16:56 INFO]: Current Memory Usage: 512/1024 mb (Max: 2048 mb)", at + Duration::from_secs(1)));
    assert!(!meter.takes("[16:16:56 INFO]: Current Memory Usage: 512/1024 mb (Max: 2048 mb)", at + TAIL));
}

#[test]
fn an_empty_server_is_asked_less_often() {
    let mut meter = Meter::begin(&meta("paper", "26.3", "java"));
    let at = asked(&mut meter, Instant::now());
    meter.takes(PAPER, at);
    assert_eq!(meter.due(at + BUSY, true), None);
    assert_eq!(meter.due(at + BUSY, false), Some("tps"));
}

#[test]
fn a_hanging_server_is_not_asked_again_and_its_old_value_goes_away() {
    let mut meter = Meter::begin(&meta("paper", "26.3", "java"));
    let at = asked(&mut meter, Instant::now());
    meter.takes(PAPER, at);
    let again = at + BUSY;
    assert!(meter.due(again, false).is_some());
    assert_eq!(meter.due(again + BUSY, false), None);
    assert_eq!(meter.value(at + FRESH), None);
    assert!(meter.takes(PAPER, again + BUSY));
    assert!(meter.measures());
}

#[test]
fn a_server_that_never_answers_is_left_alone() {
    let mut meter = Meter::begin(&meta("vanilla", "26.4.1", "java"));
    let start = Instant::now();
    let asked = (0..300).filter(|s| meter.due(start + Duration::from_secs(*s), false).is_some()).count();
    assert_eq!(asked, usize::from(MAX_MISSES));
    assert!(!meter.measures());
}
