//! Looking after a printer: a maintenance schedule, its firmware, and careful orders for diagnosis.
use crate::app::{now, App};
use crate::engine::{num, Engine, Link, Live};
use crate::ledger::{e, Ledger, Ms, Res};
use buddy_recorder::protocol::{self, Order};
use buddy_recorder::session::Command;
use rusqlite::{params, OptionalExtension};
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const DAY: f64 = 86_400_000.0;
const HOUR: f64 = 3_600_000.0;
/// From this part of an interval on, a task is shown as coming up.
const SOON: f64 = 0.9;
/// Heat that was turned on here is turned off again after this time.
pub const HEAT_FOR: Ms = 15 * 60_000;
/// Room between the nozzle and the plate that every move keeps, in mm.
const ROOM: f64 = 5.0;

/// Name, how to do it, printing hours, days.
const USUAL: [(&str, &str, Option<f64>, Option<f64>); 9] = [
    ("Clean the build plate", "Wash it with warm water and dish soap, and dry it well. Do not touch the print surface afterwards.", Some(40.0), None),
    ("Clean and check the nozzle", "Remove residue while the nozzle is still warm, with a tool and not with your fingers. Replace it if it is bent, or if walls stay rough after cleaning.", Some(100.0), None),
    ("Wipe and grease the X and Y rods", "Switch the printer off. Wipe the rods with a lint-free cloth, put on a thin film of white lithium grease, and spread it by moving the print head by hand.", Some(250.0), Some(90.0)),
    ("Grease the Z lead screws", "Switch the printer off. Wipe off the old grease and put a little new grease on the threads. It spreads when the plate moves up and down.", Some(250.0), Some(90.0)),
    ("Check the belts", "Switch the printer off. Move the print head by hand: it should glide evenly, and both belts should feel equally tight.", Some(250.0), Some(90.0)),
    ("Clean the fans", "Switch the printer off. Remove dust from the fans and their grilles with a soft brush.", Some(250.0), Some(90.0)),
    ("Check the cutter and the extruder", "The cutter's lever should spring back by itself. Brush filament dust off the extruder gears.", Some(250.0), Some(90.0)),
    ("Replace the air filter", "The filter sits behind the cover of the exhaust fan.", None, Some(90.0)),
    ("Run the printer's self-check", "On the printer's screen: Settings, Calibration, One-click Self-check. Clear the plate first. Also do this after you moved the printer or changed the nozzle.", Some(500.0), Some(180.0)),
];

/// For a printer whose build the app does not know: what holds for all of them.
const USUAL_OTHER: [(&str, &str, Option<f64>, Option<f64>); 8] = [
    USUAL[0],
    USUAL[1],
    ("Clean and grease the guides", "Switch the printer off. Wipe the rails or rods with a lint-free cloth, and put on a little of the grease or oil that the printer's maker names.", Some(250.0), Some(90.0)),
    USUAL[3],
    USUAL[4],
    USUAL[5],
    ("Check the extruder", "Brush filament dust off the extruder gears, and check that the screws of the print head are tight.", Some(250.0), Some(90.0)),
    ("Check the first layer", "Print a first layer test. If it is uneven, measure the bed again and set the Z offset. Also do this after you moved the printer or changed the nozzle.", Some(500.0), Some(180.0)),
];

/// What an order turned on, until when: time, nozzle, bed.
pub type Heat = (Ms, f64, f64);

pub(crate) fn grow(l: &Ledger) -> Res<()> {
    l.db.execute_batch("CREATE TABLE IF NOT EXISTS care(id INTEGER PRIMARY KEY, printer INTEGER NOT NULL, name TEXT NOT NULL, how TEXT NOT NULL DEFAULT '', hours REAL, days REAL, done INTEGER, told INTEGER NOT NULL DEFAULT 0)").map_err(e)
}

/// The Centauri Carbon 2 keeps this many prints on its list (seen on two printers), and Klipper is asked for as many.
const LISTED: usize = 50;

/// Version numbers such as 02.02.00.03.
fn version(s: &str) -> Option<Vec<u32>> {
    let v: Option<Vec<u32>> = s.split('.').map(|x| x.parse().ok()).collect();
    v.filter(|v| v.len() == 4)
}

/// The mark in the names of firmware files for this model.
fn family(model: &str) -> Option<&'static str> {
    if model.contains("Centauri Carbon 2") { Some("cc2") } else if model.contains("Centauri 2") { Some("c2") } else { None }
}

