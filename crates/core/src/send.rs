//! Brings a sliced file to a printer and starts it. This is the only place where the app makes a
//! printer do something, and it happens only after the user has seen the check and agreed.
use crate::app::{now, App};
use crate::engine::{fit, Engine, Fit, Link, Printer};
use crate::files::PrintFile;
use crate::ledger::Res;
use crate::slicer::{self, Label};
use buddy_recorder::gcode::GcodeInfo;
use buddy_recorder::protocol::{self, Start};
use buddy_recorder::{http, session::Command};
use serde::Serialize;
use serde_json::{json, Value};
use std::fs::File;
use std::path::{Path, PathBuf};
use std::sync::atomic::Ordering;
use std::sync::Arc;
use std::time::{Duration, Instant, UNIX_EPOCH};

/// How long the printer may take to be idle again after a transfer, and to answer.
const WAIT: Duration = Duration::from_secs(30);

/// A file on its way to a printer.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Sending {
    /// Its name on the printer.
    pub name: String,
    pub step: Step,
    pub part: f64,
    pub problem: Option<String>,
    #[serde(skip)]
    pub cancel: bool,
    /// What the printer said about the file, and to the order to print.
    #[serde(skip)]
    pub detail: Option<Value>,
    #[serde(skip)]
    pub answer: Option<Value>,
}

#[derive(Debug, Clone, Copy, Default, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Step {
    #[default]
    Sending,
    Checking,
    Starting,
}

/// What is about to be printed.
#[derive(Debug, Clone, Serialize)]
struct Check {
    /// Reasons why it cannot be printed.
    problems: Vec<String>,
    /// Things that the user should know first.
    warnings: Vec<String>,
    /// The spool will likely not last.
    short: bool,
    need: Option<f64>,
    after: Option<f64>,
    time: Option<u64>,
    material: Option<String>,
    label: Label,
    /// Sliced for the smooth, cooler side of the plate.
    smooth: bool,
    name: String,
    /// Changes with the sliced file, so that what is printed is what was shown.
    ticket: String,
    #[serde(skip)]
    path: PathBuf,
    #[serde(skip)]
    info: Option<GcodeInfo>,
}

impl Engine {
    /// The sliced file that belongs to a line in the list, as long as it is up to date.
    pub(crate) fn ready<'a>(&'a self, target: &str, f: &'a PrintFile) -> Option<(PathBuf, &'a GcodeInfo)> {
        let path = Path::new(&f.path);
        if let Some(i) = &f.info {
            let plain = path.extension().is_some_and(|x| ["gcode", "gco", "g", "bgcode"].iter().any(|g| x.eq_ignore_ascii_case(g)));
            return plain.then(|| (path.to_path_buf(), i));
        }
        let k = (target.to_string(), f.path.clone());
        let x = self.exact.get(&k).filter(|x| x.is_for(self.stamp(target, f)) && !self.outdated(&k, x))?;
        let kept = self.ready.join(x.kept.as_ref()?);
        kept.is_file().then_some((kept, x.info.as_ref()?))
    }
}

/// A name that every part of the printer can handle.
pub(crate) fn plain(name: &str) -> String {
    let good = |c: char| if c.is_ascii_alphanumeric() || " ._-()+".contains(c) { c } else { '_' };
    let s: String = name.chars().map(good).collect();
    let s = s.trim_matches([' ', '.']);
    if s.is_empty() { "print".into() } else { s.chars().take(80).collect::<String>().trim_end().into() }
}

/// Sliced here, a file is named after its material and time, as slicers do.
fn name_for(f: &PrintFile, info: &GcodeInfo) -> String {
    let stem = Path::new(&f.path).file_stem().map(|s| s.to_string_lossy().into_owned()).unwrap_or_default();
    let mut s = plain(&stem);
    if f.info.is_none() {
        if let Some(m) = &info.material {
            s += &format!("_{}", plain(m));
        }
        if let Some(t) = info.time_s {
            s += &format!("_{}h{}m", t / 3600, t % 3600 / 60);
        }
    }
    s + if is_binary(&f.path) { ".bgcode" } else { ".gcode" }
}

