//! The shelf: kinds of reels and what they weigh, amounts measured with a caliper, and a warning
//! when a filament runs low.
use crate::engine::Engine;
use crate::ledger::{check_reel, e, Balance, Ledger, Ms, Res, Spool};
use rusqlite::{params, OptionalExtension, Row};
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::sync::Arc;

/// How far two reels of one kind differ. ELEGOO states 10 g for its own.
const REEL_SPREAD: f64 = 10.0;
/// Grams below which a filament is low, until the user says otherwise.
const LOW: f64 = 200.0;
const DAY: Ms = 24 * 3600 * 1000;

/// Empty reels of 1 kg spools. ELEGOO: its product page. The others: SpoolmanDB (MIT), with the spread found there.
const KNOWN: [(&str, f64, f64); 6] = [
    ("ELEGOO, cardboard", 154.0, 10.0), ("Bambu Lab, reusable", 250.0, 10.0), ("eSUN, cardboard", 170.0, 15.0),
    ("Overture, cardboard", 155.0, 20.0), ("Polymaker, cardboard", 140.0, 10.0), ("SUNLU, plastic", 189.0, 15.0),
];

const INKS: [(&str, &str); 10] = [
    ("#17181c", "Black"), ("#f4f2ea", "White"), ("#8b9097", "Grey"), ("#d2372f", "Red"), ("#ee7d22", "Orange"),
    ("#f2c928", "Yellow"), ("#2f9e58", "Green"), ("#2b62c9", "Blue"), ("#7d4bb8", "Purple"), ("#7a4b2c", "Brown"),
];

/// A kind of reel: what it weighs empty and, for the caliper, its size in mm.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Reel {
    pub id: i64,
    pub name: String,
    pub grams: Option<f64>,
    pub err: f64,
    /// Outside diameter of the reel.
    pub outer: Option<f64>,
    /// Diameter of the core that the filament is wound on.
    pub hub: Option<f64>,
    /// From the rim down to the filament of a full spool.
    pub depth: Option<f64>,
}

fn reel_row(r: &Row) -> rusqlite::Result<Reel> {
    Ok(Reel { id: r.get(0)?, name: r.get(1)?, grams: r.get(2)?, err: r.get(3)?, outer: r.get(4)?, hub: r.get(5)?, depth: r.get(6)? })
}
const REEL: &str = "SELECT id, name, grams, err, outer, hub, depth FROM reels";

/// Grams left and how uncertain that is, from how deep the filament lies below the rim.
///
/// The filament fills a ring. Its width, the filament's diameter and how tightly it is wound are the
/// same on both spools, so only the areas of the two rings count.
pub fn by_depth(full_g: f64, outer: f64, hub: f64, full: f64, now: f64) -> Res<(f64, f64)> {
    if !(60.0..=500.0).contains(&outer) || !(10.0..=outer - 10.0).contains(&hub) {
        return Err("Check the two diameters. A 1 kg reel is usually about 200 mm wide, with a core of 50 to 100 mm.".into());
    }
    let deepest = (outer - hub) / 2.0;
    if !(0.0..deepest).contains(&full) {
        return Err("Check the depth on the full spool: it cannot reach the core.".into());
    }
    if now < full - 1.0 {
        return Err("This spool measures fuller than the full one. Were the two depths swapped?".into());
    }
    if now > deepest + 1.0 {
        return Err(format!("At {now} mm there would be no filament left: the core lies at {deepest:.0} mm. Check the core's diameter."));
    }
    let left = |outer: f64, hub: f64, full: f64, now: f64| {
        let ring = |depth: f64| (outer / 2.0 - depth).powi(2) - (hub / 2.0).powi(2);
        (full_g * ring(now) / ring(full).max(1.0)).clamp(0.0, full_g)
    };
    let g = left(outer, hub, full, now);
    // What a careful hand can be off by: uneven winding, a soft cardboard rim, a core that is hard to reach.
    let off = [left(outer + 1.0, hub, full, now), left(outer, hub + 3.0, full, now), left(outer, hub, full + 1.5, now), left(outer, hub, full, now + 1.5), left(outer, hub, full, now - 1.5)];
    let shift = |x: f64| (x - g).powi(2);
    let err = (shift(off[0]) + shift(off[1]) + shift(off[2]) + shift(off[3]).max(shift(off[4])) + (g * 0.04).powi(2)).sqrt();
    Ok((g, err.max(5.0)))
}

