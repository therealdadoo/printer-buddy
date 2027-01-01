//! What the lower part of the Dashboard shows: filament per day, recent prints and temperatures.
//!
//! Prints from before the app knew the printer come from the printer's own history. They are only
//! shown: they stay out of the ledger, so they can never change what is left on a spool.
use crate::engine::{num, Ask, Engine};
use crate::ledger::{density_of, e, Ms, Res};
use buddy_recorder::protocol;
use chrono::{Days, Local, TimeZone};
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::VecDeque;

const DAY: Ms = 86_400_000;
const SHOWN_DAYS: u64 = 14;
/// Older prints that are kept from the printer's history.
const KEPT: usize = 50;
const SAMPLE_MS: Ms = 10_000;
const HOUR: Ms = 3_600_000;

/// Time, nozzle, its target, bed. A sample without values marks a lost connection.
pub type Sample = (Ms, Option<f64>, f64, Option<f64>);

/// The last hour of temperatures, one sample every ten seconds.
#[derive(Default)]
pub struct Warmth(VecDeque<Sample>);

impl Warmth {
    pub fn add(&mut self, t: Ms, state: &Value) {
        if self.0.back().is_some_and(|s| s.1.is_some() && (0..SAMPLE_MS).contains(&(t - s.0))) {
            return;
        }
        if let Some(s) = sample(t, state) {
            self.put(s);
        }
    }

    pub fn lost(&mut self, t: Ms) {
        if self.0.back().is_some_and(|s| s.1.is_some()) {
            self.put((t, None, 0.0, None));
        }
    }

    fn put(&mut self, s: Sample) {
        self.0.push_back(s);
        while self.0.front().is_some_and(|x| s.0 - x.0 > HOUR) {
            self.0.pop_front();
        }
    }
}

fn sample(t: Ms, s: &Value) -> Option<Sample> {
    let n = num(&s["extruder"]["temperature"])?;
    Some((t, Some(n), num(&s["extruder"]["target"]).unwrap_or(0.0), num(&s["heater_bed"]["temperature"])))
}

struct Row {
    printer: i64,
    file: String,
    started: Ms,
    /// None while it runs.
    ended: Option<Ms>,
    result: Option<String>,
    grams: Option<f64>,
    about: bool,
}

/// Local midnight at the start of each of the last days, and of tomorrow.
fn midnights(t: Ms) -> Vec<Ms> {
    let today = Local.timestamp_millis_opt(t).unwrap().date_naive();
    (0..=SHOWN_DAYS).map(|n| {
        let day = today - Days::new(SHOWN_DAYS - 1) + Days::new(n);
        // Where the clocks change at midnight, the day begins an hour later.
        (0..3).find_map(|h| Local.from_local_datetime(&day.and_hms_opt(h, 0, 0)?).earliest()).map_or(0, |d| d.timestamp_millis())
    }).collect()
}

impl Engine {
    /// Keeps prints that ended before the app knew the printer.
    pub(crate) fn keep_past(&mut self, id: i64, entries: &[(&str, &str, Ms, Ms, &str, Option<f64>)], asks: &mut Vec<Ask>) -> Res<()> {
        for (uuid, file, begin, end, result, grams) in &entries[entries.len().saturating_sub(KEPT)..] {
            self.led.db.prepare_cached("INSERT OR IGNORE INTO past(printer, uuid, file, started, ended, result, grams) VALUES(?1,?2,?3,?4,?5,?6,?7)")
                .and_then(|mut q| q.execute(params![id, uuid, file, begin, end, result, grams])).map_err(e)?;
        }
        self.ask_past(id, asks)
    }

    /// Asks for the slicer's figures of one older print. The next one follows after the answer.
    fn ask_past(&mut self, id: i64, asks: &mut Vec<Ask>) -> Res<()> {
        // While a file is being sent, an answer about another one could be taken for its own.
        if self.sends.get(&id).is_some_and(|s| s.problem.is_none()) {
            return Ok(());
        }
        let next = self.led.db
            .prepare_cached("SELECT file FROM past WHERE printer=?1 AND result='completed' AND grams IS NULL GROUP BY file HAVING max(tries)<3 ORDER BY max(tries), max(ended) DESC LIMIT 1")
            .and_then(|mut q| q.query_row([id], |r| r.get::<_, String>(0)))
            .ok();
        if let Some(file) = &next {
            self.led.db.execute("UPDATE past SET tries=tries+1 WHERE printer=?1 AND file=?2", params![id, file]).map_err(e)?;
            asks.push((protocol::GET_FILE_DETAIL, json!({"storage_media": "local", "filename": file})));
        }
        self.live.entry(id).or_default().past = next;
        Ok(())
    }