fn is_binary(path: &str) -> bool {
    Path::new(path).extension().is_some_and(|x| x.eq_ignore_ascii_case("bgcode"))
}

impl App {
    fn check_print(&self, a: &Value) -> Res<(Printer, Check)> {
        let (path, plate) = (a["path"].as_str().unwrap_or(""), a["plate"].as_str().unwrap_or(""));
        let (p, f, sliced, info) = {
            let en = self.engine();
            let p = en.printer(a["printer"].as_i64().ok_or("Choose a printer.")?)?;
            let f = en.files.iter().find(|f| f.path == path && f.plate == plate).cloned().ok_or("This file is no longer in your folders.")?;
            let (sliced, info) = en.ready(&en.target(Some(p.id))?, &f).map(|(s, i)| (s, i.clone())).ok_or("Slice this file first.")?;
            (p, f, sliced, info)
        };
        let gone = |_| "The sliced file cannot be read. Slice it again.".to_string();
        let m = std::fs::metadata(&sliced).map_err(gone)?;
        let t = m.modified().ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map_or(0, |d| d.as_nanos());
        if f.info.is_some() && m.len() != f.size {
            return Err("This file has just changed. Try again in a moment.".into());
        }
        let label = slicer::label(&sliced).map_err(gone)?;
        let (mut problems, mut warnings) = (Vec::new(), Vec::new());
        match &label.printer {
            Some(x) if !p.kind.known() => self.engine().check_other(&p, x, &label, &mut problems, &mut warnings)?,
            Some(x) if !p.model.is_empty() && x.to_lowercase().ends_with(&p.model.to_lowercase()) => {}
            Some(x) => problems.push(format!("This file was sliced for {x}, not for {}.", p.model)),
            None if !p.kind.known() => warnings.push("This file does not say which printer it was sliced for. Make sure that it fits this one.".into()),
            None => problems.push("This file does not say which printer it was sliced for. Start it from the slicer.".into()),
        }
        let (room, sure) = { let en = self.engine(); (en.room(&p, true), en.own_room(&p).is_some()) };
        if let Some(x) = info.reach.zip(room).and_then(|(r, room)| room.check_reach(&r)) {
            let mm = |v: [f64; 3]| v.map(|v| format!("{v:.0}")).join(" x ");
            let why = if x.beside { format!("This file prints beside the plate of {}. Slice the model for this printer.", p.name) } else { format!("This print is too large for {}: it needs {} mm, and there is room for {} mm.", p.name, mm(x.size), mm(x.room)) };
            // What the printer says about itself counts; the settings in the slicer could be for another one.
            if sure { problems.push(why) } else { warnings.push(why) }
        }
        if !p.kind.prints() {
            problems.push(crate::connect::READ_ONLY.into());
        }
        if is_binary(&f.path) && !p.kind.binary() {
            problems.push("This file is binary G-code, which only Prusa's newer printers read. Export it from the slicer without that option.".into());
        }
        if info.filaments > 1 {
            problems.push("This print needs several filaments. Start it from the slicer.".into());
        }
        let en = self.engine();
        problems.extend(en.not_free(&p));
        let (left, err, factor) = en.free(p.id, now())?;
        let need = Some(info.grams().unwrap_or(0.0).max(info.slicer_g.unwrap_or(0.0)) * factor).filter(|g| *g > 0.0);
        let spool = match en.led.loaded(p.id)? { Some(s) => Some(en.led.spool(s)?), None => None };
        let mut short = false;
        match (&spool, need) {
            (None, _) => warnings.push("No spool is chosen for this printer, so the app cannot check the filament.".into()),
            (Some(s), _) if !crate::api::suits(info.material.as_deref(), &s.material) => {
                problems.push(format!("This file is set up for {}, but {} ({}) is on the printer. Choose the right filament under Print settings, or change the spool.", info.material.as_deref().unwrap_or("another material"), s.name, s.material));
            }
            (Some(s), Some(need)) => match fit(need, left, err) {
                Fit::Fits => {}
                Fit::Tight => warnings.push(format!("It is close: {} has about {:.0} g left.", s.name, left.unwrap_or(0.0))),
                Fit::Change => {
                    short = true;
                    warnings.push(format!("The filament will not last: {} has about {:.0} g left. The spool must be changed during the print.", s.name, left.unwrap_or(0.0)));
                }
                Fit::Unknown => warnings.push(format!("It is not known how much is left on {}.", s.name)),
            },
            (Some(_), None) => warnings.push("This file does not say how much filament it needs.".into()),
        }
        Ok((p, Check {
            problems, warnings, short, need, after: left.zip(need).map(|(l, n)| l - n), time: info.time_s, material: info.material.clone(),
            smooth: label.plate.as_deref().is_some_and(|p| p.contains("Cool") || p.contains("Supertack")), label,
            name: name_for(&f, &info), ticket: format!("{}|{}|{t}", sliced.display(), m.len()), path: sliced, info: Some(info),
        }))
    }