impl Ledger {
    /// Adds what later versions need to a database of an earlier one.
    pub(crate) fn grow(&self) -> Res<()> {
        const TEXT: &str = "TEXT NOT NULL DEFAULT ''";
        let mut q = self.db.prepare("SELECT name FROM pragma_table_info('spools')").map_err(e)?;
        let have: Vec<String> = q.query_map([], |r| r.get(0)).map_err(e)?.collect::<Result<_, _>>().map_err(e)?;
        for (name, kind) in [("variant", TEXT), ("low", "REAL"), ("reel_kind", "INTEGER"), ("brand", TEXT), ("maker", TEXT), ("batch", TEXT), ("nozzle", TEXT), ("bed", TEXT), ("diameter", "REAL NOT NULL DEFAULT 1.75")] {
            if !have.iter().any(|h| h == name) {
                self.db.execute(&format!("ALTER TABLE spools ADD COLUMN {name} {kind}"), []).map_err(e)?;
            }
        }
        if self.setting("reels").is_none() {
            for (name, g, err) in KNOWN {
                self.db.execute("INSERT INTO reels(name, grams, err) VALUES(?1,?2,?3)", params![name, g, err]).map_err(e)?;
            }
            self.set("reels", "1")?;
        }
        Ok(())
    }

    pub fn reels(&self) -> Res<Vec<Reel>> {
        let mut q = self.db.prepare_cached(&format!("{REEL} ORDER BY name COLLATE NOCASE")).map_err(e)?;
        let rows = q.query_map([], reel_row).map_err(e)?;
        rows.collect::<Result<_, _>>().map_err(e)
    }

    pub fn reel_kind(&self, id: i64) -> Res<Reel> {
        self.db.query_row(&format!("{REEL} WHERE id=?1"), [id], reel_row).optional().map_err(e)?.ok_or_else(|| "That kind of reel does not exist.".into())
    }

    /// Adds a kind of reel from the weight of a full spool with its reel.
    pub fn add_reel(&self, name: &str, gross: Option<f64>, nominal: f64) -> Res<i64> {
        if self.reels()?.iter().any(|r| r.name.eq_ignore_ascii_case(name)) {
            return Err(format!("There is already a kind of reel called {name}."));
        }
        let grams = gross.map(|g| g - nominal);
        if grams.is_some_and(|g| !(5.0..=3000.0).contains(&g)) {
            return Err(format!("A full spool weighs its {} of filament and 100 to 300 g for the reel. Check the reading.", crate::ledger::weight(nominal)));
        }
        // Makers fill to about 2%; the reading and the next reel add a little.
        let err = grams.map_or(0.0, |_| (nominal * 0.02).hypot(REEL_SPREAD));
        self.db.execute("INSERT INTO reels(name, grams, err) VALUES(?1,?2,?3)", params![name, grams, err]).map_err(e)?;
        Ok(self.db.last_insert_rowid())
    }

    /// Puts a spool on a kind of reel. A weight that was measured for this very spool stays.
    pub fn use_reel(&self, spool: i64, kind: i64) -> Res<()> {
        let r = self.reel_kind(kind)?;
        let sp = self.spool(spool)?;
        if sp.reel.is_some() && sp.reel_err < r.err {
            self.db.execute("UPDATE spools SET reel_kind=?2 WHERE id=?1", params![spool, kind]).map_err(e)?;
        } else {
            self.db.execute("UPDATE spools SET reel_kind=?2, reel=coalesce(?3, reel), reel_err=CASE WHEN ?3 IS NULL THEN reel_err ELSE ?4 END WHERE id=?1", params![spool, kind, r.grams, r.err]).map_err(e)?;
        }
        Ok(())
    }