/// The newest version among file names such as cc2-02.02.00.03-<sum>-release-abroad.zip.sig.
fn newest(names: &[&str], family: &str) -> Option<String> {
    names.iter().filter_map(|n| {
        let mut p = n.split('-');
        let (f, v) = (p.next()?, p.next()?);
        (f == family && n.contains("-release-abroad")).then(|| version(v).map(|k| (k, v.to_string())))?
    }).max().map(|x| x.1)
}

/// Hours of `spans` after `since`. Spans that overlap count once.
fn hours(spans: &[(Ms, Ms)], since: Ms) -> f64 {
    let (mut sum, mut end) = (0, since);
    for (a, b) in spans {
        sum += (b - (*a).max(end)).max(0);
        end = end.max(*b);
    }
    sum as f64 / HOUR
}

fn every(a: &Value, k: &str, most: f64) -> Res<Option<f64>> {
    match &a[k] {
        Value::Null => Ok(None),
        v => v.as_f64().filter(|n| (1.0..=most).contains(n)).map(Some).ok_or_else(|| format!("Give the {k} as a number from 1 to {most:.0}, or leave them empty.")),
    }
}

impl Engine {
    /// When the printer was printing, oldest first.
    fn spans(&self, printer: i64, t: Ms) -> Res<Vec<(Ms, Ms)>> {
        let db = &self.led.db;
        // Counting needs only the index; reading thousands of prints each second would not.
        let key: String = db
            .prepare_cached("SELECT (SELECT count(*)||' '||coalesce(max(id),0) FROM jobs WHERE printer=?1)||' '||(SELECT coalesce(group_concat(id),'') FROM jobs WHERE +printer=?1 AND live=1)||' '||(SELECT count(*)||' '||coalesce(max(rowid),0) FROM past WHERE printer=?1)")
            .and_then(|mut q| q.query_row([printer], |r| r.get(0)))
            .map_err(e)?;
        let mut kept = self.spans_at.borrow_mut();
        let old = kept.entry(printer).or_default();
        if old.0 != key {
            let mut q = db.prepare_cached("SELECT started, coalesce(json_extract(data,'$.ended'), started) FROM jobs WHERE printer=?1 AND live=0 UNION ALL SELECT started, ended FROM past WHERE printer=?1 ORDER BY 1").map_err(e)?;
            let r = q.query_map([printer], |r| Ok((r.get(0)?, r.get(1)?))).map_err(e)?;
            *old = (key, r.collect::<Result<_, _>>().map_err(e)?);
        }
        let mut all = old.1.clone();
        let mut q = db.prepare_cached("SELECT started FROM jobs WHERE +printer=?1 AND live=1").map_err(e)?;
        for s in q.query_map([printer], |r| r.get::<_, Ms>(0)).map_err(e)? {
            all.push((s.map_err(e)?, t));
        }
        all.sort_by_key(|x| x.0);
        Ok(all)
    }