    pub(crate) fn print_check(&self, a: &Value) -> Res<Value> {
        Ok(json!(self.check_print(a)?.1))
    }

    /// Sends the file and starts it. Everything is checked again, because time has passed.
    pub(crate) fn print(self: &Arc<Self>, a: &Value) -> Res<Value> {
        if a["clear"] != true {
            return Err("Confirm that the bed is empty and clean.".into());
        }
        let (p, c) = self.check_print(a)?;
        if let Some(why) = c.problems.first() {
            return Err(why.clone());
        }
        if a["ticket"] != c.ticket.as_str() {
            return Err("The sliced file has changed. Look at the new numbers first.".into());
        }
        if c.short && a["short"] != true {
            return Err("The filament will not last for this print.".into());
        }
        let start = Start { file: c.name.clone(), level: a["level"].as_bool().unwrap_or(true), timelapse: a["timelapse"].as_bool().unwrap_or(false), smooth: a["smooth"].as_bool().unwrap_or(c.smooth) };
        let ask = self.asks().get(&p.id).cloned().ok_or("The printer is not connected.")?;
        // Opened now, so that slicing again cannot put another file in its place.
        let file = File::open(&c.path).map_err(|x| format!("The sliced file cannot be read: {x}"))?;
        {
            let mut en = self.engine();
            // Between the check and here, another click may have been faster.
            if let Some(why) = en.not_free(&p) {
                return Err(why);
            }
            en.sends.insert(p.id, Sending { name: c.name.clone(), ..Default::default() });
            en.log(now(), "print", Some(p.id), &format!("sending {} to the printer", c.name))?;
        }
        let app = self.clone();
        self.run(move || {
            let r = app.deliver(&p, file, &start, &ask);
            let mut en = app.engine();
            match r {
                Ok(()) => {
                    en.sends.remove(&p.id);
                    // The next file for the same make needs no question.
                    if let Some(x) = c.label.printer.filter(|_| !p.kind.known()) {
                        let _ = en.led.set(&format!("sliced for {}", p.id), &x);
                    }
                    if let Some(i) = c.info {
                        en.sent.insert((p.id, start.file.clone()), i);
                    }
                    let _ = en.log(now(), "print", Some(p.id), &format!("{} was started from this app", start.file));
                }
                Err(why) if why == http::CANCELLED => {
                    en.sends.remove(&p.id);
                    let _ = en.log(now(), "print", Some(p.id), &format!("{} was not printed: cancelled", start.file));
                }
                Err(why) => {
                    let _ = en.log(now(), "warn", Some(p.id), &format!("{} was not started: {why}", start.file));
                    if let Some(s) = en.sends.get_mut(&p.id) {
                        s.problem = Some(why);
                    }
                }
            }
        });
        Ok(Value::Null)
    }