    /// One reel of a kind was weighed empty: all others of the kind are now known better.
    /// Returns how many other spools follow it.
    pub fn learn_reel(&self, spool: i64, grams: f64) -> Res<usize> {
        check_reel(Some(grams))?;
        let Some(kind) = self.spool(spool)?.reel_kind else { return Ok(0) };
        self.atomic(|l| {
            l.db.execute("UPDATE reels SET grams=?2, err=?3 WHERE id=?1", params![kind, grams, REEL_SPREAD]).map_err(e)?;
            l.db.execute("UPDATE spools SET reel=?2, reel_err=?3 WHERE reel_kind=?1 AND id<>?4 AND (reel IS NULL OR reel_err>=?3)", params![kind, grams, REEL_SPREAD, spool]).map_err(e)
        })
    }

    /// Records the amount found with a caliper, unless the app already knows it better.
    /// Returns grams, their error, and whether they were recorded.
    pub fn measure(&self, t: Ms, spool: i64, outer: f64, hub: f64, full: f64, now: f64, save: bool) -> Res<(f64, f64, bool)> {
        let sp = self.spool(spool)?;
        let (g, err) = by_depth(sp.nominal, outer, hub, full, now)?;
        let b = self.balance(spool)?;
        let better = b.left.is_some_and(|l| b.err <= err && (l - g).abs() <= b.err + err);
        if !save || better {
            return Ok((g, err, !better));
        }
        self.atomic(|l| {
            let live = l.live_part(spool)?;
            l.post(t, spool, "measure", Some(g), None, err, live.as_ref().map(|x| x.0.id), live.map(|x| x.1), &format!("Measured: {now} mm below the rim, {full} mm on a full spool"))?;
            l.db.execute("UPDATE spools SET finished=NULL WHERE id=?1", [spool]).map_err(e)?;
            if let Some(k) = sp.reel_kind {
                l.db.execute("UPDATE reels SET outer=?2, hub=?3, depth=?4 WHERE id=?1", params![k, outer, hub, full]).map_err(e)?;
            }
            Ok((g, err, true))
        })
    }

    /// "PLA Black", or "PLA Black 2" where that name is taken.
    pub fn free_name(&self, name: &str) -> Res<String> {
        let taken: Vec<String> = self.spools()?.into_iter().map(|s| s.name.to_lowercase()).collect();
        let free = |n: &String| !taken.contains(&n.to_lowercase());
        Ok(std::iter::once(name.to_string()).chain((2..).map(|n| format!("{name} {n}"))).find(free).expect("numbers do not end"))
    }

    /// Below this many grams in total a filament is low. 0: never.
    pub fn usual_low(&self) -> f64 {
        self.setting("low").and_then(|v| v.parse().ok()).unwrap_or(LOW)
    }
}

/// All spools of the same filament: same brand, material, exact type and colour.
#[derive(Debug, Clone, Serialize)]
pub struct Stock {
    pub key: String,
    pub name: String,
    pub color: String,
    /// All of them, the ones on the shelf first.
    pub spools: Vec<i64>,
    /// How many are not used up.
    pub there: usize,
    /// Grams on all spools whose amount is known.
    pub left: f64,
    pub err: f64,
    /// Spools with an unknown amount.
    pub unknown: usize,
    pub low: f64,
    /// The threshold is this filament's own.
    pub own: bool,
    pub level: &'static str,
}

pub fn key_of(s: &Spool) -> String {
    let brand = if s.brand.is_empty() { String::new() } else { format!("|{}", s.brand) };
    format!("{}|{}|{}{brand}", s.material, s.variant, s.color).to_lowercase()
}

