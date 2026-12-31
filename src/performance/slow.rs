use super::read::{Event, Run, Sample};

const SLOW: f32 = 18.0;
const GAP_MS: u64 = 10_000;
const MAX_SPELLS: usize = 100;

struct Spell {
    from: u64,
    to: u64,
    lowest: f32,
}

pub(super) fn add(run: &mut Run, samples: &[Sample]) {
    let measured: Vec<(u64, f32)> = samples.iter().filter_map(|s| Some((s.at, s.tps?))).collect();
    let Some(lowest) = measured.iter().copied().reduce(|a, b| if b.1 < a.1 { b } else { a }) else { return };
    run.lowest_tps = Some(lowest.1);
    run.lowest_tps_at = lowest.0;
    run.average_tps = Some(measured.iter().map(|m| m.1).sum::<f32>() / measured.len() as f32);

    let mut spells: Vec<Spell> = Vec::new();
    let mut open = false;
    let mut before = 0;
    for (at, tps) in measured {
        let near = at.saturating_sub(before) <= GAP_MS;
        before = at;
        match spells.last_mut().filter(|_| open && near) {
            Some(spell) => {
                spell.to = at;
                spell.lowest = spell.lowest.min(tps);
            }
            None if tps < SLOW => spells.push(Spell { from: at, to: at, lowest: tps }),
            None => {}
        }
        open = tps < SLOW;
    }
    run.slow_ms = spells.iter().map(|s| s.to - s.from).sum();
    run.events.extend(spells.iter().take(MAX_SPELLS).map(|s| Event { at: s.from, kind: "slow".into(), detail: format!("{:.1} {}", s.lowest, s.to - s.from) }));
    run.events.sort_by_key(|e| e.at);
}

#[cfg(test)]
mod tests {
    use super::super::read::parse;

    fn run(readings: &[(u32, &str)]) -> super::Run {
        let mut text = vec!["[2026-12-18 20:00:00] start".to_string()];
        text.extend(readings.iter().map(|(s, tps)| format!("[2026-12-18 20:{:02}:{:02}] usage cpu=5.0 memory=100 players=1{tps}", s / 60, s % 60)));
        text.push("[2026-12-18 20:30:00] stop".into());
        parse(text.into_iter())
    }

    #[test]
    fn a_run_from_before_tps_has_none() {
        let run = run(&[(2, ""), (4, "")]);
        assert_eq!(run.samples.len(), 2);
        assert!(run.lowest_tps.is_none() && run.average_tps.is_none() && run.slow_ms == 0);
        assert!(run.events.iter().all(|e| e.kind != "slow"));
    }

    #[test]
    fn each_slow_spell_is_one_event_with_its_lowest_value_and_length() {
        let run = run(&[(2, ""), (4, " tps=20.0"), (6, " tps=17.0"), (8, " tps=12.3"), (10, " tps=19.0"), (12, " tps=20.0"), (14, " tps=15.0"), (90, " tps=16.0")]);
        let slow: Vec<&str> = run.events.iter().filter(|e| e.kind == "slow").map(|e| e.detail.as_str()).collect();
        assert_eq!(slow, ["12.3 4000", "15.0 0", "16.0 0"]);
        assert_eq!(run.slow_ms, 4000);
        assert_eq!(run.lowest_tps, Some(12.3));
        assert_eq!(run.lowest_tps_at - run.started, 8000);
        assert_eq!(run.events.last().unwrap().kind, "stop");
    }

    #[test]
    fn thinning_keeps_the_lowest_tps() {
        let readings: Vec<(u32, &str)> = (0..1700).map(|s| (s, if s == 1001 { " tps=3.0" } else { " tps=20.0" })).collect();
        assert!(run(&readings).samples.iter().any(|s| s.tps == Some(3.0)));
    }
}
