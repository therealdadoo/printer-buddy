//! What is on every spool, and why. Known amounts and usage are only ever added, never changed;
//! everything shown is worked out from them.
use buddy_recorder::gcode::{self, GcodeInfo};
use rusqlite::{params, Connection, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::path::Path;

pub type Res<T> = Result<T, String>;
/// Milliseconds since 1970, UTC.
pub type Ms = i64;

pub(crate) fn e(x: impl std::fmt::Display) -> String {
    x.to_string()
}

const SCALE_ERR: f64 = 2.0;
const NOMINAL_ERR: f64 = 0.02;
const COUNT_ERR: f64 = 0.03;
const LEARNED_ERR: f64 = 0.015;
const LEARN_AFTER: f64 = 100.0;

const SCHEMA: &str = "
CREATE TABLE IF NOT EXISTS printers(id INTEGER PRIMARY KEY, name TEXT NOT NULL, host TEXT NOT NULL,
  serial TEXT NOT NULL, model TEXT NOT NULL, needs_code INTEGER NOT NULL, link INTEGER NOT NULL DEFAULT 1,
  removed INTEGER NOT NULL DEFAULT 0, added INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS spools(id INTEGER PRIMARY KEY, name TEXT NOT NULL, material TEXT NOT NULL,
  color TEXT NOT NULL, nominal REAL NOT NULL, density REAL NOT NULL, reel REAL, reel_err REAL NOT NULL DEFAULT 0,
  added INTEGER NOT NULL, finished INTEGER);
CREATE TABLE IF NOT EXISTS jobs(id INTEGER PRIMARY KEY, printer INTEGER NOT NULL, uuid TEXT, live INTEGER NOT NULL,
  started INTEGER NOT NULL, data TEXT NOT NULL, info TEXT);
CREATE UNIQUE INDEX IF NOT EXISTS jobs_uuid ON jobs(printer, uuid) WHERE uuid IS NOT NULL;
-- Asked with a plus before the word printer; else SQLite takes the other index and reads every print of the printer.
CREATE INDEX IF NOT EXISTS jobs_live ON jobs(printer) WHERE live=1;
CREATE INDEX IF NOT EXISTS jobs_time ON jobs(printer, started);
CREATE TABLE IF NOT EXISTS past(printer INTEGER NOT NULL, uuid TEXT NOT NULL, file TEXT NOT NULL, started INTEGER NOT NULL,
  ended INTEGER NOT NULL, result TEXT NOT NULL, grams REAL, tries INTEGER NOT NULL DEFAULT 0, PRIMARY KEY(printer, uuid));
CREATE TABLE IF NOT EXISTS loadings(id INTEGER PRIMARY KEY, printer INTEGER NOT NULL, spool INTEGER, t INTEGER NOT NULL,
  job INTEGER, mark TEXT, void INTEGER NOT NULL DEFAULT 0);
CREATE TABLE IF NOT EXISTS ledger(id INTEGER PRIMARY KEY, t INTEGER NOT NULL, spool INTEGER NOT NULL, kind TEXT NOT NULL,
  grams REAL, gross REAL, err REAL NOT NULL DEFAULT 0, job INTEGER, job_g REAL, note TEXT NOT NULL DEFAULT '');
CREATE INDEX IF NOT EXISTS ledger_spool ON ledger(spool, t);
CREATE INDEX IF NOT EXISTS ledger_job ON ledger(job) WHERE job IS NOT NULL;
CREATE TRIGGER IF NOT EXISTS ledger_no_update BEFORE UPDATE ON ledger BEGIN SELECT RAISE(ABORT, 'the ledger is append-only'); END;
CREATE TRIGGER IF NOT EXISTS ledger_no_delete BEFORE DELETE ON ledger BEGIN SELECT RAISE(ABORT, 'the ledger is append-only'); END;
CREATE TABLE IF NOT EXISTS questions(id INTEGER PRIMARY KEY, printer INTEGER NOT NULL, job INTEGER, t INTEGER NOT NULL,
  mark TEXT, kind TEXT NOT NULL, open INTEGER NOT NULL DEFAULT 1);
CREATE TABLE IF NOT EXISTS events(id INTEGER PRIMARY KEY, t INTEGER NOT NULL, kind TEXT NOT NULL, printer INTEGER, text TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS folders(id INTEGER PRIMARY KEY, path TEXT NOT NULL UNIQUE, deep INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS files(folder INTEGER NOT NULL, path TEXT NOT NULL, plate TEXT NOT NULL, size INTEGER NOT NULL,
  mtime INTEGER NOT NULL, info TEXT, problem TEXT, PRIMARY KEY(folder, path, plate));
CREATE TABLE IF NOT EXISTS shapes(path TEXT NOT NULL, plate TEXT NOT NULL, size INTEGER NOT NULL, mtime INTEGER NOT NULL,
  usual TEXT NOT NULL, facts TEXT NOT NULL, picture TEXT, PRIMARY KEY(path, plate));
CREATE TABLE IF NOT EXISTS exact(path TEXT PRIMARY KEY, size INTEGER NOT NULL, mtime INTEGER NOT NULL, facts TEXT NOT NULL);
-- Failures of 0.1.3 and 0.1.4 were the app's own fault; these files get another chance.
DELETE FROM exact WHERE facts LIKE '%Open it there to see why.%';
CREATE TABLE IF NOT EXISTS tunes(path TEXT PRIMARY KEY, data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS plates(path TEXT PRIMARY KEY, data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS projects(id INTEGER PRIMARY KEY AUTOINCREMENT, name TEXT NOT NULL, files TEXT NOT NULL);
-- Finished prints that were looked at for the projects.
CREATE TABLE IF NOT EXISTS counted(job INTEGER PRIMARY KEY);
CREATE TABLE IF NOT EXISTS links(path TEXT PRIMARY KEY, data TEXT NOT NULL);
CREATE TABLE IF NOT EXISTS reels(id INTEGER PRIMARY KEY, name TEXT NOT NULL, grams REAL, err REAL NOT NULL DEFAULT 0, outer REAL, hub REAL, depth REAL);
CREATE TABLE IF NOT EXISTS told(key TEXT PRIMARY KEY, t INTEGER NOT NULL);
CREATE TABLE IF NOT EXISTS settings(key TEXT PRIMARY KEY, value TEXT NOT NULL);
";

/// How far a print had come at one moment.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Mark {
    pub layer: u64,
    /// Filament fed since this layer began.
    pub in_layer: Option<f64>,
    /// Running sum of the extruder position while the app was watching.
    pub run_mm: f64,
    pub progress: f64,
    /// Part of the print was not watched, so `run_mm` is too low.
    pub gap: bool,
    /// The printer's own count, which only Klipper printers keep.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub count: Option<Count>,
}

/// Filament since the beginning of a print, in mm.
#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize, Deserialize)]
pub struct Count {
    /// As the file orders it. This is what the printer counts.
    pub used: f64,
    /// What really left the spool, with the flow factor of each moment.
    pub fed: f64,
    /// The flow factor of the last moment.
    pub flow: f64,
}

impl Count {
    /// The printer has counted on to `used`.
    pub fn on(old: Option<Count>, used: f64, flow: Option<f64>) -> Count {
        let old = old.unwrap_or(Count { flow: flow.unwrap_or(1.0), ..Default::default() });
        let flow = flow.unwrap_or(old.flow);
        Count { used: used.max(old.used), fed: old.fed + (used - old.used).max(0.0) * flow, flow }
    }
}

#[derive(Debug, Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Job {
    #[serde(skip)]
    pub id: i64,
    #[serde(skip)]
    pub printer: i64,
    #[serde(skip)]
    pub uuid: Option<String>,
    #[serde(skip)]
    pub live: bool,
    #[serde(skip)]
    pub started: Ms,
    #[serde(skip)]
    pub info: Option<GcodeInfo>,
    pub file: String,
    pub ended: Option<Ms>,
    /// "completed" or "stopped"
    pub result: Option<String>,
    pub mark: Mark,
    pub layers: u64,
    /// The slicer's total, as the printer reports it.
    pub planned_g: Option<f64>,
    /// The same as a length, if the printer reports it.
    pub planned_mm: Option<f64>,
    /// What the whole print fed by the printer's own count, once it has ended.
    pub fed_mm: Option<f64>,
    pub planned_s: Option<u64>,
    pub size: Option<u64>,
    pub material: Option<String>,
    pub color: Option<String>,
    /// Printed while the app was closed.
    pub missed: bool,
    pub tries: u32,
}

impl Job {
    /// Grams per mm of filament.
    fn gpm(&self, density: f64) -> f64 {
        match &self.info {
            Some(i) => gcode::grams(1.0, i.density.unwrap_or(density), i.diameter.unwrap_or(1.75)),
            None => match self.planned_g.zip(self.planned_mm) {
                Some((g, mm)) if mm > 0.0 => g / mm,
                _ => gcode::grams(1.0, density, 1.75),
            },
        }
    }

    /// Total grams of the whole print, if known.
    pub fn total_g(&self) -> Option<f64> {
        self.info.as_ref().and_then(|i| i.grams()).or(self.planned_g)
    }

    /// Grams fed at a mark and how uncertain that is.
    pub fn grams_at(&self, m: &Mark, density: f64) -> (f64, f64) {
        let gpm = self.gpm(density);
        // Counted by the printer from the start, so nothing was missed.
        if let Some(c) = m.count {
            return (c.fed * gpm, 0.0);
        }
        if let Some(i) = &self.info {
            if m.layer == 0 {
                let before = i.layer_start_mm.first().copied().unwrap_or(i.total_mm);
                return (m.run_mm.min(before) * gpm, 0.0);
            }
            if let (Some(start), Some(len)) = (i.mm_into_layer(m.layer, 0.0), i.layer_length(m.layer)) {
                return match m.in_layer {
                    Some(mm) => ((start + mm.clamp(0.0, len)) * gpm, 0.0),
                    None => ((start + len / 2.0) * gpm, len / 2.0 * gpm),
                };
            }
        }
        match self.total_g() {
            Some(total) if m.gap => {
                let g = (total * m.progress / 100.0).max(m.run_mm * gpm).min(total);
                (g, total * 0.05)
            }
            Some(total) => ((m.run_mm * gpm).min(total * 1.05), 0.0),
            None => (m.run_mm * gpm, 0.0),
        }
    }

    /// Grams the print has used so far, or used in the end.
    pub fn used(&self, density: f64) -> (f64, f64) {
        // The printer's count also has the filament of its start code and the flow that was really used.
        if let Some(mm) = self.fed_mm {
            return (mm * self.gpm(density), 0.0);
        }
        if self.result.as_deref() == Some("completed") {
            if let Some(g) = self.total_g() {
                return (g, 0.0);
            }
        }
        let (seen, unsure) = self.grams_at(&self.mark, density);
        match self.total_g() {
            // Stopped while nobody watched: anything from what was seen to all of it.
            Some(total) if self.missed && total > seen => ((seen + total) / 2.0, (total - seen) / 2.0),
            _ => (seen, unsure),
        }
    }
}

/// One print's use of one spool.
#[derive(Debug, Clone, PartialEq)]
pub struct Part {
    pub spool: i64,
    pub until: Ms,
    pub grams: f64,
    pub unsure: f64,
}

#[derive(Debug, Clone, Serialize)]
pub struct Spool {
    pub id: i64,
    pub name: String,
    pub material: String,
    pub color: String,
    pub nominal: f64,
    pub density: f64,
    pub reel: Option<f64>,
    pub reel_err: f64,
    pub added: Ms,
    pub finished: Option<Ms>,
    /// The exact type, such as "PLA Silk"; empty if not given.
    pub variant: String,
    /// Grams of this filament below which the app warns, if not the usual.
    pub low: Option<f64>,
    pub reel_kind: Option<i64>,
    pub brand: String,
    /// Who made it, where that is not the brand.
    pub maker: String,
    pub batch: String,
    /// °C as on the label: "210" or "190-230".
    pub nozzle: String,
    pub bed: String,
    /// mm
    pub diameter: f64,
}

impl Spool {
    /// The density that gives the right grams when a length is counted as if it were 1.75 mm thick.
    pub fn feed(&self) -> f64 {
        self.density * (self.diameter / 1.75).powi(2)
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Line {
    pub t: Ms,
    pub kind: &'static str,
    pub text: String,
    pub change: Option<f64>,
    pub left: Option<f64>,
}

#[derive(Debug, Clone, Default, Serialize)]
pub struct Balance {
    /// None until the spool has been weighed or opened with a known amount.
    pub left: Option<f64>,
    pub err: f64,
    pub weighed: Option<Ms>,
    /// Grams really used for every gram counted.
    pub factor: f64,
    pub learned: bool,
    #[serde(skip)]
    pub lines: Vec<Line>,
    /// How far the latest weigh-in was from the count, in percent, if that is suspicious.
    #[serde(skip)]
    pub odd: Option<f64>,
}

pub enum When {
    Now,
    /// It was already on when the running print began.
    JobStart,
    Question(i64),
}

#[derive(Debug, Clone, Serialize)]
pub struct Question {
    pub id: i64,
    pub printer: i64,
    pub job: Option<i64>,
    pub t: Ms,
    pub kind: String,
    #[serde(skip)]
    pub mark: Option<Mark>,
}

pub struct Ledger {
    pub db: Connection,
}

fn mark_of(s: Option<String>) -> Option<Mark> {
    s.and_then(|s| serde_json::from_str(&s).ok())
}

fn job_row(r: &Row) -> rusqlite::Result<Job> {
    let mut j: Job = serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default();
    j.id = r.get(0)?;
    j.printer = r.get(1)?;
    j.uuid = r.get(2)?;
    j.live = r.get(3)?;
    j.started = r.get(4)?;
    j.info = r.get::<_, Option<String>>(6)?.and_then(|s| serde_json::from_str(&s).ok());
    Ok(j)
}
pub(crate) type Running = (Job, Vec<Part>, Option<i64>);

fn part_of(running: &[Running], spool: i64) -> Option<(Job, f64, f64)> {
    running.iter().find_map(|(j, parts, on)| {
        let (g, u) = parts.iter().filter(|p| p.spool == spool).fold((0.0, 0.0), |a, p| (a.0 + p.grams, a.1 + p.unsure));
        (g > 0.0 || *on == Some(spool)).then(|| (j.clone(), g, u))
    })
}

const JOB: &str = "SELECT id, printer, uuid, live, started, data, info FROM jobs";

fn spool_row(r: &Row) -> rusqlite::Result<Spool> {
    Ok(Spool {
        id: r.get(0)?,
        name: r.get(1)?,
        material: r.get(2)?,
        color: r.get(3)?,
        nominal: r.get(4)?,
        density: r.get(5)?,
        reel: r.get(6)?,
        reel_err: r.get(7)?,
        added: r.get(8)?,
        finished: r.get(9)?,
        variant: r.get(10)?,
        low: r.get(11)?,
        reel_kind: r.get(12)?,
        brand: r.get(13)?,
        maker: r.get(14)?,
        batch: r.get(15)?,
        nozzle: r.get(16)?,
        bed: r.get(17)?,
        diameter: r.get(18)?,
    })
}
const SPOOL: &str = "SELECT id, name, material, color, nominal, density, reel, reel_err, added, finished, variant, low, reel_kind, brand, maker, batch, nozzle, bed, diameter FROM spools";

/// Typical density in g/cm3, used when neither the file nor the owner gives one.
pub fn density_of(material: &str) -> f64 {
    let m = material.to_ascii_uppercase();
    for (name, d) in [
        ("PETG", 1.27), ("PLA", 1.24), ("ABS", 1.04), ("ASA", 1.07), ("TPU", 1.21), ("PCTG", 1.23),
        ("PC", 1.20), ("PA", 1.12), ("NYLON", 1.12), ("PVA", 1.23), ("HIPS", 1.04),
    ] {
        if m.starts_with(name) {
            return d;
        }
    }
    1.24
}

impl Ledger {
    pub fn open(path: &Path) -> Res<Self> {
        Self::with(Connection::open(path).map_err(e)?)
    }

    pub fn in_memory() -> Res<Self> {
        Self::with(Connection::open_in_memory().map_err(e)?)
    }

    fn with(db: Connection) -> Res<Self> {
        db.busy_timeout(std::time::Duration::from_secs(5)).map_err(e)?;
        // With this pair a power cut can lose the last second, never the file.
        db.pragma_update(None, "journal_mode", "WAL").map_err(e)?;
        db.pragma_update(None, "synchronous", "NORMAL").map_err(e)?;
        // A copy that somebody else has prepared can hold statements of its own. They must reach nothing outside.
        db.pragma_update(None, "trusted_schema", "OFF").map_err(e)?;
        db.execute_batch(SCHEMA).map_err(e)?;
        let l = Self { db };
        l.grow()?;
        crate::care::grow(&l)?;
        crate::connect::grow(&l)?;
        Ok(l)
    }

    /// Runs several changes as one: all of them happen, or none.
    pub fn atomic<T>(&self, f: impl FnOnce(&Self) -> Res<T>) -> Res<T> {
        if !self.db.is_autocommit() {
            return f(self);
        }
        let tx = self.db.unchecked_transaction().map_err(e)?;
        let v = f(self)?;
        tx.commit().map_err(e)?;
        Ok(v)
    }

    // ---- jobs

    pub fn job(&self, id: i64) -> Res<Job> {
        self.db.query_row(&format!("{JOB} WHERE id=?1"), [id], job_row).map_err(e)
    }

    pub fn jobs_where(&self, filter: &str, p: impl rusqlite::Params) -> Res<Vec<Job>> {
        let mut q = self.db.prepare_cached(&format!("{JOB} WHERE {filter}")).map_err(e)?;
        let rows = q.query_map(p, job_row).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    pub fn add_job(&self, j: &mut Job) -> Res<()> {
        self.db
            .execute(
                "INSERT INTO jobs(printer, uuid, live, started, data) VALUES(?1,?2,?3,?4,?5)",
                params![j.printer, j.uuid, j.live, j.started, serde_json::to_string(j).map_err(e)?],
            )
            .map_err(e)?;
        j.id = self.db.last_insert_rowid();
        Ok(())
    }

    /// Saves everything except the sliced file's details, which are large and set once.
    pub fn save_job(&self, j: &Job) -> Res<()> {
        self.db
            .prepare_cached("UPDATE jobs SET uuid=?2, live=?3, started=?4, data=?5 WHERE id=?1")
            .and_then(|mut q| q.execute(params![j.id, j.uuid, j.live, j.started, serde_json::to_string(j).unwrap_or_default()]))
            .map_err(e)?;
        Ok(())
    }

    pub fn save_info(&self, j: &Job) -> Res<()> {
        let s = j.info.as_ref().map(serde_json::to_string).transpose().map_err(e)?;
        self.db.execute("UPDATE jobs SET info=?2 WHERE id=?1", params![j.id, s]).map_err(e)?;
        Ok(())
    }

    // ---- spools

    pub fn spool(&self, id: i64) -> Res<Spool> {
        self.db
            .query_row(&format!("{SPOOL} WHERE id=?1"), [id], spool_row)
            .optional()
            .map_err(e)?
            .ok_or_else(|| "That spool does not exist.".into())
    }

    pub fn spools(&self) -> Res<Vec<Spool>> {
        let mut q = self.db.prepare_cached(&format!("{SPOOL} ORDER BY finished IS NOT NULL, id")).map_err(e)?;
        let rows = q.query_map([], spool_row).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    #[allow(clippy::too_many_arguments)]
    /// `left`: a new spool holds its nominal weight; None means "part used, amount not known".
    pub fn add_spool(&self, t: Ms, name: &str, material: &str, color: &str, nominal: f64, left: Option<f64>, reel: Option<f64>) -> Res<i64> {
        if !(50.0..=20000.0).contains(&nominal) || left.is_some_and(|g| !(0.0..=nominal * 1.1).contains(&g)) {
            return Err("Check the spool's weight.".into());
        }
        check_reel(reel)?;
        self.atomic(|s| {
            s.db.execute(
                "INSERT INTO spools(name, material, color, nominal, density, reel, added) VALUES(?1,?2,?3,?4,?5,?6,?7)",
                params![name, material, color, nominal, density_of(material), reel, t],
            )
            .map_err(e)?;
            let id = s.db.last_insert_rowid();
            let (err, note) = match left {
                Some(g) if g == nominal => (nominal * NOMINAL_ERR, format!("New {} spool", weight(nominal))),
                Some(g) => ((g * 0.1).max(10.0), "Part-used spool, estimated amount".into()),
                None => (0.0, "Part-used spool, amount not known yet".into()),
            };
            s.post(t, id, "open", left, None, err, None, None, &note)?;
            Ok(id)
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub(crate) fn post(&self, t: Ms, spool: i64, kind: &str, grams: Option<f64>, gross: Option<f64>, err: f64, job: Option<i64>, job_g: Option<f64>, note: &str) -> Res<()> {
        self.db
            .execute(
                "INSERT INTO ledger(t, spool, kind, grams, gross, err, job, job_g, note) VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9)",
                params![t, spool, kind, grams, gross, err, job, job_g, note],
            )
            .map_err(e)?;
        Ok(())
    }

    /// The running print on the printer that holds this spool, with its use of the spool so far.
    pub(crate) fn live_part(&self, spool: i64) -> Res<Option<(Job, f64, f64)>> {
        Ok(part_of(&self.live_jobs()?, spool))
    }

    /// The prints that run now, what each took from which spool, and the spool on its printer.
    pub(crate) fn live_jobs(&self) -> Res<Vec<Running>> {
        self.jobs_where("live=1", [])?.into_iter().map(|j| { let (p, s) = (self.split(&j)?, self.loaded(j.printer)?); Ok((j, p, s)) }).collect()
    }

    /// Records a scale reading with the reel included. Returns the new balance.
    pub fn weigh(&self, t: Ms, spool: i64, gross: f64, reel: Option<f64>) -> Res<Balance> {
        if !(1.0..=25000.0).contains(&gross) {
            return Err("Give the scale reading in grams.".into());
        }
        check_reel(reel)?;
        self.atomic(|s| {
            let sp = s.spool(spool)?;
            if let Some(r) = reel {
                s.set_reel(spool, r)?;
            } else if sp.reel.is_none() {
                // Work the reel out from what should be left; its error carries over.
                let b = s.balance(spool)?;
                let left = b.left.ok_or("Give the weight of the empty reel as well. It is often printed on the reel or listed by the maker.")?;
                if gross <= left {
                    return Err(format!("The scale shows less than the {left:.0} g of filament that should be on the spool. Weigh the spool with its reel, or give the weight of the empty reel."));
                }
                s.db.execute("UPDATE spools SET reel=?2, reel_err=?3 WHERE id=?1", params![spool, gross - left, b.err]).map_err(e)?;
            }
            let sp = s.spool(spool)?;
            let net = gross - sp.reel.unwrap_or(0.0);
            if net < -SCALE_ERR * 3.0 || net > sp.nominal * 1.15 {
                return Err(format!("That would leave {net:.0} g of filament on a {} spool. Check the reading and the reel weight.", weight(sp.nominal)));
            }
            let live = s.live_part(spool)?;
            s.post(t, spool, "weigh", None, Some(gross), SCALE_ERR, live.as_ref().map(|l| l.0.id), live.map(|l| l.1), "Weigh-in")?;
            if sp.finished.is_some() {
                s.db.execute("UPDATE spools SET finished=NULL WHERE id=?1", [spool]).map_err(e)?;
            }
            s.balance(spool)
        })
    }

    /// The empty reel's real weight. Earlier weigh-ins follow it, because they keep the scale reading.
    pub fn set_reel(&self, spool: i64, grams: f64) -> Res<()> {
        check_reel(Some(grams))?;
        self.db.execute("UPDATE spools SET reel=?2, reel_err=0 WHERE id=?1", params![spool, grams]).map_err(e)?;
        Ok(())
    }

    pub fn finish_spool(&self, t: Ms, spool: i64, note: &str) -> Res<()> {
        self.post(t, spool, "empty", Some(0.0), None, 0.0, None, None, note)?;
        self.db.execute("UPDATE spools SET finished=?2 WHERE id=?1", params![spool, t]).map_err(e)?;
        Ok(())
    }

    /// Everything about one spool: walks through its history once.
    pub fn balance(&self, spool: i64) -> Res<Balance> {
        self.balance_with(&self.spool(spool)?, &self.live_jobs()?)
    }

    /// The same for one of many spools: the prints that run now are large, and read only once.
    pub(crate) fn balance_with(&self, sp: &Spool, running: &[Running]) -> Res<Balance> {
        let spool = sp.id;
        struct Entry { t: Ms, kind: String, grams: Option<f64>, gross: Option<f64>, err: f64, job: Option<i64>, job_g: f64, note: String }
        let mut q = self.db.prepare_cached("SELECT t, kind, grams, gross, err, job, job_g, note FROM ledger WHERE spool=?1 ORDER BY t, id").map_err(e)?;
        let mut all: Vec<Entry> = q
            .query_map([spool], |r| Ok(Entry { t: r.get(0)?, kind: r.get(1)?, grams: r.get(2)?, gross: r.get(3)?, err: r.get(4)?, job: r.get(5)?, job_g: r.get::<_, Option<f64>>(6)?.unwrap_or(0.0), note: r.get(7)? }))
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        // A new spool was new before anything came off it, even if it was entered later than that.
        all.sort_by_key(|x| !(x.kind == "open" && x.grams == Some(sp.nominal)));
        // An entry and its reversal cancel out; only what stands is shown.
        let mut kept: Vec<Entry> = Vec::new();
        for x in all.drain(..) {
            match kept.iter_mut().rev().take_while(|k| k.t == x.t).find(|k| x.kind == "use" && k.kind == "use" && k.job == x.job) {
                Some(k) => {
                    k.grams = Some(k.grams.unwrap_or(0.0) + x.grams.unwrap_or(0.0));
                    k.err += x.err;
                    if x.grams > Some(0.0) {
                        k.note = x.note;
                    }
                }
                None => kept.push(x),
            }
        }
        kept.retain(|k| k.kind != "use" || k.grams.unwrap_or(0.0).abs() > 0.004);
        all = kept;
        if let Some((j, g, u)) = part_of(running, spool) {
            if g > 0.0 {
                // What came off before the spool ran out stands before that moment.
                match all.last().filter(|x| x.kind == "empty").map(|x| x.t) {
                    Some(t) => all.insert(all.len() - 1, Entry { t, kind: "use".into(), grams: Some(g), gross: None, err: u, job: Some(j.id), job_g: 0.0, note: j.file.clone() }),
                    None => all.push(Entry { t: Ms::MAX, kind: "live".into(), grams: Some(g), gross: None, err: u, job: Some(j.id), job_g: 0.0, note: format!("{}, printing", j.file) }),
                }
            }
        }

        // First pass: what the scale says about the count.
        let (mut dropped, mut counted, mut odd) = (0.0, 0.0, None);
        let mut last: Option<f64> = None;
        let mut use_ = Uses::default();
        for x in &all {
            match x.kind.as_str() {
                "use" | "live" => use_.add(x.job, x.grams.unwrap_or(0.0)),
                "weigh" => {
                    let gross = x.gross.unwrap_or(0.0);
                    if let Some(before) = last {
                        let (d, c) = (before - gross, use_.total_with(x.job, x.job_g));
                        let ratio = d / c;
                        odd = None;
                        if (0.85..=1.15).contains(&ratio) {
                            dropped += d;
                            counted += c;
                        } else if (d - c).abs() > 15.0 {
                            odd = Some(if c > 1.0 { (ratio - 1.0) * 100.0 } else { 100.0 });
                        }
                    }
                    last = Some(gross);
                    use_.restart(x.job, x.job_g);
                }
                // Too rough to say anything about the count.
                "measure" => {}
                _ => {
                    last = None;
                    use_.restart(None, 0.0);
                }
            }
        }
        let learned = counted >= LEARN_AFTER;
        let factor = if learned { dropped / counted } else { 1.0 };

        // Second pass: the running amount.
        let mut b = Balance { factor, learned, odd, ..Default::default() };
        let mut known: Option<(f64, f64)> = None;
        let mut use_ = Uses::default();
        let mut unsure = 0.0;
        for x in &all {
            let before = b.left;
            let (kind, text) = match x.kind.as_str() {
                "use" | "live" => {
                    use_.add(x.job, x.grams.unwrap_or(0.0));
                    unsure += x.err;
                    (if x.kind == "live" { "live" } else { "use" }, x.note.clone())
                }
                k => {
                    let amount = match x.gross {
                        Some(gross) => sp.reel.map(|r| (gross - r).max(0.0)),
                        None => x.grams,
                    };
                    known = amount.map(|a| (a, x.err + if x.gross.is_some() { sp.reel_err } else { 0.0 }));
                    use_.restart(x.job, x.job_g);
                    unsure = 0.0;
                    if k == "weigh" {
                        b.weighed = Some(x.t);
                    }
                    (match k { "weigh" => "weigh", "empty" => "empty", "measure" => "measure", _ => "open" }, x.note.clone())
                }
            };
            let used = use_.total() * factor;
            b.left = known.map(|(a, _)| a - used);
            b.err = known.map_or(0.0, |(_, err)| err + unsure + used * if learned { LEARNED_ERR } else { COUNT_ERR });
            b.lines.push(Line {
                t: x.t,
                kind,
                text,
                change: match (b.left, before) {
                    (Some(l), Some(p)) => Some(l - p),
                    (Some(l), None) => Some(l),
                    (None, _) if kind == "use" || kind == "live" => Some(-x.grams.unwrap_or(0.0)),
                    _ => None,
                },
                left: b.left.map(|l| l.max(0.0)),
            });
        }
        b.left = b.left.map(|l| l.max(0.0));
        Ok(b)
    }

    // ---- which spool is on which printer

    pub fn loaded(&self, printer: i64) -> Res<Option<i64>> {
        self.db
            .query_row("SELECT spool FROM loadings WHERE printer=?1 AND void=0 ORDER BY t DESC, id DESC LIMIT 1", [printer], |r| r.get(0))
            .optional()
            .map(Option::flatten)
            .map_err(e)
    }

    /// Divides a print's filament over the spools that were on the printer.
    pub fn split(&self, j: &Job) -> Res<Vec<Part>> {
        let first: Option<i64> = self
            .db
            .prepare_cached("SELECT spool FROM loadings WHERE printer=?1 AND void=0 AND job IS NULL AND t<=?2 ORDER BY t DESC, id DESC LIMIT 1")
            .and_then(|mut q| q.query_row(params![j.printer, j.started], |r| r.get(0)).optional())
            .map_err(e)?
            .flatten();
        // A swap during an earlier print also decides what this one started with.
        let earlier: Option<(Ms, Option<i64>)> = self
            .db
            .prepare_cached("SELECT t, spool FROM loadings WHERE printer=?1 AND void=0 AND job IS NOT NULL AND job<>?3 AND t<=?2 ORDER BY t DESC, id DESC LIMIT 1")
            .and_then(|mut q| q.query_row(params![j.printer, j.started, j.id], |r| Ok((r.get(0)?, r.get(1)?))).optional())
            .map_err(e)?;
        let first_t: Option<Ms> = self
            .db
            .prepare_cached("SELECT max(t) FROM loadings WHERE printer=?1 AND void=0 AND job IS NULL AND t<=?2")
            .and_then(|mut q| q.query_row(params![j.printer, j.started], |r| r.get(0)))
            .map_err(e)?;
        let mut on = match earlier {
            Some((t, s)) if first_t.is_none_or(|f| t > f) => s,
            _ => first,
        };
        let mut q = self.db.prepare_cached("SELECT spool, t, mark FROM loadings WHERE printer=?1 AND void=0 AND job=?2 ORDER BY t, id").map_err(e)?;
        let swaps: Vec<(Option<i64>, Ms, Mark)> = q
            .query_map(params![j.printer, j.id], |r| Ok((r.get(0)?, r.get(1)?, mark_of(r.get(2)?).unwrap_or_default())))
            .map_err(e)?
            .collect::<Result<_, _>>()
            .map_err(e)?;
        let density = |s: Option<i64>| -> Res<f64> { s.map_or(Ok(1.24), |s| Ok(self.spool(s)?.feed())) };
        let mut parts: Vec<Part> = Vec::new();
        let mut done = 0.0;
        let mut add = |on: Option<i64>, until: Ms, upto: f64, unsure: f64| {
            let grams = (upto - done).max(0.0);
            done = done.max(upto);
            let Some(spool) = on else { return };
            match parts.iter_mut().find(|p| p.spool == spool) {
                Some(p) => {
                    p.until = until;
                    p.grams += grams;
                    p.unsure += unsure;
                }
                None => parts.push(Part { spool, until, grams, unsure }),
            }
        };
        for (next, t, mark) in swaps {
            let (g, u) = j.grams_at(&mark, density(on)?);
            add(on, t, g, u);
            on = next;
        }
        let (g, u) = j.used(density(on)?);
        add(on, j.ended.unwrap_or(Ms::MAX), g, u);
        Ok(parts)
    }

    /// Makes the ledger agree with a finished print. Writes only what differs, so it is safe to repeat.
    pub fn sync(&self, job: i64) -> Res<bool> {
        self.atomic(|s| {
            let j = s.job(job)?;
            if j.live {
                return Ok(false);
            }
            let want = s.split(&j)?;
            // What is on the ledger now, apart from entries that were already taken back.
            let mut q = s.db.prepare_cached("SELECT spool, t, sum(grams), sum(err) FROM ledger WHERE job=?1 AND kind='use' GROUP BY spool, t HAVING abs(sum(grams))>0.005 OR abs(sum(err))>0.005").map_err(e)?;
            let have: Vec<Part> = q
                .query_map([job], |r| Ok(Part { spool: r.get(0)?, until: r.get(1)?, grams: r.get(2)?, unsure: r.get(3)? }))
                .map_err(e)?
                .collect::<Result<_, _>>()
                .map_err(e)?;
            let mut wrote = false;
            let note = match j.result.as_deref() {
                Some("completed") => j.file.clone(),
                Some(r) => format!("{}, {r}{}", j.file, if j.mark.layer > 0 { format!(" at layer {}", j.mark.layer) } else { String::new() }),
                None => format!("{}, ended", j.file),
            };
            let same = |a: &Part, b: &Part| a.spool == b.spool && (a.grams - b.grams).abs() < 0.005 && (a.unsure - b.unsure).abs() < 0.005;
            for p in have.iter().filter(|p| !want.iter().any(|w| same(p, w))) {
                s.post(p.until, p.spool, "use", Some(-p.grams), None, -p.unsure, Some(job), None, "taken back")?;
                wrote = true;
            }
            for p in want.iter().filter(|p| p.grams > 0.005 || p.unsure > 0.005) {
                if !have.iter().any(|h| same(p, h)) {
                    s.post(p.until, p.spool, "use", Some(p.grams), None, p.unsure, Some(job), None, &note)?;
                    wrote = true;
                }
            }
            Ok(wrote)
        })
    }

    /// Puts a spool on a printer, or takes it off with None.
    pub fn load(&self, t: Ms, printer: i64, spool: Option<i64>, when: When) -> Res<()> {
        self.atomic(|s| {
            if let Some(id) = spool {
                s.spool(id)?;
                let mut q = s.db.prepare_cached("SELECT id, name FROM printers WHERE removed=0 AND id<>?1").map_err(e)?;
                let others: Vec<(i64, String)> = q.query_map([printer], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
                for (other, name) in others {
                    if s.loaded(other)? == spool {
                        if !s.jobs_where("live=1 AND +printer=?1", [other])?.is_empty() {
                            return Err(format!("{name} is printing from that spool."));
                        }
                        s.put(t, other, None, None, None)?;
                    }
                }
                s.db.execute("UPDATE spools SET finished=NULL WHERE id=?1", [id]).map_err(e)?;
            }
            let live = s.jobs_where("live=1 AND +printer=?1", [printer])?.pop();
            let from = match (when, &live) {
                (When::Question(q), _) => {
                    let q = s.question(q)?;
                    s.put(q.t, printer, spool, q.job, q.mark)?;
                    q.t
                }
                // Nothing was chosen yet, so all of this print came from the spool chosen now.
                (When::Now, Some(j)) if !s.split(j)?.is_empty() || spool.is_none() => {
                    s.put(t, printer, spool, Some(j.id), Some(j.mark))?;
                    t
                }
                (_, Some(j)) => {
                    s.db.execute("UPDATE loadings SET void=1 WHERE job=?1", [j.id]).map_err(e)?;
                    s.put(j.started, printer, spool, None, None)?;
                    j.started
                }
                (_, None) => {
                    s.put(t, printer, spool, None, None)?;
                    t
                }
            };
            // Prints after that moment may now belong to another spool.
            for j in s.jobs_where("printer=?1 AND live=0 AND started>=?2 - 7776000000", params![printer, from])? {
                if j.ended.unwrap_or(j.started) >= from {
                    s.sync(j.id)?;
                }
            }
            Ok(())
        })
    }

    fn put(&self, t: Ms, printer: i64, spool: Option<i64>, job: Option<i64>, mark: Option<Mark>) -> Res<()> {
        let mark = mark.map(|m| serde_json::to_string(&m).unwrap_or_default());
        self.db
            .execute("INSERT INTO loadings(printer, spool, t, job, mark) VALUES(?1,?2,?3,?4,?5)", params![printer, spool, t, job, mark])
            .map_err(e)?;
        Ok(())
    }

    // ---- questions about spool changes

    pub fn question(&self, id: i64) -> Res<Question> {
        self.questions()?.into_iter().find(|q| q.id == id).ok_or_else(|| "That question is already answered.".into())
    }

    pub fn questions(&self) -> Res<Vec<Question>> {
        let mut q = self.db.prepare_cached("SELECT id, printer, job, t, mark, kind FROM questions WHERE open=1 ORDER BY t, id").map_err(e)?;
        let rows = q
            .query_map([], |r| Ok(Question { id: r.get(0)?, printer: r.get(1)?, job: r.get(2)?, t: r.get(3)?, mark: mark_of(r.get(4)?), kind: r.get(5)? }))
            .map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    /// Asks once per change: a second sign of the same change only moves its moment.
    pub fn ask(&self, t: Ms, printer: i64, job: Option<i64>, mark: Option<Mark>, kind: &str) -> Res<bool> {
        let json = mark.map(|m| serde_json::to_string(&m).unwrap_or_default());
        let same = self.questions()?.into_iter().find(|q| q.printer == printer && q.job == job && (job.is_none() || q.mark.map(|m| m.layer) == mark.map(|m| m.layer)));
        match same {
            Some(q) => {
                let kind = if q.kind == "runout" { "runout" } else { kind };
                self.db.execute("UPDATE questions SET t=?2, mark=?3, kind=?4 WHERE id=?1", params![q.id, t, json, kind]).map_err(e)?;
                Ok(false)
            }
            // Answered between running out and putting the new filament in.
            None if job.is_some() && self.answered(job, mark)? => Ok(false),
            None => {
                self.db.execute("INSERT INTO questions(printer, job, t, mark, kind) VALUES(?1,?2,?3,?4,?5)", params![printer, job, t, json, kind]).map_err(e)?;
                Ok(true)
            }
        }
    }

    fn answered(&self, job: Option<i64>, mark: Option<Mark>) -> Res<bool> {
        let mut q = self.db.prepare_cached("SELECT mark FROM questions WHERE open=0 AND job=?1").map_err(e)?;
        let marks: Vec<Option<String>> = q.query_map([job], |r| r.get(0)).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        Ok(marks.into_iter().any(|m| mark_of(m).map(|m| m.layer) == mark.map(|m| m.layer)))
    }

    /// `spool` None or unchanged: the same spool went back on.
    pub fn answer(&self, id: i64, spool: Option<i64>) -> Res<()> {
        self.atomic(|s| {
            let q = s.question(id)?;
            // The spool on the printer at that moment, not now.
            let old: Option<i64> = s
                .db
                .query_row("SELECT spool FROM loadings WHERE printer=?1 AND void=0 AND t<=?2 ORDER BY t DESC, id DESC LIMIT 1", params![q.printer, q.t], |r| r.get(0))
                .optional()
                .map_err(e)?
                .flatten();
            if let Some(new) = spool.filter(|n| Some(*n) != old) {
                s.load(q.t, q.printer, Some(new), When::Question(id))?;
                if let (Some(old), "runout") = (old, q.kind.as_str()) {
                    // One moment later, so that the last grams before the change are counted first.
                    s.finish_spool(q.t + 1, old, "Ran out during printing")?;
                }
            }
            s.db.execute("UPDATE questions SET open=0 WHERE id=?1", [id]).map_err(e)?;
            Ok(())
        })
    }

    // ---- settings

    pub fn setting(&self, key: &str) -> Option<String> {
        self.db.query_row("SELECT value FROM settings WHERE key=?1", [key], |r| r.get(0)).ok()
    }

    pub fn set(&self, key: &str, value: &str) -> Res<()> {
        self.db.execute("INSERT INTO settings VALUES(?1,?2) ON CONFLICT(key) DO UPDATE SET value=?2", [key, value]).map_err(e)?;
        Ok(())
    }
}

/// Usage since the last known amount. A print that was running at a weigh-in counts only from there.
#[derive(Default)]
struct Uses {
    jobs: HashMap<Option<i64>, f64>,
    before: Option<(i64, f64)>,
}

impl Uses {
    fn add(&mut self, job: Option<i64>, g: f64) {
        *self.jobs.entry(job).or_default() += g;
    }
    fn restart(&mut self, job: Option<i64>, g: f64) {
        self.jobs.clear();
        self.before = job.map(|j| (j, g));
    }
    fn total(&self) -> f64 {
        self.jobs.iter().map(|(j, g)| match self.before {
            Some((b, start)) if *j == Some(b) => (g - start).max(0.0),
            _ => g.max(0.0),
        }).sum()
    }
    /// The same, plus what a print that is still running had used at this moment.
    fn total_with(&self, job: Option<i64>, g: f64) -> f64 {
        let start = match (job, self.before) {
            (Some(j), Some((b, s))) if j == b => s,
            _ => 0.0,
        };
        self.total() + if job.is_some() { (g - start).max(0.0) } else { 0.0 }
    }
}

pub(crate) fn check_reel(reel: Option<f64>) -> Res<()> {
    match reel {
        Some(r) if !(5.0..=3000.0).contains(&r) => Err("An empty reel usually weighs 100 to 300 g. Check that number.".into()),
        _ => Ok(()),
    }
}

pub fn weight(g: f64) -> String {
    if g >= 1000.0 && g % 100.0 == 0.0 {
        format!("{} kg", g / 1000.0)
    } else {
        format!("{g:.0} g")
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// 100 layers of 1 g each.
    fn info() -> GcodeInfo {
        let mm = 1.0 / gcode::grams(1.0, 1.24, 1.75);
        GcodeInfo { density: Some(1.24), diameter: Some(1.75), total_mm: 100.0 * mm, layer_start_mm: (0..100).map(|n| n as f64 * mm).collect(), ..Default::default() }
    }

    struct Bench { l: Ledger, a: i64, b: i64 }
    fn bench() -> Bench {
        let l = Ledger::in_memory().unwrap();
        l.db.execute("INSERT INTO printers(id,name,host,serial,model,needs_code,added) VALUES(1,'P','h','s','m',0,0)", []).unwrap();
        let a = l.add_spool(1, "A", "PLA", "#000", 1000.0, Some(1000.0), None).unwrap();
        let b = l.add_spool(1, "B", "PLA", "#fff", 1000.0, Some(1000.0), None).unwrap();
        l.load(2, 1, Some(a), When::Now).unwrap();
        Bench { l, a, b }
    }
    impl Bench {
        fn left(&self, s: i64) -> f64 { (self.l.balance(s).unwrap().left.unwrap() * 100.0).round() / 100.0 }
        fn job(&self, start: Ms, layer: u64) -> Job {
            let mut j = Job { printer: 1, uuid: Some(format!("u{start}")), live: true, started: start, file: "x.gcode".into(), ..Default::default() };
            self.l.add_job(&mut j).unwrap();
            j.info = Some(info());
            self.l.save_info(&j).unwrap();
            self.at(&mut j, layer);
            j
        }
        /// At the start of `layer`, so layer - 1 grams are used.
        fn at(&self, j: &mut Job, layer: u64) {
            j.mark = Mark { layer, in_layer: Some(0.0), ..Default::default() };
            self.l.save_job(j).unwrap();
        }
        fn end(&self, j: &mut Job, t: Ms, result: &str) {
            (j.live, j.ended, j.result) = (false, Some(t), Some(result.into()));
            self.l.save_job(j).unwrap();
            self.l.sync(j.id).unwrap();
        }
        fn entries(&self) -> i64 { self.l.db.query_row("SELECT count(*) FROM ledger", [], |r| r.get(0)).unwrap() }
    }

    #[test]
    fn a_print_counts_once_however_often_it_is_reported() {
        let x = bench();
        let mut j = x.job(10, 41);
        assert_eq!(x.left(x.a), 960.0);
        x.end(&mut j, 20, "completed");
        assert_eq!(x.left(x.a), 900.0);
        let n = x.entries();
        for _ in 0..3 { assert!(!x.l.sync(j.id).unwrap()); }
        assert_eq!(x.entries(), n);
        // The same file again is a new print.
        let mut k = x.job(30, 1);
        x.end(&mut k, 40, "completed");
        assert_eq!(x.left(x.a), 800.0);
    }

    #[test]
    fn a_stopped_print_counts_to_where_it_stopped() {
        let x = bench();
        let mut j = x.job(10, 31);
        x.end(&mut j, 20, "stopped");
        assert_eq!(x.left(x.a), 970.0);
    }

    #[test]
    fn a_runout_answered_late_splits_the_print_and_moves_later_prints() {
        let x = bench();
        let mut j = x.job(10, 61);
        assert!(x.l.ask(12, 1, Some(j.id), Some(j.mark), "runout").unwrap());
        assert!(!x.l.ask(13, 1, Some(j.id), Some(j.mark), "swap").unwrap());
        x.end(&mut j, 20, "completed");
        let mut k = x.job(30, 1);
        x.end(&mut k, 40, "completed");
        assert_eq!(x.left(x.a), 800.0);
        let q = x.l.questions().unwrap();
        assert_eq!((q.len(), q[0].kind.as_str()), (1, "runout"));
        x.l.answer(q[0].id, Some(x.b)).unwrap();
        assert_eq!(x.left(x.b), 860.0, "40 g of the first print and all of the second");
        assert_eq!(x.left(x.a), 0.0);
        assert!(x.l.spool(x.a).unwrap().finished.is_some());
        let lines = x.l.balance(x.a).unwrap().lines;
        let empty = lines.iter().find(|l| l.kind == "empty").unwrap();
        assert_eq!(empty.change.unwrap().round(), -940.0, "shows how far the count was off");
        assert!(x.l.answer(q[0].id, Some(x.b)).is_err());
        let n = x.entries();
        x.l.sync(j.id).unwrap();
        x.l.sync(k.id).unwrap();
        assert_eq!(x.entries(), n);
    }

    #[test]
    fn a_new_spool_entered_after_the_print_still_counts_it() {
        let x = bench();
        let mut j = x.job(10, 61);
        x.l.ask(12, 1, Some(j.id), Some(j.mark), "runout").unwrap();
        x.end(&mut j, 20, "completed");
        let c = x.l.add_spool(500, "C", "PLA", "#111", 1000.0, Some(1000.0), None).unwrap();
        x.l.answer(x.l.questions().unwrap()[0].id, Some(c)).unwrap();
        assert_eq!(x.left(c), 960.0);
    }

    #[test]
    fn a_swap_in_a_running_print_shows_at_once() {
        let x = bench();
        let mut j = x.job(10, 21);
        x.l.load(15, 1, Some(x.b), When::Now).unwrap();
        x.at(&mut j, 51);
        assert_eq!((x.left(x.a), x.left(x.b)), (980.0, 970.0));
        x.end(&mut j, 20, "completed");
        assert_eq!((x.left(x.a), x.left(x.b)), (980.0, 920.0));
        // The next print starts with the spool that was put on during this one.
        let mut k = x.job(30, 1);
        x.end(&mut k, 40, "completed");
        assert_eq!((x.left(x.a), x.left(x.b)), (980.0, 820.0));
    }

    #[test]
    fn a_spool_chosen_late_gets_the_whole_print() {
        let x = bench();
        x.l.load(5, 1, None, When::Now).unwrap();
        let mut j = x.job(10, 51);
        x.l.load(15, 1, Some(x.b), When::Now).unwrap();
        assert_eq!((x.left(x.a), x.left(x.b)), (1000.0, 950.0));
        // The wrong one: it was A since the print began.
        x.l.load(16, 1, Some(x.a), When::JobStart).unwrap();
        assert_eq!((x.left(x.a), x.left(x.b)), (950.0, 1000.0));
        x.end(&mut j, 20, "completed");
        assert_eq!((x.left(x.a), x.left(x.b)), (900.0, 1000.0));
    }

    #[test]
    fn weighing_during_a_print_counts_only_the_rest_of_it() {
        let x = bench();
        let mut j = x.job(10, 41);
        x.l.weigh(15, x.a, 700.0, Some(200.0)).unwrap();
        assert_eq!(x.left(x.a), 500.0);
        x.at(&mut j, 51);
        assert_eq!(x.left(x.a), 490.0);
        x.end(&mut j, 20, "completed");
        assert_eq!(x.left(x.a), 440.0);
    }

    #[test]
    fn a_print_moved_to_another_spool_leaves_a_later_weigh_in_alone() {
        let x = bench();
        let mut j = x.job(10, 1);
        x.end(&mut j, 20, "completed");
        x.l.weigh(25, x.a, 1200.0, Some(200.0)).unwrap();
        x.l.ask(9, 1, None, None, "swap").unwrap();
        let q = x.l.questions().unwrap()[0].id;
        x.l.answer(q, Some(x.b)).unwrap();
        assert_eq!((x.left(x.a), x.left(x.b)), (1000.0, 900.0));
    }

    #[test]
    fn the_two_print_example_from_the_design() {
        let x = bench();
        let s = x.l.add_spool(1, "Old", "PLA", "#000", 1000.0, None, None).unwrap();
        x.l.load(5, 1, Some(s), When::Now).unwrap();
        for t in [10, 30] {
            let mut j = x.job(t, 1);
            x.end(&mut j, t + 5, "completed");
        }
        assert_eq!(x.l.balance(s).unwrap().left, None);
        assert!(x.l.weigh(50, s, 512.0, None).is_err(), "needs the reel weight");
        x.l.weigh(50, s, 512.0, Some(200.0)).unwrap();
        assert_eq!(x.left(s), 312.0);
        // The real reel turns out to weigh 190 g.
        x.l.set_reel(s, 190.0).unwrap();
        assert_eq!(x.left(s), 322.0);
    }

    #[test]
    fn a_reel_weight_is_worked_out_from_a_new_spool() {
        let x = bench();
        let b = x.l.weigh(5, x.a, 1180.0, None).unwrap();
        assert_eq!((b.left, x.l.spool(x.a).unwrap().reel), (Some(1000.0), Some(180.0)));
        assert_eq!(b.err, 22.0, "still only as good as the label");
    }

    #[test]
    fn the_scale_teaches_a_correction_within_limits() {
        let x = bench();
        x.l.weigh(5, x.a, 1200.0, Some(200.0)).unwrap();
        for t in [10, 30] {
            let mut j = x.job(t, 1);
            x.end(&mut j, t + 5, "completed");
        }
        // 200 g counted, 210 g gone.
        let b = x.l.weigh(50, x.a, 990.0, None).unwrap();
        assert!(b.learned && (b.factor - 1.05).abs() < 1e-9 && b.odd.is_none());
        let mut j = x.job(60, 1);
        x.end(&mut j, 70, "completed");
        assert_eq!(x.left(x.a), 685.0);
        // 100 g counted, 300 g gone: another print must have been missed, so nothing is learned.
        let b = x.l.weigh(80, x.a, 690.0, None).unwrap();
        assert!(b.odd.is_some() && (b.factor - 1.05).abs() < 1e-9);
        assert_eq!(b.left, Some(490.0));
    }

    #[test]
    fn weighing_twice_in_one_print_learns_only_from_the_part_between() {
        let x = bench();
        let mut j = x.job(10, 11);
        x.l.weigh(12, x.a, 1190.0, Some(200.0)).unwrap();
        x.at(&mut j, 61);
        let b = x.l.weigh(14, x.a, 1140.0, None).unwrap();
        assert_eq!((b.left, b.odd), (Some(940.0), None));
    }

    #[test]
    fn the_ledger_refuses_changes() {
        let x = bench();
        assert!(x.l.db.execute("UPDATE ledger SET grams=1", []).is_err());
        assert!(x.l.db.execute("DELETE FROM ledger", []).is_err());
    }

    #[test]
    fn a_spool_cannot_be_on_two_printers() {
        let x = bench();
        x.l.db.execute("INSERT INTO printers(id,name,host,serial,model,needs_code,added) VALUES(2,'Q','h','t','m',0,0)", []).unwrap();
        x.l.load(5, 2, Some(x.a), When::Now).unwrap();
        assert_eq!((x.l.loaded(1).unwrap(), x.l.loaded(2).unwrap()), (None, Some(x.a)));
        x.l.load(6, 1, Some(x.a), When::Now).unwrap();
        let _j = x.job(10, 5);
        assert!(x.l.load(12, 2, Some(x.a), When::Now).is_err());
    }

    #[test]
    fn estimates_without_the_sliced_file() {
        let gpm = gcode::grams(1.0, 1.24, 1.75);
        let mut j = Job { planned_g: Some(200.0), ..Default::default() };
        let m = Mark { layer: 5, run_mm: 50.0 / gpm, progress: 40.0, ..Default::default() };
        assert_eq!(j.grams_at(&m, 1.24).0.round(), 50.0);
        assert_eq!(j.grams_at(&Mark { gap: true, ..m }, 1.24), (80.0, 10.0));
        j.missed = true;
        j.result = Some("stopped".into());
        assert_eq!(j.used(1.24), (100.0, 100.0));
        j.result = Some("completed".into());
        assert_eq!(j.used(1.24), (200.0, 0.0));
    }
}