    /// The printer only knows the file that it has now. An earlier print of that name counts only
    /// if it took as long as this file does.
    pub(crate) fn on_past_detail(&mut self, id: i64, r: &Value, asks: &mut Vec<Ask>) -> Res<()> {
        let waiting = self.live.entry(id).or_default().past.take();
        if let (Some(file), Some(g)) = (r["filename"].as_str(), num(&r["total_filament_used"]).filter(|g| *g > 0.0)) {
            let secs = num(&r["print_time"]).unwrap_or(0.0);
            self.led.db.execute(
                "UPDATE past SET grams=?3 WHERE printer=?1 AND file=?2 AND result='completed' AND grams IS NULL
                 AND (ended=(SELECT max(ended) FROM past WHERE printer=?1 AND file=?2) OR abs((ended-started)/1000.0-?4)<?4*0.2)",
                params![id, file, g, secs],
            ).map_err(e)?;
        }
        if waiting.is_some() { self.ask_past(id, asks) } else { Ok(()) }
    }

    fn gather(&self, id: i64, days: &[Ms], rows: &mut Vec<Row>) -> Res<()> {
        // A print that began earlier can still have ended in these days.
        for j in self.led.jobs_where("printer=?1 AND (started>=?2 OR id IN (SELECT id FROM jobs WHERE printer=?1 ORDER BY started DESC LIMIT 20))", params![id, days[0] - 7 * DAY])? {
            let (g, unsure) = j.used(density_of(j.material.as_deref().unwrap_or("PLA")));
            let unknown = j.missed && j.total_g().is_none();
            rows.push(Row {
                printer: id,
                about: unsure > g * 0.02,
                grams: (!unknown).then_some(g),
                ended: if j.live { None } else { Some(j.ended.unwrap_or(j.started)) },
                file: j.file, started: j.started, result: j.result,
            });
        }
        let mut q = self.led.db.prepare_cached("SELECT file, started, ended, result, grams FROM past WHERE printer=?1 AND uuid NOT IN (SELECT uuid FROM jobs WHERE printer=?1 AND uuid IS NOT NULL)").map_err(e)?;
        let past = q.query_map([id], |r| Ok(Row { printer: id, file: r.get(0)?, started: r.get(1)?, ended: r.get(2)?, result: r.get(3)?, grams: r.get(4)?, about: false })).map_err(e)?;
        for r in past {
            rows.push(r.map_err(e)?);
        }
        Ok(())
    }

    /// Filament for each of the last 14 days, and the newest prints.
    /// Of all printers together if none is named.
    pub fn history(&self, printer: Option<i64>, t: Ms) -> Res<Value> {
        let days = midnights(t);
        let ids = match printer { Some(p) => vec![p], None => self.printers()?.iter().map(|p| p.id).collect() };
        let (mut rows, mut first) = (Vec::new(), None::<Ms>);
        for id in ids {
            self.gather(id, &days, &mut rows)?;
            let one = self.led.db.query_row("SELECT min(started) FROM (SELECT started FROM jobs WHERE printer=?1 UNION ALL SELECT started FROM past WHERE printer=?1)", [id], |r| r.get::<_, Option<Ms>>(0)).map_err(e)?;
            first = first.into_iter().chain(one).min();
        }
        rows.sort_by_key(|r| std::cmp::Reverse(r.ended.unwrap_or(Ms::MAX)));

        let mut used = [0.0; SHOWN_DAYS as usize];
        let mut unknown = 0;
        for r in &rows {
            let end = r.ended.unwrap_or(t);
            if end < days[0] {
                continue;
            }
            let Some(g) = r.grams else { unknown += 1; continue };
            // A print over midnight counts for both days, by its hours in each.
            let long = (end - r.started).max(1);
            let start = r.started.min(end - 1);
            for (n, d) in days.windows(2).enumerate() {
                used[n] += g * (end.min(d[1]) - start.max(d[0])).max(0) as f64 / long as f64;
            }
        }
        let prints: Vec<Value> = rows.iter().filter_map(|r| {
            let end = r.ended?;
            Some(json!({"printer": r.printer, "file": r.file, "ended": end, "secs": (end - r.started) / 1000, "result": r.result, "grams": r.grams, "about": r.about}))
        }).take(20).collect();
        Ok(json!({"days": days.iter().zip(used).map(|(t, g)| json!({"t": t, "g": g})).collect::<Vec<_>>(), "unknown": unknown, "first": first, "prints": prints}))
    }

    /// The temperatures of the last hour, up to this moment.
    pub fn temperatures(&self, id: i64, t: Ms) -> Value {
        let Some(l) = self.live.get(&id) else { return json!([]) };
        let mut v: Vec<Sample> = l.warmth.0.iter().filter(|s| t - s.0 <= HOUR).copied().collect();
        if l.link == crate::engine::Link::Connected {
            v.extend(sample(t, l.tracker.state()));
        }
        json!(v)
    }
}