    /// The schedule of one printer. The first time, it is filled with the usual tasks.
    fn tasks(&self, printer: i64, t: Ms) -> Res<Vec<Value>> {
        let mark = format!("care {printer}");
        if self.led.setting(&mark).is_none() {
            let usual = if self.printer(printer)?.kind.known() { &USUAL[..] } else { &USUAL_OTHER[..] };
            for (name, how, hours, days) in usual {
                self.led.db.execute("INSERT INTO care(printer, name, how, hours, days) VALUES(?1,?2,?3,?4,?5)", params![printer, name, how, hours, days]).map_err(e)?;
            }
            self.led.set(&mark, "yes")?;
        }
        let spans = self.spans(printer, t)?;
        let mut q = self.led.db.prepare_cached("SELECT id, name, how, hours, days, done, told FROM care WHERE printer=?1 ORDER BY id").map_err(e)?;
        let rows = q.query_map([printer], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<f64>>(3)?, r.get::<_, Option<f64>>(4)?, r.get::<_, Option<Ms>>(5)?, r.get::<_, bool>(6)?))).map_err(e)?;
        rows.map(|r| {
            let (id, name, how, h, d, done, told) = r.map_err(e)?;
            let since = done.map(|x| (hours(&spans, x), (t - x).max(0) as f64 / DAY));
            // Whichever comes first.
            let part = since.map(|(a, b)| h.map_or(0.0, |h| a / h).max(d.map_or(0.0, |d| b / d)));
            let level = match part { None => "unknown", Some(p) if p >= 1.0 => "due", Some(p) if p >= SOON => "soon", _ => "ok" };
            Ok(json!({"id": id, "name": name, "how": how, "hours": h, "days": d, "done": done, "told": told, "ran": since.map(|s| s.0), "ago": since.map(|s| s.1), "part": part, "level": level}))
        }).collect()
    }

    pub(crate) fn care_due(&self, printer: i64, t: Ms) -> Res<usize> {
        Ok(self.tasks(printer, t)?.iter().filter(|x| x["level"] == "due").count())
    }

    /// Remembers what the printer itself says about its prints: a total where it has one, else the sum of
    /// the prints on its list.
    pub fn keep_record(&self, id: i64, r: &Value) -> Res<()> {
        let list = r["history_task_list"].as_array().map_or(&[][..], Vec::as_slice);
        let ended: Vec<(Ms, Ms)> = list.iter().filter_map(|h| Some((h["begin_time"].as_i64()?, h["end_time"].as_i64()?))).filter(|(a, b)| *a > 0 && b >= a).collect();
        let total = num(&r["total_secs"]);
        if ended.is_empty() && total.is_none() {
            return Ok(());
        }
        let v = json!({
            "secs": total.unwrap_or_else(|| ended.iter().map(|(a, b)| b - a).sum::<Ms>() as f64), "prints": r["total_prints"].as_u64().unwrap_or(ended.len() as u64),
            // A full list lets go of its oldest print with every new one.
            "whole": total.is_some(), "full": total.is_none() && list.len() >= LISTED,
            "from": ended.iter().map(|x| x.0).min().filter(|_| total.is_none()).map(|t| t * 1000),
        });
        self.led.set(&format!("record {id}"), &v.to_string())
    }

    /// How long the printer has printed: by its own record, by what the app knows, and by the total that
    /// the user read off the printer and that the app counts on from.
    fn print_hours(&self, id: i64, spans: &[(Ms, Ms)]) -> Value {
        let record: Option<Value> = self.led.setting(&format!("record {id}")).and_then(|v| serde_json::from_str(&v).ok());
        let read: Option<(f64, Ms)> = self.led.setting(&format!("hours {id}")).and_then(|v| serde_json::from_str(&v).ok());
        json!({
            "record": record, "known": hours(spans, 0),
            "total": read.map(|(h, t)| json!({"hours": h + hours(spans, t), "read": h, "t": t})),
        })
    }

    /// Keeps the total that the printer shows, or forgets it.
    fn set_hours(&self, a: &Value, t: Ms) -> Res<Value> {
        let p = self.printer(a["printer"].as_i64().ok_or("Which printer?")?)?;
        let key = format!("hours {}", p.id);
        match &a["hours"] {
            Value::Null => self.led.set(&key, "")?,
            v => {
                let h = v.as_f64().filter(|h| (0.0..=200_000.0).contains(h)).ok_or("Give the hours as a number, such as 412.")?;
                self.led.set(&key, &json!([h, t]).to_string())?;
                self.log(t, "care", Some(p.id), &format!("total print hours of the printer noted: {h} h"))?;
            }
        }
        Ok(Value::Null)
    }

    /// Installed, newest known, and whether that is newer.
    fn firmware(&self, id: i64, model: &str) -> (Option<String>, Option<String>, bool) {
        let have = self.live.get(&id).map(|l| l.firmware.clone()).filter(|f| !f.is_empty()).or_else(|| self.led.setting(&format!("firmware {id}")));
        let latest = family(model).and_then(|f| self.led.setting(&format!("fw {f}")));
        let newer = match (have.as_deref().and_then(version), latest.as_deref().and_then(version)) { (Some(a), Some(b)) => b > a, _ => false };
        (have, latest, newer)
    }

    /// Remembers the version, and writes a line when it has changed.
    pub(crate) fn saw_firmware(&self, id: i64, t: Ms, v: &str) -> Res<()> {
        let key = format!("firmware {id}");
        let old = self.led.setting(&key);
        if old.as_deref() != Some(v) {
            self.led.set(&key, v)?;
            if let Some(old) = old {
                self.log(t, "care", Some(id), &format!("firmware changed from {old} to {v}"))?;
            }
        }
        Ok(())
    }

    /// Remembers when the printer last levelled, tuned or checked itself outside a print.
    pub(crate) fn saw_own_check(&mut self, id: i64, t: Ms) -> Res<()> {
        let l = self.live.entry(id).or_default();
        let s = l.tracker.state()["machine_status"]["status"].as_i64();
        if std::mem::replace(&mut l.doing, s) != s {
            if let Some(n) = s.filter(|n| (5..=8).contains(n)) {
                self.led.set(&format!("own {id} {n}"), &t.to_string())?;
            }
        }
        Ok(())
    }

    /// Everything on the Maintenance screen.
    pub fn care(&self, id: i64, t: Ms) -> Res<Value> {
        let p = self.printer(id)?;
        let empty = Live::default();
        let live = self.live.get(&id).unwrap_or(&empty);
        let s = live.tracker.state();
        let spans = self.spans(id, t)?;
        let first = spans.first().map(|x| x.0);
        let own: Vec<Value> = [(5, "Bed levelling"), (7, "Vibration test"), (6, "Temperature tuning"), (8, "Self-check")].iter()
            .map(|(n, name)| json!({"name": name, "t": self.led.setting(&format!("own {id} {n}")).and_then(|t| t.parse::<Ms>().ok()), "now": live.link == Link::Connected && s["machine_status"]["status"] == *n})).collect();
        let (have, latest, newer) = self.firmware(id, &p.model);
        let fan = |k: &str| num(&s["fans"][k]["speed"]).map(|v| (v / 255.0 * 100.0).round());
        let at = |k: &str| num(&s["gcode_move"][k]).or_else(|| num(&s["gcode_move_inf"][k]));
        Ok(json!({
            "tasks": self.tasks(id, t)?, "first": first, "own": own, "printed": self.print_hours(id, &spans),
            "firmware": {"have": have, "latest": latest, "newer": newer, "known": family(&p.model).is_some(), "checked": self.led.setting("fw checked").and_then(|x| x.parse::<Ms>().ok())},
            "at": [at("x"), at("y"), at("z")], "homed": homed(s), "usb": s["external_device"]["u_disk"],
            "fans": [fan("heater_fan"), fan("controller_fan")],
            "disk": live.disk, "limits": crate::connect::limits(&p, live), "blocked": self.may_order(id).err(), "heat": self.hot.get(&id).map(|h| h.0),
        }))
    }

    /// Orders are for a printer that stands still, or they would spoil a print.
    fn may_order(&self, id: i64) -> Res<()> {
        let l = self.live.get(&id).filter(|l| l.link == Link::Connected).ok_or("The printer is not connected.")?;
        let kind = self.printer(id)?.kind;
        if kind == crate::connect::Kind::Bambu {
            return Err("The app only reads from printers of Bambu Lab. Use the printer's own screen.".into());
        }
        if !kind.obeys() {
            return Err("PrusaLink lets no other program move, heat or light the printer. Use the printer's own screen.".into());
        }
        if l.tracker.active_job().is_some() {
            return Err("The printer is printing. The controls work when it is ready.".into());
        }
        if self.sends.get(&id).is_some_and(|s| s.problem.is_none()) {
            return Err("A file is on its way to the printer.".into());
        }
        match l.tracker.state()["machine_status"]["status"].as_i64() {
            Some(1) => Ok(()),
            Some(n) => Err(format!("The printer is busy: {}.", protocol::status_name(n))),
            None => Err("The printer has not said yet what it is doing.".into()),
        }
    }

    fn check_order(&self, id: i64, o: &Order) -> Res<()> {
        self.may_order(id)?;
        let live = &self.live[&id];
        let s = live.tracker.state();
        let max = crate::connect::limits(&self.printer(id)?, live).ok_or("The printer has not said yet how far it can move and how hot it may get.")?;
        let at = |k: &str| num(&s["gcode_move"][k]).or_else(|| num(&s["gcode_move_inf"][k]));
        match o {
            Order::Home => Ok(()),
            Order::Move(axis, by) => {
                let k = axis.to_string();
                if !"xyz".contains(*axis) || !(0.1..=50.0).contains(&by.abs()) {
                    return Err("Move X, Y or Z by 0.1 to 50 mm.".into());
                }
                // Without all three, the printer does not know where the plate is.
                if !"xyz".chars().all(|c| homed(s).contains(c)) {
                    return Err("Home the axes first, so that the printer knows where they are.".into());
                }
                let (Some(from), Some(z)) = (at(&k), at("z")) else { return Err("The printer does not report its position.".into()) };
                if *axis != 'z' && z < ROOM {
                    return Err(format!("The nozzle is close to the plate. Move Z up to at least {ROOM:.0} mm first."));
                }
                let to = from + by;
                let [a, most] = match axis { 'x' => max.x, 'y' => max.y, _ => max.z };
                let least = if *axis == 'z' { a.max(ROOM) } else { a };
                if (*by < 0.0 && to < least) || (*by > 0.0 && to > most) {
                    return Err(format!("{} is at {from:.0} mm. It may go from {least:.0} to {most:.0} mm.", k.to_uppercase()));
                }
                Ok(())
            }
            Order::Heat { nozzle, bed } => {
                if nozzle.is_some_and(|n| !(0.0..=max.nozzle).contains(&n)) || bed.is_some_and(|b| !(0.0..=max.bed).contains(&b)) {
                    return Err(format!("Give up to {:.0} °C for the nozzle and up to {:.0} °C for the bed.", max.nozzle, max.bed));
                }
                Ok(())
            }
            Order::Fan(name, part) => if ["fan", "aux_fan", "box_fan"].contains(&name.as_str()) && *part <= 100 { Ok(()) } else { Err("Give a fan and 0 to 100%.".into()) },
        }
    }

    /// Heat that has been on for long enough, or that the app leaves behind when it ends.
    fn heat_to_end(&mut self, t: Ms, all: bool) -> Vec<(i64, Order)> {
        let mut out = Vec::new();
        for (id, (until, nozzle, bed)) in self.hot.clone() {
            let Some(l) = self.live.get(&id) else { continue };
            // A print brings its own temperatures.
            if l.tracker.active_job().is_some() {
                self.hot.remove(&id);
            } else if (t >= until || all) && self.may_order(id).is_ok() {
                let s = l.tracker.state();
                // Only what is still as it was set here; the rest was changed at the printer.
                let ours = |k: &str, set: f64| (set > 0.0 && num(&s[k]["target"]).is_none_or(|x| (x - set).abs() < 1.0)).then_some(0.0);
                let o = Order::Heat { nozzle: ours("extruder", nozzle), bed: ours("heater_bed", bed) };
                self.hot.remove(&id);
                if !matches!(o, Order::Heat { nozzle: None, bed: None }) {
                    let _ = self.log(t, "care", Some(id), if all { "heat turned off, because the app ends" } else { "heat turned off after 15 minutes" });
                    out.push((id, o));
                }
            }
        }
        out
    }

    /// Writes one line for everything that has become due, and for new firmware, and returns them.
    pub fn check_care(&self, t: Ms) -> Res<Vec<String>> {
        let mut news = Vec::new();
        for p in self.printers()? {
            for x in self.tasks(p.id, t)?.iter().filter(|x| x["level"] == "due" && x["told"] == false) {
                self.led.db.execute("UPDATE care SET told=1 WHERE id=?1", [x["id"].as_i64()]).map_err(e)?;
                let text = format!("maintenance is due: {}", x["name"].as_str().unwrap_or(""));
                self.log(t, "care", Some(p.id), &text)?;
                news.push(format!("{}: {text}", p.name));
            }
            if let (_, Some(latest), true) = self.firmware(p.id, &p.model) {
                let key = format!("fw told {}", p.id);
                if self.led.setting(&key).as_ref() != Some(&latest) {
                    self.led.set(&key, &latest)?;
                    let text = format!("new firmware is out: {latest}");
                    self.log(t, "care", Some(p.id), &text)?;
                    news.push(format!("{}: {text}", p.name));
                }
            }
        }
        Ok(news)
    }

    /// Changes to the schedule. None if `name` is not one of them.
    pub(crate) fn care_call(&self, name: &str, a: &Value, t: Ms) -> Option<Res<Value>> {
        Some(match name {
            "care_done" => self.care_done(a, t),
            "care_start" => self.care_start(a, t),
            "care_save" => self.care_save(a),
            "care_hours" => self.set_hours(a, t),
            "care_remove" => self.care_task(a).and_then(|(id, ..)| self.led.db.execute("DELETE FROM care WHERE id=?1", [id]).map_err(e)).map(|_| Value::Null),
            "firmware_files" => self.firmware_files(a, t),
            _ => return None,
        })
    }

    fn care_task(&self, a: &Value) -> Res<(i64, i64, String)> {
        self.led.db.query_row("SELECT id, printer, name FROM care WHERE id=?1", [a["task"].as_i64()], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?))).optional().map_err(e)?.ok_or_else(|| "That task does not exist.".into())
    }

    fn care_done(&self, a: &Value, t: Ms) -> Res<Value> {
        let (id, printer, name) = self.care_task(a)?;
        let at = a["t"].as_i64().unwrap_or(t);
        if at > t || at < t - 20 * 366 * DAY as Ms {
            return Err("Give a day that is not in the future.".into());
        }
        self.led.db.execute("UPDATE care SET done=?2, told=0 WHERE id=?1", [id, at]).map_err(e)?;
        self.log(t, "care", Some(printer), &format!("maintenance done{}: {name}", if a["t"].is_null() { String::new() } else { format!(" on {}", crate::engine::local(at).format("%Y-%m-%d")) }))?;
        Ok(Value::Null)
    }

    /// Counts everything from now on whose last time is not known.
    fn care_start(&self, a: &Value, t: Ms) -> Res<Value> {
        let p = self.printer(a["printer"].as_i64().unwrap_or(-1))?;
        self.tasks(p.id, t)?;
        let n = self.led.db.execute("UPDATE care SET done=?2, told=0 WHERE printer=?1 AND done IS NULL", [p.id, t]).map_err(e)?;
        if n > 0 {
            self.log(t, "care", Some(p.id), &format!("{n} maintenance tasks are counted from now on"))?;
        }
        Ok(Value::Null)
    }

    /// Changes a task, or adds one of the user's own when no task is given.
    fn care_save(&self, a: &Value) -> Res<Value> {
        let word = |k: &str, most: usize| a[k].as_str().map(str::trim).filter(|s| s.chars().count() <= most).unwrap_or("").to_string();
        let name = word("name", 80);
        if name.is_empty() {
            return Err("Give the task a name of up to 80 letters.".into());
        }
        let (h, d) = (every(a, "hours", 100_000.0)?, every(a, "days", 3650.0)?);
        if h.is_none() && d.is_none() {
            return Err("Give the hours of printing, the days, or both.".into());
        }
        if a["task"].is_null() {
            let p = self.printer(a["printer"].as_i64().unwrap_or(-1))?;
            // The usual tasks come first, also when the first change is a new one.
            self.tasks(p.id, now())?;
            self.led.db.execute("INSERT INTO care(printer, name, how, hours, days, done) VALUES(?1,?2,?3,?4,?5,?6)", params![p.id, name, word("how", 500), h, d, now()]).map_err(e)?;
        } else {
            let (id, ..) = self.care_task(a)?;
            self.led.db.execute("UPDATE care SET name=?2, how=?3, hours=?4, days=?5, told=0 WHERE id=?1", params![id, name, word("how", 500), h, d]).map_err(e)?;
        }
        Ok(Value::Null)
    }

    /// Takes the names of the files in the firmware archive.
    fn firmware_files(&self, a: &Value, t: Ms) -> Res<Value> {
        let names: Vec<&str> = a["names"].as_array().into_iter().flatten().filter_map(Value::as_str).take(5000).collect();
        let found: Vec<_> = ["cc2", "c2"].into_iter().filter_map(|f| Some((f, newest(&names, f)?))).collect();
        if found.is_empty() {
            return Err("The list of firmware could not be read.".into());
        }
        for (f, v) in found {
            self.led.set(&format!("fw {f}"), &v)?;
        }
        self.led.set("fw checked", &t.to_string())?;
        Ok(Value::Null)
    }
}