fn name_of(s: &Spool) -> String {
    let kind = if s.variant.is_empty() { &s.material } else { &s.variant };
    // The slicer's names begin with the brand already.
    let kind = if s.brand.is_empty() || kind.to_lowercase().starts_with(&s.brand.to_lowercase()) { kind.clone() } else { format!("{} {kind}", s.brand) };
    match INKS.iter().find(|i| i.0.eq_ignore_ascii_case(&s.color)) {
        Some(i) => format!("{kind} {}", i.1),
        // A colour without a name: the first spool's own name, without its number.
        None => {
            let n = s.name.trim_end_matches(|c: char| c.is_ascii_digit());
            if n.len() < s.name.len() && n.ends_with(' ') { n.trim_end().into() } else { s.name.clone() }
        }
    }
}

pub fn stock(usual: f64, spools: &[(Spool, Balance)]) -> Vec<Stock> {
    let mut at: HashMap<String, usize> = HashMap::new();
    let mut all: Vec<Stock> = Vec::new();
    for (s, b) in spools {
        let key = key_of(s);
        let n = *at.entry(key.clone()).or_insert_with(|| {
            all.push(Stock { key, name: name_of(s), color: s.color.clone(), spools: vec![], there: 0, left: 0.0, err: 0.0, unknown: 0, low: usual, own: false, level: "" });
            all.len() - 1
        });
        let g = &mut all[n];
        g.spools.push(s.id);
        if let Some(l) = s.low {
            (g.low, g.own) = (l, true);
        }
        if s.finished.is_none() {
            g.there += 1;
            g.err += b.err;
            match b.left { Some(l) => g.left += l, None => g.unknown += 1 }
        }
    }
    for g in &mut all {
        g.level = if g.there == 0 { "gone" } else if g.unknown == 0 && g.left < g.low { "low" } else { "" };
    }
    all.sort_by_cached_key(|g| (g.there == 0, g.name.to_lowercase()));
    all
}

impl Engine {
    /// All spools with their amounts. They follow from the database alone, so they are worked out
    /// again only when something was written to it.
    pub(crate) fn shelf(&self) -> Res<Arc<Vec<(Spool, Balance)>>> {
        let n = self.led.db.total_changes();
        if let Some((_, all)) = self.shelf_at.borrow().as_ref().filter(|x| x.0 == n) {
            return Ok(all.clone());
        }
        let running = self.led.live_jobs()?;
        let all: Vec<_> = self.led.spools()?.into_iter().map(|s| { let b = self.led.balance_with(&s, &running)?; Ok((s, b)) }).collect::<Res<_>>()?;
        let all = Arc::new(all);
        *self.shelf_at.borrow_mut() = Some((n, all.clone()));
        Ok(all)
    }

    /// What is on one spool; from the shelf if that is still right.
    pub(crate) fn balance(&self, spool: i64) -> Res<Balance> {
        let n = self.led.db.total_changes();
        let kept = self.shelf_at.borrow().as_ref().filter(|x| x.0 == n).and_then(|x| x.1.iter().find(|y| y.0.id == spool).map(|y| y.1.clone()));
        kept.map_or_else(|| self.led.balance(spool), Ok)
    }