    fn deliver(&self, p: &Printer, mut file: File, start: &Start, ask: &std::sync::mpsc::Sender<Command>) -> Res<()> {
        let total = file.metadata().map_or(1, |m| m.len()).max(1);
        let given_up = |en: &Engine| self.closing.load(Ordering::Relaxed) || en.sends.get(&p.id).is_none_or(|s| s.cancel);
        self.way(p).upload(&start.file, &mut file, &mut |n| {
            let mut en = self.engine();
            if let Some(s) = en.sends.get_mut(&p.id) {
                s.part = n as f64 / total as f64;
            }
            !given_up(&en)
        })
        .map_err(|x| if x.to_string() == http::CANCELLED { x.to_string() } else { format!("The printer did not take the file: {}.", x.to_string().trim_end_matches('.')) })?;
        // Looks until `f` gives an answer; None when time is up.
        let wait = |last: bool, f: &dyn Fn(&mut Engine) -> Option<Res<Value>>| -> Res<Option<Value>> {
            let until = Instant::now() + WAIT;
            while Instant::now() < until {
                {
                    let mut en = self.engine();
                    if last && self.closing.load(Ordering::Relaxed) {
                        return Err("The app was closed before the printer answered.".into());
                    }
                    if !last && given_up(&en) {
                        return Err(http::CANCELLED.into());
                    }
                    if let Some(r) = f(&mut en) {
                        return r.map(Some);
                    }
                }
                std::thread::sleep(Duration::from_millis(100));
            }
            Ok(None)
        };
        self.step(p.id, Step::Checking);
        // Told by the printer: it has the file, all of it, and does nothing else.
        let idle = |en: &mut Engine| (en.busy(p).is_none()).then(|| Ok(Value::Null));
        wait(false, &idle)?.ok_or("The file is on the printer, but the printer is not ready to print.")?;
        let _ = ask.send(Command::Ask(protocol::GET_FILE_DETAIL, json!({"storage_media": "local", "filename": start.file})));
        let detail = wait(false, &|en| en.sends.get_mut(&p.id)?.detail.take().map(Ok))?.ok_or("The printer did not confirm that it has the file.")?;
        if detail["error_code"].as_i64().is_some_and(|n| n != 0) {
            return Err(format!("The printer does not have the file: {}.", protocol::why(&detail)));
        }
        if detail["size"].as_u64().is_some_and(|n| n != total) {
            return Err("The file on the printer is not complete. Try again.".into());
        }
        {
            // The last moment to cancel, decided under one lock with the change of the step.
            let mut en = self.engine();
            if given_up(&en) {
                return Err(http::CANCELLED.into());
            }
            if let Some(why) = en.busy(p) {
                return Err(why);
            }
            if let Some(s) = en.sends.get_mut(&p.id) {
                s.step = Step::Starting;
            }
        }
        ask.send(Command::Start(start.clone())).map_err(|_| "The connection to the printer is gone.")?;
        let answer = wait(true, &|en| en.sends.get_mut(&p.id)?.answer.take().map(Ok))?.ok_or("The printer did not answer the order to print. Look at the printer before you try again: it may have started.")?;
        match answer["error_code"].as_i64() {
            Some(0) => Ok(()),
            None => Err("The printer gave no clear answer to the order to print. Look at the printer before you try again: it may have started.".into()),
            Some(_) => Err(format!("The printer did not start the print: {}.", protocol::why(&answer))),
        }
    }

    fn step(&self, printer: i64, step: Step) {
        if let Some(s) = self.engine().sends.get_mut(&printer) {
            s.step = step;
        }
    }

    /// Stops the sending, or takes away the message about one that failed.
    pub(crate) fn print_cancel(&self, printer: i64) -> Res<Value> {
        let mut en = self.engine();
        match en.sends.get_mut(&printer) {
            Some(s) if s.problem.is_some() => {
                en.sends.remove(&printer);
            }
            Some(s) if s.step == Step::Starting => return Err("The print is starting. Stop it at the printer.".into()),
            Some(s) => s.cancel = true,
            None => {}
        }
        Ok(Value::Null)
    }
}

