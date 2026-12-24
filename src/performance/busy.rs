use chrono::{Datelike, NaiveDate, NaiveDateTime, Timelike};
use serde::Serialize;
use std::collections::HashSet;
use std::fs::File;
use std::io::{BufRead, BufReader};

use super::read::sample_of;
use super::{dir, list, STAMP};

const SAMPLE_SECONDS: u32 = 2;

#[derive(Serialize)]
#[serde(rename_all = "camelCase")]
pub struct BusyCell {
    pub day: u8,
    pub hour: u8,
    pub average: f32,
    pub peak: u32,
    pub minutes: u32,
}

#[derive(Serialize, Default)]
#[serde(rename_all = "camelCase")]
pub struct Busy {
    pub runs: u32,
    pub days: u32,
    pub cells: Vec<BusyCell>,
}

#[derive(Default)]
struct Tally {
    total: [[u64; 24]; 7],
    count: [[u32; 24]; 7],
    peak: [[u32; 24]; 7],
    days: HashSet<NaiveDate>,
}

impl Tally {
    fn add(&mut self, lines: impl Iterator<Item = String>) {
        for line in lines {
            let Some((stamp, rest)) = line.strip_prefix('[').and_then(|l| l.split_once("] ")) else { continue };
            let Some(detail) = rest.strip_prefix("usage ") else { continue };
            let Ok(when) = NaiveDateTime::parse_from_str(stamp, STAMP) else { continue };
            let Some(sample) = sample_of(0, detail) else { continue };
            let (day, hour) = (when.weekday().num_days_from_monday() as usize, when.hour() as usize);
            self.total[day][hour] += u64::from(sample.players);
            self.count[day][hour] += 1;
            self.peak[day][hour] = self.peak[day][hour].max(sample.players);
            self.days.insert(when.date());
        }
    }

    fn finish(self, runs: usize) -> Busy {
        let mut cells = Vec::new();
        for day in 0..7 {
            for hour in 0..24 {
                let count = self.count[day][hour];
                if count == 0 {
                    continue;
                }
                cells.push(BusyCell {
                    day: day as u8,
                    hour: hour as u8,
                    average: self.total[day][hour] as f32 / count as f32,
                    peak: self.peak[day][hour],
                    minutes: (count * SAMPLE_SECONDS).div_ceil(60),
                });
            }
        }
        Busy { runs: u32::try_from(runs).unwrap_or(u32::MAX), days: u32::try_from(self.days.len()).unwrap_or(u32::MAX), cells }
    }
}

pub fn busy(id: &str) -> Result<Busy, String> {
    let runs = list(id)?;
    let mut tally = Tally::default();
    for run in &runs {
        if let Ok(file) = File::open(dir(id).join(&run.name)) {
            tally.add(BufReader::new(file).lines().map_while(Result::ok));
        }
    }
    Ok(tally.finish(runs.len()))
}

#[cfg(test)]
mod tests {
    use super::*;

    fn lines(text: &str) -> impl Iterator<Item = String> + '_ {
        text.lines().map(str::to_string)
    }

    #[test]
    fn samples_are_averaged_per_weekday_and_hour() {
        let mut tally = Tally::default();
        tally.add(lines(
            "# server Survival\n\
             [2026-12-14 21:00:00] start\n\
             [2026-12-14 21:00:02] usage cpu=1.0 memory=900 players=1\n\
             [2026-12-14 21:00:04] usage cpu=1.0 memory=900 players=3\n\
             [2026-12-14 22:10:00] usage cpu=1.0 memory=900 players=0\n\
             [2026-12-14 22:10:02] join Steve\n",
        ));
        tally.add(lines("[2026-12-21 21:30:00] usage cpu=1.0 memory=900 players=2\nbroken\n"));
        let busy = tally.finish(2);
        assert_eq!(busy.runs, 2);
        assert_eq!(busy.days, 2);
        assert_eq!(busy.cells.len(), 2);
        let monday_nine = &busy.cells[0];
        assert_eq!((monday_nine.day, monday_nine.hour), (0, 21));
        assert!((monday_nine.average - 2.0).abs() < 0.01);
        assert_eq!(monday_nine.peak, 3);
        assert_eq!(monday_nine.minutes, 1);
        let monday_ten = &busy.cells[1];
        assert_eq!((monday_ten.day, monday_ten.hour), (0, 22));
        assert_eq!(monday_ten.average, 0.0);
    }

    #[test]
    fn hours_the_server_was_off_are_left_out() {
        let busy = Tally::default().finish(0);
        assert!(busy.cells.is_empty());
        assert_eq!(busy.days, 0);
    }
}