    /// Writes one warning for every filament that has become low since the last look, and returns them.
    pub fn check_low(&self, t: Ms) -> Res<Vec<String>> {
        let all = self.shelf()?;
        let mut news = Vec::new();
        for g in stock(self.led.usual_low(), &all) {
            let told = self.led.db.query_row("SELECT 1 FROM told WHERE key=?1", [&g.key], |_| Ok(())).optional().map_err(e)?.is_some();
            let just_gone = || all.iter().any(|(s, _)| g.spools.contains(&s.id) && s.finished.is_some_and(|f| t - f < DAY));
            let low = g.level == "low" || g.level == "gone" && g.low > 0.0 && (told || just_gone());
            if low && !told {
                self.led.db.execute("INSERT INTO told(key, t) VALUES(?1,?2)", params![g.key, t]).map_err(e)?;
                let text = match g.there {
                    0 => format!("{} is used up, and there is no other spool of it", g.name),
                    1 => format!("{} is low: {:.0} g left, and no other spool of it", g.name, g.left),
                    n => format!("{} is low: {:.0} g left on {n} spools together", g.name, g.left),
                };
                self.log(t, "warn", None, &text)?;
                news.push(text);
            // A little above the line, so that one gram more or less does not warn twice.
            } else if told && !low && (g.unknown > 0 || g.left > g.low + 20.0 || g.low == 0.0) {
                self.led.db.execute("DELETE FROM told WHERE key=?1", [&g.key]).map_err(e)?;
            }
        }
        Ok(news)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_depth_gives_the_amount() {
        let at = |now| by_depth(1000.0, 200.0, 80.0, 8.0, now).unwrap();
        assert_eq!(at(8.0).0, 1000.0);
        assert_eq!(at(60.0).0, 0.0);
        // Half of the ring's area lies far outside half of its depth.
        let half = 100.0 - ((92f64.powi(2) + 40f64.powi(2)) / 2.0).sqrt();
        assert!((at(half).0 - 500.0).abs() < 0.01 && half < 34.0);
        assert!((25.0..60.0).contains(&at(half).1), "{}", at(half).1);
        for (o, h, f, n) in [(20.0, 80.0, 8.0, 20.0), (200.0, 195.0, 1.0, 2.0), (200.0, 80.0, 70.0, 20.0), (200.0, 80.0, 30.0, 8.0), (200.0, 80.0, 8.0, 65.0)] {
            assert!(by_depth(1000.0, o, h, f, n).is_err(), "{o} {h} {f} {n}");
        }
    }

    fn add(l: &Ledger, name: &str, variant: &str, left: Option<f64>) -> i64 {
        let id = l.add_spool(1, name, "PLA", "#17181c", 1000.0, left, None).unwrap();
        l.db.execute("UPDATE spools SET variant=?2 WHERE id=?1", params![id, variant]).unwrap();
        id
    }

    #[test]
    fn one_fresh_spool_tells_the_reel_of_a_used_one() {
        let l = Ledger::in_memory().unwrap();
        let (a, b) = (add(&l, "A", "", None), add(&l, "B", "", None));
        let k = l.add_reel("Mine", Some(1160.0), 1000.0).unwrap();
        assert!(l.add_reel("mine", None, 1000.0).is_err() && l.add_reel("Odd", Some(900.0), 1000.0).is_err());
        l.use_reel(a, k).unwrap();
        l.use_reel(b, k).unwrap();
        let x = l.weigh(2, a, 500.0, None).unwrap();
        assert_eq!(x.left, Some(340.0));
        assert!((20.0..30.0).contains(&x.err), "{}", x.err);
        // B is emptied and its reel weighed: A follows, and is known better.
        l.set_reel(b, 150.0).unwrap();
        assert_eq!(l.learn_reel(b, 150.0).unwrap(), 1);
        let x = l.balance(a).unwrap();
        assert_eq!((x.left, x.err), (Some(350.0), 12.0));
        assert_eq!(l.spool(b).unwrap().reel_err, 0.0);
        // A reel that was weighed itself does not follow others.
        l.set_reel(a, 149.0).unwrap();
        l.learn_reel(b, 150.0).unwrap();
        l.use_reel(a, k).unwrap();
        assert_eq!(l.balance(a).unwrap().left, Some(351.0));
    }

    #[test]
    fn a_measured_amount_never_replaces_a_better_one() {
        let l = Ledger::in_memory().unwrap();
        let a = add(&l, "A", "", None);
        let k = l.add_reel("Mine", None, 1000.0).unwrap();
        l.use_reel(a, k).unwrap();
        let (g, err, new) = l.measure(2, a, 200.0, 80.0, 8.0, 30.0, false).unwrap();
        assert!(new && l.balance(a).unwrap().left.is_none(), "only tried");
        l.measure(2, a, 200.0, 80.0, 8.0, 30.0, true).unwrap();
        let b = l.balance(a).unwrap();
        assert_eq!((b.left, b.err), (Some(g), err));
        assert_eq!((b.lines.last().unwrap().kind, l.reel_kind(k).unwrap().depth), ("measure", Some(8.0)));
        l.weigh(3, a, g + 150.0, Some(150.0)).unwrap();
        assert!(!l.measure(4, a, 200.0, 80.0, 8.0, 31.0, true).unwrap().2);
        assert_eq!(l.balance(a).unwrap().err, 2.0);
        // Far from the count: then the count is wrong.
        assert!(l.measure(5, a, 200.0, 80.0, 8.0, 50.0, true).unwrap().2);
    }

    #[test]
    fn a_filament_is_low_once_and_all_its_spools_count() {
        let en = Engine::new(Ledger::in_memory().unwrap(), None).unwrap();
        let l = &en.led;
        let a = add(l, "PLA Black", "", Some(150.0));
        let b = add(l, "PLA Black 2", "", Some(1000.0));
        add(l, "Silk", "PLA Silk", Some(1000.0));
        assert_eq!((l.free_name("PLA black").unwrap(), l.free_name("New").unwrap()), ("PLA black 3".into(), "New".into()));
        assert!(en.check_low(10).unwrap().is_empty(), "the second spool is in reserve");
        l.finish_spool(20, b, "").unwrap();
        assert_eq!(en.check_low(21).unwrap(), ["PLA Black is low: 150 g left, and no other spool of it"]);
        assert!(en.check_low(22).unwrap().is_empty());
        let c = add(l, "PLA Black 3", "", Some(1000.0));
        assert!(en.check_low(23).unwrap().is_empty());
        l.finish_spool(24, c, "").unwrap();
        l.finish_spool(24, a, "").unwrap();
        assert_eq!(en.check_low(25).unwrap(), ["PLA Black is used up, and there is no other spool of it"]);
        assert!(en.check_low(26 + 2 * DAY).unwrap().is_empty());
        // Its own line, and none at all.
        l.set("low", "0").unwrap();
        l.db.execute("UPDATE spools SET low=1500 WHERE variant='PLA Silk'", []).unwrap();
        assert_eq!(en.check_low(30).unwrap(), ["PLA Silk Black is low: 1000 g left, and no other spool of it"]);
    }

    #[test]
    fn an_older_database_gets_the_new_columns() {
        let dir = std::env::temp_dir().join(format!("buddy-old-{}", std::process::id()));
        let _ = std::fs::remove_file(&dir);
        let db = rusqlite::Connection::open(&dir).unwrap();
        db.execute_batch("CREATE TABLE spools(id INTEGER PRIMARY KEY, name TEXT NOT NULL, material TEXT NOT NULL, color TEXT NOT NULL, nominal REAL NOT NULL, density REAL NOT NULL, reel REAL, reel_err REAL NOT NULL DEFAULT 0, added INTEGER NOT NULL, finished INTEGER);
            INSERT INTO spools VALUES(1,'S','PLA','#000',1000,1.24,NULL,0,1,NULL);").unwrap();
        drop(db);
        for _ in 0..2 {
            let l = Ledger::open(&dir).unwrap();
            let s = l.spool(1).unwrap();
            assert_eq!((s.name.as_str(), s.variant.as_str(), s.low, s.reel_kind), ("S", "", None, None));
            assert_eq!((s.brand.as_str(), s.diameter, s.feed()), ("", 1.75, s.density));
            assert_eq!(l.reels().unwrap().len(), KNOWN.len());
        }
        let _ = std::fs::remove_file(&dir);
    }
}