impl Engine {
    /// Klipper, OctoPrint and PrusaLink do not tell the model of the printer, so the file is held against its own settings.
    fn check_other(&self, p: &Printer, made_for: &str, label: &Label, problems: &mut Vec<String>, warnings: &mut Vec<String>) -> Res<()> {
        if self.not_for(p, &self.printers()?, made_for) {
            problems.push(format!("This file was sliced for {made_for}, not for {}.", p.name));
            return Ok(());
        }
        // The user named the settings for this printer, or has printed such a file.
        let chosen = self.bench.setup(&self.target(Some(p.id))?).filter(|s| self.machine(p.id, s.slicer.make).is_some()).and_then(|s| s.profile.as_ref().ok()).is_some_and(|x| x.machine["printer_model"] == made_for);
        if !chosen && self.sliced_for(p.id).as_deref() != Some(made_for) {
            warnings.push(format!("This file was sliced for {made_for}. Make sure that this is {}: the app cannot tell.", p.name));
        }
        let Some(live) = self.live.get(&p.id) else { return Ok(()) };
        let max = crate::connect::limits(p, live);
        if let (Some(a), Some(b)) = (label.diameter.as_deref().and_then(|d| d.parse::<f64>().ok()), live.limits["diameter"].as_f64()) {
            if (a - b).abs() > 0.01 {
                let to = if max.is_some_and(|m| m.guessed) { warnings } else { &mut *problems };
                to.push(format!("This file is for a {a} mm nozzle, and the printer is set up with {b} mm."));
            }
        }
        let Some(max) = max else { return Ok(()) };
        if !max.guessed && (label.nozzle.is_some_and(|t| f64::from(t) > max.nozzle) || label.bed.is_some_and(|t| f64::from(t) > max.bed)) {
            problems.push(format!("This file needs more heat than the printer allows: up to {:.0} °C at the nozzle and {:.0} °C at the bed.", max.nozzle, max.bed));
        }
        Ok(())
    }

    /// Why this printer cannot start a print now.
    fn busy(&self, p: &Printer) -> Option<String> {
        let Some(l) = self.live.get(&p.id).filter(|l| l.link == Link::Connected) else { return Some(format!("{} is not connected.", p.name)) };
        let s = l.tracker.state();
        match s["machine_status"]["status"].as_i64() {
            Some(1) => {}
            Some(protocol::NOT_READY) => return Some(format!("{} reports a fault. Look at the printer first.", p.name)),
            Some(n) => return Some(format!("{} is not free: {}.", p.name, protocol::status_name(n))),
            None => return Some(format!("{} has not said yet what it is doing.", p.name)),
        }
        if s["machine_status"]["exception_status"].as_array().is_some_and(|a| !a.is_empty()) {
            return Some(format!("{} reports a fault. Look at the printer first.", p.name));
        }
        if s["extruder"]["filament_detected"].as_i64() == Some(0) {
            return Some(format!("{} sees no filament. Load it first.", p.name));
        }
        None
    }

    pub(crate) fn not_free(&self, p: &Printer) -> Option<String> {
        match self.sends.get(&p.id) {
            Some(s) if s.problem.is_none() => Some(format!("{} is already getting a file.", p.name)),
            _ => self.busy(p),
        }
    }

    /// Takes the answers that a file on its way is waiting for. True if nobody else needs this one.
    pub(crate) fn for_sending(&mut self, id: i64, msg: &Value) -> bool {
        let Some(s) = self.sends.get_mut(&id).filter(|s| s.problem.is_none()) else { return false };
        let r = &msg["result"];
        match msg["method"].as_u64().map(|m| m as u32) {
            Some(protocol::START_PRINT) if s.step == Step::Starting => s.answer = Some(r.clone()),
            Some(protocol::GET_FILE_DETAIL) if s.step == Step::Checking && (r["filename"] == s.name.as_str() || r["error_code"].as_i64().is_some_and(|n| n != 0)) => s.detail = Some(r.clone()),
            _ => return false,
        }
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_are_safe_for_the_printer() {
        let f = |path: &str, sliced: bool| PrintFile { folder: 1, path: path.into(), plate: String::new(), size: 1, mtime: 1, added: None, info: sliced.then(GcodeInfo::default), problem: None };
        let i = GcodeInfo { material: Some("PLA+".into()), time_s: Some(11_345), ..Default::default() };
        assert_eq!(name_for(&f("/p/Rootwoven+Eule (1).3mf", false), &i), "Rootwoven+Eule (1)_PLA+_3h9m.gcode");
        assert_eq!(name_for(&f("/p/Bücher\r\nX.gcode", true), &i), "B_cher__X.gcode");
        assert_eq!(name_for(&f("/p/....stl", false), &GcodeInfo::default()), "print.gcode");
        assert!(name_for(&f(&format!("/p/{}.stl", "a".repeat(300)), false), &i).len() < 110);
    }
}