fn homed(s: &Value) -> &str {
    s["tool_head"]["homed_axes"].as_str().or(s["toolhead"]["homed_axes"].as_str()).unwrap_or("")
}

impl App {
    /// Sends one order for diagnosis and waits for the printer's answer.
    pub(crate) fn order(&self, printer: i64, o: Order) -> Res<Value> {
        let ask = self.asks().get(&printer).cloned().ok_or("The printer is not connected.")?;
        {
            let mut en = self.engine();
            en.check_order(printer, &o)?;
            if let Order::Heat { nozzle, bed } = &o {
                // Before the order goes out, so that no failure in between leaves the heat on.
                let was = en.hot.get(&printer).copied().unwrap_or((0, 0.0, 0.0));
                let h = (now() + HEAT_FOR, nozzle.unwrap_or(was.1), bed.unwrap_or(was.2));
                if h.1 > 0.0 || h.2 > 0.0 { en.hot.insert(printer, h) } else { en.hot.remove(&printer) };
            }
            en.live.get_mut(&printer).ok_or("The printer is not connected.")?.answer = None;
        }
        let method = o.method();
        let wait = Duration::from_secs(match o { Order::Home => 90, Order::Move(..) => 30, _ => 6 });
        let gone = |_| "The connection to the printer is gone.".to_string();
        ask.send(Command::Order(o)).map_err(gone)?;
        let until = Instant::now() + wait;
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
            let mut en = self.engine();
            let l = en.live.get_mut(&printer).filter(|l| l.link == Link::Connected).ok_or("The connection to the printer is gone.")?;
            if let Some((_, r)) = l.answer.take_if(|a| a.0 == method) {
                return match r["error_code"].as_i64().unwrap_or(0) {
                    0 => { ask.send(Command::Ask(protocol::GET_STATUS, json!({}))).map_err(gone)?; Ok(Value::Null) }
                    _ => Err(format!("The printer did not do it: {}.", protocol::why(&r))),
                };
            }
        }
        Err("The printer did not answer. Look at it before you try again.".into())
    }

    pub(crate) fn order_from(&self, a: &Value) -> Res<Value> {
        let printer = a["printer"].as_i64().ok_or("Which printer?")?;
        let o = match a["order"].as_str() {
            Some("home") => Order::Home,
            Some("move") => Order::Move(a["axis"].as_str().and_then(|x| x.chars().next()).unwrap_or('?'), a["by"].as_f64().unwrap_or(0.0)),
            Some("heat") if a["nozzle"].is_number() || a["bed"].is_number() => Order::Heat { nozzle: a["nozzle"].as_f64(), bed: a["bed"].as_f64() },
            Some("fan") => Order::Fan(a["fan"].as_str().unwrap_or("").into(), a["part"].as_u64().unwrap_or(101).min(101) as u8),
            _ => return Err("That is not an order.".into()),
        };
        self.order(printer, o)
    }

    /// The Maintenance screen is open: also ask for the storage, once a minute.
    pub(crate) fn care_view(&self, printer: i64) -> Res<Value> {
        let t = now();
        let mut en = self.engine();
        let v = en.care(printer, t)?;
        let Some(l) = en.live.get_mut(&printer).filter(|l| l.link == Link::Connected && t - l.disk_asked > 60_000) else { return Ok(v) };
        l.disk_asked = t;
        drop(en);
        if let Some(ask) = self.asks().get(&printer) {
            let _ = ask.send(Command::Ask(protocol::GET_DISK, json!({"storage_media": "local"})));
        }
        Ok(v)
    }

    pub(crate) fn cool_down(&self, all: bool) {
        let orders = self.engine().heat_to_end(now(), all);
        for (id, o) in orders {
            if let Some(ask) = self.asks().get(&id) {
                let _ = ask.send(Command::Order(o));
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn hours_count_overlapping_prints_once() {
        let h = HOUR as Ms;
        let s = [(0, 2 * h), (h, 3 * h), (5 * h, 6 * h)];
        assert_eq!((hours(&s, -1), hours(&s, h), hours(&s, 4 * h), hours(&s, 9 * h)), (4.0, 3.0, 1.0, 0.0));
    }

    #[test]
    fn the_newest_firmware_is_found_by_number_and_model() {
        let n = ["README.md", "cc2-01.03.02.51-aa-release-abroad.zip.sig", "cc2-02.02.00.03-bb-release-abroad.zip.sig", "cc2-02.01.01.13-cc-release-abroad.zip.sig", "c2-03.00.00.00-dd-release-abroad.zip.sig", "cc2_eeb001_99.99.99.99_from51.zip.sig", "cc2-nonsense-release-x"];
        assert_eq!(newest(&n, "cc2").as_deref(), Some("02.02.00.03"));
        assert_eq!(newest(&n, "c2").as_deref(), Some("03.00.00.00"));
        assert_eq!((family("ELEGOO Centauri Carbon 2"), family("Centauri Carbon"), newest(&n[..1], "cc2")), (Some("cc2"), None, None));
    }
}
