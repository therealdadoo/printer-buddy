//! Turns what a printer says into prints, spool use, questions and log lines.
use crate::files::{Exact, PrintFile, Shape};
use crate::plate::Room;
use crate::send::Sending;
use crate::setup::{Key, Setups};
use crate::slicer::Tune;
use crate::ledger::{e, Count, Job, Ledger, Mark, Ms, Question, Res, Spool};
use buddy_recorder::gcode::GcodeInfo;
use buddy_recorder::protocol;
use buddy_recorder::tracker::{Kind, Tracker};
use chrono::{DateTime, Local, TimeZone};
use rusqlite::params;
use serde::Serialize;
use serde_json::{json, Value};
use std::cell::{Cell, RefCell};
use std::collections::{HashMap, VecDeque};
use std::fs::{self, OpenOptions};
use std::hash::{Hash, Hasher};
use std::io::Write;
use std::path::PathBuf;

/// A request to send to the printer.
pub type Ask = (u32, Value);

pub(crate) const RESERVE_G: f64 = 5.0;
pub(crate) const NEED_FACTOR: f64 = 1.03;
const PROGRESS_LINE_MS: Ms = 10 * 60 * 1000;
const RATE_MS: Ms = 10_000;
const MAX_TRIES: u32 = 6;

#[derive(Debug, Clone, Default)]
pub struct Printer {
    pub id: i64,
    pub name: String,
    pub host: String,
    pub serial: String,
    pub model: String,
    pub needs_code: bool,
    pub kind: crate::connect::Kind,
    /// The owner wants this printer connected.
    pub link: bool,
    pub added: Ms,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Default)]
#[serde(rename_all = "snake_case")]
pub enum Link {
    #[default]
    Off,
    Connecting,
    Connected,
    Lost,
    WrongCode,
}

/// What is known about a printer while the app runs.
#[derive(Default)]
pub struct Live {
    pub tracker: Tracker,
    pub link: Link,
    pub note: String,
    pub heard: Ms,
    /// When the messages of the last seconds came.
    beats: VecDeque<Ms>,
    pub firmware: String,
    /// The camera is there; how many watch it, and how many may.
    pub camera: Option<bool>,
    pub watching: Option<(i64, i64)>,
    /// Where the camera is and how its picture has to be turned, if the printer says so.
    pub lens: Value,
    /// How far a Klipper printer can move, and how hot it may get.
    pub limits: Value,
    /// What the printer's software said about its fault.
    fault: String,
    /// The printer's answer to the last order for its light.
    pub lamp: Option<Value>,
    /// The answer to the last order for diagnosis, with its method.
    pub answer: Option<(u32, Value)>,
    /// Free and total bytes of the printer's storage, and when they were asked for.
    pub disk: Option<(f64, f64)>,
    pub disk_asked: Ms,
    /// The state that the printer reported last.
    pub doing: Option<i64>,
    /// The print in the database that the tracker is following, and its place in the tracker.
    job: Option<(i64, usize)>,
    /// Fed before the app joined this print again.
    base_mm: f64,
    gap: bool,
    saved: (Ms, u64),
    line: Ms,
    asked: Option<String>,
    pub warned: Option<i64>,
    next_try: Ms,
    pub warmth: crate::history::Warmth,
    /// The file of an older print whose figures were asked for.
    pub past: Option<String>,
    /// Connected again: what happened in between was not seen.
    back: bool,
}

impl Live {
    /// What the printer's software says about a fault, in its own words.
    pub fn fault(&self) -> Option<&str> {
        self.tracker.state()["machine_status"]["message"].as_str().filter(|m| !m.is_empty())
    }

    /// Messages a second, over the last ten seconds.
    pub fn rate(&self, now: Ms) -> f64 {
        self.beats.iter().filter(|b| (0..RATE_MS).contains(&(now - **b))).count() as f64 * 1000.0 / RATE_MS as f64
    }
}

/// Lines of one kind that one printer can cause within an hour.
const LINES: u32 = 200;
const HOUR: Ms = 3_600_000;

type Shelf = std::sync::Arc<Vec<(Spool, crate::ledger::Balance)>>;

pub struct Engine {
    pub led: Ledger,
    pub live: HashMap<i64, Live>,
    pub files: Vec<PrintFile>,
    pub logs: Option<PathBuf>,
    /// Folders that cannot be read right now, and why.
    pub closed: HashMap<i64, String>,
    /// How many lines of each kind a printer has caused in this hour.
    lines: RefCell<HashMap<(Option<i64>, String), (Ms, u32)>>,
    /// Heat that this app turned on and must turn off again.
    pub hot: HashMap<i64, crate::care::Heat>,
    /// When each folder was last looked at.
    pub checked: HashMap<i64, Ms>,
    /// The folder whose shapes are being read right now.
    pub reading: Option<i64>,
    /// What the shapes in the print files say, by path and plate.
    pub shapes: HashMap<(String, String), Shape>,
    /// What the user's slicer said about files that are not sliced, by target and path.
    pub exact: HashMap<Key, Exact>,
    pub bench: Bench,
    /// What the user set for single files.
    pub tunes: HashMap<Key, Tune>,
    /// Files that were opened in the slicer.
    pub links: HashMap<Key, crate::link::Linked>,
    /// Where the projects for them are.
    pub projects: PathBuf,
    /// The plates that the user has put together, and the folder with their files.
    pub layouts: HashMap<String, crate::layout::Layout>,
    pub plates: PathBuf,
    /// Where sliced files wait to be printed.
    pub ready: PathBuf,
    /// Files on their way to a printer.
    pub sends: HashMap<i64, Sending>,
    /// Files that were started from here, by printer and name there.
    pub sent: HashMap<(i64, String), GcodeInfo>,
    /// Goes up with every change that the list of files can show.
    rev: Cell<u64>,
    /// For which state no file was too close to call.
    pub(crate) no_call: RefCell<String>,
    /// When each printer printed, as long as nothing new is there: asked every second.
    pub(crate) spans_at: RefCell<HashMap<i64, (String, Vec<(Ms, Ms)>)>>,
    pub(crate) shelf_at: RefCell<Option<(u64, Shelf)>>,
}

/// What the slicer in the background does and with which settings.
#[derive(Default)]
pub struct Bench {
    /// Files that someone asked for, in order.
    pub asked: std::collections::VecDeque<Key>,
    pub now: Option<Key>,
    /// When it began with that, and how long it should take, in seconds.
    pub began: Option<(std::time::Instant, f64)>,
    /// The least and the most that can be done of it, by what the slicer said last.
    pub heard: Option<[f64; 2]>,
    /// The last file that was done: its name, whether it worked, and when.
    pub done: Option<(String, bool, Ms)>,
    /// The slicers on this computer that can be used.
    pub all: Vec<crate::slicer::Make>,
    /// The one for each kind of printer, by target.
    pub setups: Setups,
    /// The result of the test, and for which target.
    pub test: Option<(String, serde_json::Value)>,
}

impl Bench {
    pub(crate) fn begin(&mut self, seconds: Option<f64>) {
        (self.began, self.heard) = (Some((std::time::Instant::now(), seconds.unwrap_or(8.0).max(1.0))), None);
    }

    pub(crate) fn end(&mut self, name: &str, good: bool) {
        if !name.is_empty() {
            self.done = Some((name.into(), good, crate::app::now()));
        }
        (self.now, self.began, self.heard) = (None, None, None);
    }

    /// How much is done, from 0 to 1. Between two messages of the slicer the time tells it; it is never
    /// more than the slicer has said, and not all before the end.
    pub fn part(&self) -> Option<f64> {
        let (began, seconds) = self.began?;
        let x = began.elapsed().as_secs_f64() / seconds;
        let by_time = if x < 0.7 { x } else { 0.7 + 0.28 * (1.0 - (-(x - 0.7) / 0.6).exp()) };
        let [low, high] = self.heard.unwrap_or([0.0, 0.98]);
        Some(by_time.clamp(low, high.max(low)))
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Fit {
    Fits,
    Tight,
    Change,
    /// The amount on the spool, or the need, is not known.
    Unknown,
}

/// The highest likely need against the lowest likely amount left.
pub fn fit(need: f64, left: Option<f64>, err: f64) -> Fit {
    match left {
        None => Fit::Unknown,
        Some(l) if need * NEED_FACTOR <= l - err - RESERVE_G => Fit::Fits,
        Some(l) if need <= l => Fit::Tight,
        _ => Fit::Change,
    }
}

#[derive(Debug, Clone, Serialize)]
pub struct Forecast {
    pub fit: Fit,
    /// Grams this print still needs from the spool.
    pub need: f64,
    /// Grams left after it; negative when short.
    pub after: f64,
    /// Where the spool may run out, using the lowest likely amount.
    pub layer: Option<u64>,
    pub at: Option<Ms>,
}

pub fn ms(t: DateTime<impl TimeZone>) -> Ms {
    t.timestamp_millis()
}

pub(crate) fn local(t: Ms) -> DateTime<Local> {
    Local.timestamp_millis_opt(t).single().unwrap_or_else(Local::now)
}

pub(crate) fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}

fn begun(partial: bool, file: &str) -> String {
    format!("{}{file}", if partial { "joined a running print: " } else { "print started: " })
}

impl Engine {
    pub fn new(led: Ledger, logs: Option<PathBuf>) -> Res<Self> {
        let files = led.files()?;
        let shapes = led.shapes()?;
        let exact = led.exacts()?;
        let tunes = led.tunes()?;
        let links = led.links()?;
        Ok(Self { links, projects: PathBuf::new(), layouts: led.layouts()?, plates: PathBuf::new(), tunes, ready: PathBuf::new(), sends: HashMap::new(), sent: HashMap::new(), exact, bench: Bench::default(), shapes, led, live: HashMap::new(), files, logs, closed: HashMap::new(), lines: RefCell::default(), hot: HashMap::new(), checked: HashMap::new(), reading: None, rev: Cell::new(1), no_call: RefCell::default(), shelf_at: RefCell::default(), spans_at: RefCell::default() })
    }

    /// The list of files may look different now.
    pub fn touch(&self) {
        self.rev.set(self.rev.get() + 1);
    }

    /// The same text as long as the list of files is the same, apart from what is on the spools.
    pub fn files_state(&self) -> String {
        let b = &self.bench;
        let mut h = std::hash::DefaultHasher::new();
(&b.now, &b.asked, b.test.as_ref().map(|t| (&t.0, t.1.to_string()))).hash(&mut h);
        // What fits on a plate changes when a printer or a slicer tells its size.
        for p in self.printers().unwrap_or_default() {
            format!("{:?}{:?}", self.room(&p, false), self.room(&p, true)).hash(&mut h);
        }
        let mut all: Vec<_> = b.setups.iter().map(|(t, s)| (t, &s.slicer.exe, s.profile.as_ref().map(|p| &p.key), s.sure)).collect();
        all.sort();
        all.hash(&mut h);
        format!("{}-{:x}", self.rev.get(), h.finish())
    }

    /// Where a printer can print, if the app knows. The printer itself knows best where a sliced file may go; a model must
    /// get through the slicer.
    pub fn room(&self, p: &Printer, sliced: bool) -> Option<Room> {
        let own = || self.own_room(p);
        let set = || {
            let s = self.bench.setup(&self.target(Some(p.id)).ok()?).filter(|s| s.sure)?;
            Room::of(&s.profile.as_ref().ok()?.machine)
        };
        if sliced { own().or_else(set) } else { set().or_else(own) }
    }

    /// What the printer itself says about that.
    pub(crate) fn own_room(&self, p: &Printer) -> Option<Room> {
        self.live.get(&p.id).and_then(|l| crate::connect::limits(p, l)).map(|l| Room::from(l.x, l.y, l.z[1]))
    }

    /// About how long the slicer takes for a file, by how long it took for this one or for others.
    pub(crate) fn usual_time(&self, f: &PrintFile) -> Option<f64> {
        if let Some(x) = self.exact.iter().filter(|(k, x)| k.1 == f.path && x.took_s > 0.0 && x.problem.is_none()).map(|x| x.1.took_s).next() {
            return Some(x);
        }
        let hours = |path: &str| self.shapes.get(&(path.to_string(), String::new())).and_then(|s| s.facts.time_s).map(|s| s / 3600.0);
        // Two seconds to start, and then so many for each hour of printing.
        let mut all: Vec<f64> = self.exact.iter().filter(|(_, x)| x.took_s > 0.0).filter_map(|(k, x)| Some((x.took_s - 2.0).max(0.2) / hours(&k.1).filter(|h| *h > 0.0)?)).collect();
        all.sort_by(f64::total_cmp);
        let each = all.get(all.len() / 2).copied().unwrap_or(8.0);
        Some(2.0 + each * hours(&f.path)?)
    }

    /// Sliced with other settings than those that count now.
    pub fn outdated(&self, k: &Key, x: &Exact) -> bool {
        let settings = x.key.as_deref().zip(self.bench.setup(&k.0).and_then(|s| s.key())).is_some_and(|(a, b)| a != b);
        settings || self.tunes.get(k).map_or(!x.tune.is_empty(), |t| *t != x.tune)
    }

    pub fn printers(&self) -> Res<Vec<Printer>> {
        let mut q = self.led.db.prepare_cached("SELECT id, name, host, serial, model, needs_code, link, added, kind FROM printers WHERE removed=0 ORDER BY id").map_err(e)?;
        let r = q
            .query_map([], |r| Ok(Printer { id: r.get(0)?, name: r.get(1)?, host: r.get(2)?, serial: r.get(3)?, model: r.get(4)?, needs_code: r.get(5)?, link: r.get(6)?, added: r.get(7)?, kind: crate::connect::Kind::read(&r.get::<_, String>(8)?) }))
            .map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }

    pub fn printer(&self, id: i64) -> Res<Printer> {
        self.printers()?.into_iter().find(|p| p.id == id).ok_or_else(|| "That printer does not exist.".into())
    }

    /// One readable line, in the database for the Logs screen and in a daily text file.
    pub fn log(&self, t: Ms, kind: &str, printer: Option<i64>, text: &str) -> Res<()> {
        let left_out = printer.is_some() && match self.lines.borrow_mut().entry((printer, kind.into())).or_insert((t / HOUR, 0)) {
            (hour, n) if *hour == t / HOUR => { *n += 1; *n }
            new => { *new = (t / HOUR, 1); 1 }
        } >= LINES;
        // A broken or hostile printer must not fill the disk. The last line of the hour says that there was more.
        let text = match left_out {
            true if self.lines.borrow()[&(printer, kind.to_string())].1 == LINES => "this happens again and again; no more of it is noted in this hour",
            true => return Ok(()),
            false => text,
        };
        // File and printer names come from outside; one with a line break in it could fake a line.
        let text = &text.chars().take(2000).map(|c| if c.is_control() { ' ' } else { c }).collect::<String>();
        self.led.db.execute("INSERT INTO events(t, kind, printer, text) VALUES(?1,?2,?3,?4)", params![t, kind, printer, text]).map_err(e)?;
        if let Some(dir) = &self.logs {
            let name = printer.and_then(|p| self.printer(p).ok()).map(|p| format!("{}: ", p.name.replace(char::is_control, " "))).unwrap_or_default();
            let t = local(t);
            let line = format!("{}  {kind:<8} {name}{text}\r\n", t.format("%Y-%m-%d %H:%M:%S"));
            // A full disk must not stop the counting.
            let _ = fs::create_dir_all(dir).and_then(|_| OpenOptions::new().create(true).append(true).open(dir.join(format!("{}.log", t.format("%Y-%m-%d"))))).and_then(|mut f| f.write_all(line.as_bytes()));
        }
        Ok(())
    }

    pub fn set_link(&mut self, id: i64, t: Ms, link: Link, note: &str) -> Res<()> {
        let l = self.live.entry(id).or_default();
        let before = std::mem::replace(&mut l.link, link);
        l.note = note.to_string();
        if link == Link::Connected && before != link {
            (l.back, l.gap) = (true, true);
        }
        if before == Link::Connected && before != link {
            l.warmth.lost(t);
        }
        if before != link {
            match link {
                Link::Connected => self.log(t, "link", Some(id), "connected")?,
                Link::Lost if before == Link::Connected => self.log(t, "warn", Some(id), &format!("connection lost: {note}"))?,
                // Only the first failure of a row, or a printer that is off would fill the log.
                Link::Lost => self.log(t, "warn", Some(id), &format!("not connected: {note}"))?,
                Link::WrongCode => self.log(t, "warn", Some(id), "the printer refused the access code")?,
                Link::Off if before == Link::Connected => self.log(t, "link", Some(id), "disconnected")?,
                _ => {}
            }
        }
        Ok(())
    }

    /// Handles one message. All database changes it causes happen together.
    pub fn on_message(&mut self, id: i64, time: DateTime<Local>, msg: &Value) -> Res<Vec<Ask>> {
        let t = ms(time);
        let mut asks = Vec::new();
        let live = self.live.entry(id).or_default();
        live.heard = t;
        live.beats.push_back(t);
        // A clock that was set back must not keep old ones for ever.
        while live.beats.len() > 500 || live.beats.front().is_some_and(|b| !(0..RATE_MS).contains(&(t - b))) {
            live.beats.pop_front();
        }
        if self.for_sending(id, msg) {
            return Ok(asks);
        }
        let tx = self.led.db.is_autocommit();
        if tx {
            self.led.db.execute_batch("BEGIN").map_err(e)?;
        }
        let r = match msg["method"].as_u64().map(|m| m as u32) {
            Some(protocol::GET_ATTRIBUTES) => {
                let (r, live) = (&msg["result"], self.live.entry(id).or_default());
                if let Some(v) = r["software_version"]["ota_version"].as_str() {
                    live.firmware = v.to_string();
                }
                (live.lens, live.limits) = (r["camera"].clone(), r["limits"].clone());
                live.watching = Some((r["video_connections"].as_i64().unwrap_or(0), r["max_video_connections"].as_i64().unwrap_or(0)));
                match r["software_version"]["ota_version"].as_str().filter(|v| !v.is_empty()) {
                    Some(v) => self.saw_firmware(id, t, v),
                    None => Ok(()),
                }
            }
            Some(protocol::GET_DISK) => {
                let r = &msg["result"];
                self.live.entry(id).or_default().disk = num(&r["free_bytes"]).zip(num(&r["total_bytes"]).filter(|x| *x > 0.0));
                Ok(())
            }
            Some(m @ (protocol::HOME | protocol::MOVE | protocol::HEAT | protocol::FAN)) => {
                self.live.entry(id).or_default().answer = Some((m, msg["result"].clone()));
                Ok(())
            }
            Some(protocol::LIGHT) => {
                self.live.entry(id).or_default().lamp = Some(msg["result"].clone());
                Ok(())
            }
            Some(protocol::GET_HISTORY) => self.on_history(id, t, &msg["result"], &mut asks),
            Some(protocol::GET_FILE_DETAIL) => self.on_file_detail(id, t, &msg["result"]).and_then(|()| self.on_past_detail(id, &msg["result"], &mut asks)),
            Some(protocol::GET_STATUS | protocol::EVENT_STATUS) => self.on_status(id, time, msg, &mut asks),
            _ => Ok(()),
        };
        // Remembered, so that the view keeps its place while the printer is away.
        if let Some(c) = msg["result"]["camera_connected"].as_bool().or(msg["result"]["external_device"]["camera"].as_bool()) {
            let live = self.live.entry(id).or_default();
            let c = c || live.camera == Some(true);
            if live.camera.replace(c) != Some(c) {
                self.led.set(&format!("camera {id}"), if c { "yes" } else { "no" })?;
            }
        }
        if r.is_err() {
            // The print may not have been stored; find it again with the next message.
            self.live.entry(id).or_default().job = None;
        }
        if tx {
            self.led.db.execute_batch(if r.is_ok() { "COMMIT" } else { "ROLLBACK" }).map_err(e)?;
        }
        r.map(|()| asks)
    }

    fn on_status(&mut self, id: i64, time: DateTime<Local>, msg: &Value, asks: &mut Vec<Ask>) -> Res<()> {
        let t = ms(time);
        let live = self.live.entry(id).or_default();
        let events = live.tracker.apply(time.fixed_offset(), msg);
        live.warmth.add(t, live.tracker.state());
        let fault = live.fault().unwrap_or("").to_string();
        if fault != live.fault {
            live.fault.clone_from(&fault);
            // The words about an older print stay until the next one. They are no news then.
            let news = live.job.is_some() || live.tracker.state()["machine_status"]["status"].as_i64() == Some(protocol::NOT_READY);
            if news && !fault.is_empty() {
                self.log(t, "warn", Some(id), &format!("the printer reports a fault: {fault}"))?;
            }
        }
        self.saw_own_check(id, t)?;
        let live = self.live.entry(id).or_default();
        let index = live.tracker.jobs.len().wrapping_sub(1);
        let active = live.tracker.active_job().is_some();

        // The tracker decides when a print begins and ends; this keeps the database in step.
        if let Some((job, at)) = live.job {
            if !active || at != index {
                let ended = live.tracker.jobs[at].clone();
                live.job = None;
                let mut j = self.led.job(job)?;
                self.place(id, &mut j, &ended, None);
                j.missed |= self.live[&id].back && ended.result.is_none();
                j.fed_mm = j.mark.count.map(|c| c.fed).filter(|_| !j.missed);
                self.end_job(id, t, &mut j, ended.result, asks)?;
            }
        }
        self.live.get_mut(&id).expect("exists").back = false;
        if active && self.live[&id].job.is_none() {
            self.join(id, t, index, asks)?;
        }
        if active {
            self.follow(id, t, !events.is_empty(), asks)?;
        }
        for ev in events {
            let current = self.live[&id].job.map(|j| j.0);
            let mark = match current {
                Some(j) => Some(self.led.job(j)?.mark),
                None => None,
            };
            match ev.kind {
                Kind::FilamentOut if active => {
                    self.led.ask(t, id, current, mark, "runout")?;
                    self.log(t, "warn", Some(id), &format!("filament ran out at layer {}", mark.map_or(0, |m| m.layer)))?;
                }
                Kind::FilamentOut => self.log(t, "spool", Some(id), "filament taken out")?,
                Kind::FilamentIn => {
                    if self.led.loaded(id)?.is_some() || active {
                        self.led.ask(t, id, current, mark, "swap")?;
                    }
                    self.log(t, "spool", Some(id), "filament put in")?;
                }
                Kind::Exception => self.log(t, "warn", Some(id), &ev.text)?,
                Kind::Status => self.log(t, "status", Some(id), &ev.text)?,
                Kind::JobStart | Kind::JobEnd => {}
            }
        }
        // Loading filament inside a print means a change, even if the sensor saw nothing.
        if active && matches!(msg["result"]["machine_status"]["sub_status"].as_i64(), Some(1136 | 1063)) {
            let j = self.led.job(self.live[&id].job.expect("joined above").0)?;
            self.led.ask(t, id, Some(j.id), Some(j.mark), "swap")?;
        }
        Ok(())
    }

    /// Finds the running print in the database, or adds it.
    fn join(&mut self, id: i64, t: Ms, index: usize, asks: &mut Vec<Ask>) -> Res<()> {
        let tj = self.live[&id].tracker.jobs[index].clone();
        let file = tj.file.clone().unwrap_or_default();
        let mut found = None;
        for mut old in self.led.jobs_where("+printer=?1 AND live=1", [id])? {
            let same = match (&old.uuid, &tj.id) {
                (Some(a), Some(b)) => a == b,
                _ => tj.partial && old.file == file,
            };
            if same && found.is_none() {
                found = Some(old);
            } else {
                // It ended while the app was closed. The printer's history says how.
                old.missed = true;
                self.end_job(id, t, &mut old, None, asks)?;
            }
        }
        if let (None, Some(uuid)) = (&found, &tj.id) {
            // The printer reported an end and then went on with the same print.
            found = self.led.jobs_where("printer=?1 AND uuid=?2", params![id, uuid])?.pop();
            if let Some(j) = &mut found {
                (j.live, j.ended, j.result, j.missed, j.fed_mm) = (true, None, None, false, None);
                for (spool, g, u, at) in self.uses(j.id)? {
                    self.led.db.execute("INSERT INTO ledger(t, spool, kind, grams, err, job, note) VALUES(?1,?2,'use',?3,?4,?5,'taken back')", params![at, spool, -g, -u, j.id]).map_err(e)?;
                }
            }
        }
        let l = self.live.get_mut(&id).expect("exists");
        let j = match found {
            Some(j) => {
                l.base_mm = j.mark.run_mm;
                l.gap = true;
                self.log(t, "print", Some(id), &format!("following {} again", j.file))?;
                j
            }
            None => {
                l.base_mm = 0.0;
                l.gap = tj.partial;
                let mut j = Job { printer: id, uuid: tj.id.clone(), live: true, started: t, file: file.clone(), ..Default::default() };
                if tj.partial {
                    // The printer knows how long it has been printing.
                    let s = num(&l.tracker.state()["print_status"]["total_duration"]).unwrap_or(0.0);
                    j.started = t - (s * 1000.0) as Ms;
                }
                self.led.add_job(&mut j)?;
                // Some printers name the file only a moment later; `follow` then writes this line.
                if !file.is_empty() {
                    self.log(t, "print", Some(id), &begun(tj.partial, &file))?;
                }
                j
            }
        };
        self.led.save_job(&j)?;
        let l = self.live.get_mut(&id).expect("exists");
        l.job = Some((j.id, index));
        l.saved = (0, 0);
        l.line = t;
        l.asked = None;
        Ok(())
    }

    fn uses(&self, job: i64) -> Res<Vec<(i64, f64, f64, Ms)>> {
        let mut q = self.led.db.prepare("SELECT spool, sum(grams), sum(err), t FROM ledger WHERE job=?1 AND kind='use' GROUP BY spool, t HAVING abs(sum(grams))>0.005").map_err(e)?;
        let r = q.query_map([job], |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?))).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }

    /// Copies the tracker's position into the running print.
    fn follow(&mut self, id: i64, t: Ms, now: bool, asks: &mut Vec<Ask>) -> Res<()> {
        let l = self.live.get_mut(&id).expect("exists");
        let (job, index) = l.job.expect("joined");
        let tj = l.tracker.jobs[index].clone();
        let raw = num(&l.tracker.state()["gcode_move"]["extruder"]);
        // Every second is too often for the disk, and a crash may cost a few seconds of position.
        let due = tj.layer != l.saved.1 || t - l.saved.0 >= 5000 || t < l.saved.0;
        let named = tj.file.is_some() && tj.file != l.asked;
        if !due && !named && !now {
            return Ok(());
        }
        l.saved = (t, tj.layer);
        let mut j = self.led.job(job)?;
        j.uuid = j.uuid.take().or(tj.id.clone());
        if let Some(f) = tj.file.as_ref().filter(|f| !f.is_empty()) {
            if j.file.is_empty() {
                self.log(t, "print", Some(id), &begun(tj.partial, f))?;
            }
            j.file.clone_from(f);
        }
        let l = self.live.get_mut(&id).expect("exists");
        if named {
            l.asked.clone_from(&tj.file);
            asks.push((protocol::GET_FILE_DETAIL, json!({"storage_media": "local", "filename": j.file})));
        }
        let counted = tj.total_layer > j.layers;
        j.layers = j.layers.max(tj.total_layer);
        if counted && j.planned_g.is_none() {
            self.match_file(&mut j)?;
        }
        self.place(id, &mut j, &tj, raw);
        self.led.save_job(&j)?;
        self.watch(id, t, &j)
    }

    /// `raw` is the reported position, used when the app joined inside this layer: the printer
    /// counts it from the start of the layer.
    fn place(&self, id: i64, j: &mut Job, tj: &buddy_recorder::tracker::Job, raw: Option<f64>) {
        let l = &self.live[&id];
        let machine = num(&l.tracker.state()["machine_status"]["progress"]).unwrap_or(0.0);
        let same_layer = tj.layer <= j.mark.layer;
        j.mark = Mark {
            layer: tj.layer.max(j.mark.layer),
            in_layer: tj.in_layer_mm().or(raw).filter(|mm| *mm >= 0.0).or(j.mark.in_layer.filter(|_| same_layer)),
            run_mm: l.base_mm + tj.e_mm.unwrap_or(0.0),
            progress: machine.max(tj.progress).max(j.mark.progress).min(100.0),
            gap: l.gap,
            count: tj.used_mm.map(|mm| Count::on(j.mark.count, mm, Some(tj.flow))).or(j.mark.count),
        };
    }

    /// A progress line now and then, and one warning when the spool may not last.
    fn watch(&mut self, id: i64, t: Ms, j: &Job) -> Res<()> {
        let l = &self.live[&id];
        let (due, warned) = (t - l.line >= PROGRESS_LINE_MS, l.warned == Some(j.id));
        if due {
            let s = l.tracker.state();
            let n = |a: &str| num(&s[a]["temperature"]).unwrap_or(0.0);
            let mut text = format!("layer {}", j.mark.layer);
            if j.layers > 0 {
                text += &format!(" of {}", j.layers);
            }
            text += &format!(", nozzle {:.0} °C, bed {:.0} °C, {:.0} g used", n("extruder"), n("heater_bed"), j.used(1.24).0);
            self.log(t, "print", Some(id), &text)?;
            self.live.get_mut(&id).expect("exists").line = t;
        }
        if !warned {
            if let Some(f) = self.forecast(j, t)?.filter(|f| f.fit == Fit::Change || f.fit == Fit::Tight) {
                self.live.get_mut(&id).expect("exists").warned = Some(j.id);
                let place = f.layer.map(|l| format!(" at about layer {l}")).unwrap_or_default();
                self.log(t, "warn", Some(id), &format!("the spool may run out{place}: this print needs {:.0} g more", f.need))?;
            }
        }
        Ok(())
    }

    /// Will the loaded spool finish this print?
    pub fn forecast(&self, j: &Job, now: Ms) -> Res<Option<Forecast>> {
        let Some(spool) = self.led.loaded(j.printer)? else { return Ok(None) };
        let sp = self.led.spool(spool)?;
        let b = self.balance(spool)?;
        let (Some(left), Some(total)) = (b.left, j.total_g()) else { return Ok(None) };
        let used = j.used(sp.feed()).0;
        let need = (total - used).max(0.0) * b.factor;
        let low = (left - b.err).max(0.0);
        let fit = if need <= low { Fit::Fits } else if need <= left { Fit::Tight } else { Fit::Change };
        let part = if need > 0.0 { (low / need).min(1.0) } else { 1.0 };
        let secs = self.live.get(&j.printer).and_then(|l| num(&l.tracker.state()["print_status"]["remaining_time_sec"]));
        Ok(Some(Forecast {
            fit,
            need,
            after: left - need,
            layer: j.info.as_ref().filter(|_| fit != Fit::Fits).map(|i| i.layer_at(i.total_mm * (used + (total - used) * part) / total)),
            at: secs.filter(|_| fit != Fit::Fits).map(|s| now + (s * part * 1000.0) as Ms),
        }))
    }

    fn end_job(&mut self, id: i64, t: Ms, j: &mut Job, result: Option<&str>, asks: &mut Vec<Ask>) -> Res<()> {
        (j.live, j.ended, j.result) = (false, Some(t), result.map(String::from));
        self.led.save_job(j)?;
        self.led.sync(j.id)?;
        self.log_end(t, j)?;
        if let Some(l) = self.live.get_mut(&id) {
            l.next_try = t + 3000;
        }
        // The history settles how it ended; the details give the slicer's total.
        asks.push((protocol::GET_HISTORY, json!({})));
        if j.planned_g.is_none() && !j.file.is_empty() {
            asks.push((protocol::GET_FILE_DETAIL, json!({"storage_media": "local", "filename": j.file})));
        }
        Ok(())
    }

    fn log_end(&self, t: Ms, j: &Job) -> Res<()> {
        let how = match j.result.as_deref() {
            Some("completed") => "finished".to_string(),
            Some(r) => format!("{r}{}", if j.mark.layer > 0 { format!(" at layer {}", j.mark.layer) } else { String::new() }),
            None => "ended".into(),
        };
        let parts = self.led.split(j)?;
        let mut used = Vec::new();
        for p in &parts {
            used.push(format!("{:.1} g from {}", p.grams, self.led.spool(p.spool)?.name));
        }
        let used = if used.is_empty() { format!("{:.1} g, no spool was chosen", j.used(1.24).0) } else { used.join(", ") };
        self.log(t, "print", Some(j.printer), &format!("{} {how}: {used}", j.file))?;
        self.count_prints(t)
    }

    /// The slicer's figures, as the printer keeps them. They arrive at the start, or after a missed print.
    fn on_file_detail(&mut self, id: i64, t: Ms, r: &Value) -> Res<()> {
        let Some(file) = r["filename"].as_str() else { return Ok(()) };
        // Only the newest print of this name: the file may have been replaced since the earlier ones.
        let Some(mut j) = self.led.jobs_where("printer=?1 ORDER BY started DESC, id DESC LIMIT 5", [id])?.into_iter().find(|j| j.file == file && j.planned_g.is_none()) else {
            return Ok(());
        };
        j.planned_g = num(&r["total_filament_used"]).filter(|g| *g > 0.0);
        j.planned_mm = num(&r["total_filament_mm"]).filter(|mm| *mm > 0.0);
        j.planned_s = r["print_time"].as_u64().or(j.planned_s);
        j.layers = r["layer"].as_u64().unwrap_or(0).max(j.layers);
        j.size = r["size"].as_u64().or(j.size);
        // A file that was found by its name alone may be another version.
        if let (Some(a), Some(b)) = (j.info.as_ref().and_then(|i| i.slicer_g), j.planned_g) {
            if j.live && (a - b).abs() > 0.02 {
                j.info = None;
                self.led.save_info(&j)?;
            }
        }
        let color = &r["color_map"][0];
        j.color = color["color"].as_str().map(String::from).or(j.color);
        j.material = color["name"].as_str().map(String::from).or(j.material);
        self.led.save_job(&j)?;
        self.match_file(&mut j)?;
        self.led.sync(j.id)?;
        if j.missed && !j.live {
            self.log_end(t, &j)?;
        }
        Ok(())
    }

    /// Looks for the printed file in the print folders, so that its layers are known during the print.
    fn match_file(&self, j: &mut Job) -> Res<bool> {
        if j.info.is_some() {
            return Ok(false);
        }
        let Some(planned) = j.planned_g else { return self.match_name(j) };
        if let Some(i) = self.sent.get(&(j.printer, j.file.clone())).filter(|i| i.slicer_g.is_some_and(|g| (g - planned).abs() < 0.02)) {
            j.info = Some(i.clone());
            self.led.save_info(j)?;
            return Ok(true);
        }
        // Klipper names the folder, too.
        let plain_name = j.file.rsplit('/').next().unwrap_or("");
        let hit = self.files.iter().find(|f| {
            let Some(i) = &f.info else { return false };
            let name = std::path::Path::new(&f.path).file_name().is_some_and(|n| n.to_string_lossy() == plain_name);
            i.slicer_g.is_some_and(|g| (g - planned).abs() < 0.02)
                && (j.layers == 0 || i.layer_start_mm.len() as u64 == j.layers)
                && (name || j.size == Some(f.size))
        });
        let Some(hit) = hit else { return Ok(false) };
        j.info.clone_from(&hit.info);
        self.led.save_info(j)?;
        Ok(true)
    }

    /// Bambu Lab's printers give no weight, and often not the file either. Then the name and the number of
    /// layers have to do, but only while they leave no doubt.
    fn match_name(&self, j: &mut Job) -> Res<bool> {
        if self.printer(j.printer)?.kind != crate::connect::Kind::Bambu {
            return Ok(false);
        }
        let mut hits = self.files.iter().filter_map(|f| {
            let name = std::path::Path::new(&f.path).file_name()?.to_string_lossy();
            f.info.as_ref().filter(|i| buddy_recorder::bambu::is_same(&j.file, j.layers, &name, i))
        });
        let Some(first) = hits.next() else { return Ok(false) };
        if hits.any(|i| i.slicer_g != first.slicer_g) {
            return Ok(false);
        }
        j.info = Some(first.clone());
        self.led.save_info(j)?;
        Ok(true)
    }

    /// Called after a folder scan: a running print may have been waiting for its file.
    pub fn match_running(&mut self) -> Res<()> {
        for mut j in self.led.jobs_where("live=1 AND info IS NULL", [])? {
            self.match_file(&mut j)?;
        }
        Ok(())
    }

    /// Settles how prints ended and adds those that ran while the app was closed.
    fn on_history(&mut self, id: i64, t: Ms, r: &Value, asks: &mut Vec<Ask>) -> Res<()> {
        self.keep_record(id, r)?;
        let since = self.printer(id)?.added;
        let current = self.live.get(&id).and_then(|l| l.job).map(|j| j.0);
        let by_end = self.printer(id)?.kind == crate::connect::Kind::Octoprint;
        let mut entries: Vec<&Value> = r["history_task_list"].as_array().into_iter().flatten().collect();
        entries.sort_by_key(|h| h["begin_time"].as_i64());
        // Only prints that can still matter are compared, so a long history stays cheap.
        let from = entries.iter().filter_map(|h| h["begin_time"].as_i64()).min().unwrap_or(0).saturating_mul(1000) - 30 * 24 * HOUR;
        let ids = Value::from_iter(entries.iter().filter_map(|h| h["task_id"].as_str())).to_string();
        let known = self.led.jobs_where("printer=?1 AND (started>=?2 OR uuid IN (SELECT value FROM json_each(?3)))", params![id, from, ids])?;
        let mut past = Vec::new();
        for h in entries {
            let (Some(uuid), Some(begin), Some(end)) = (h["task_id"].as_str(), h["begin_time"].as_i64(), h["end_time"].as_i64()) else { continue };
            if end < begin {
                continue;
            }
            let (begin, end) = (begin * 1000, end * 1000);
            let result = match h["task_status"].as_i64() {
                Some(1) => "completed",
                Some(2 | 3) => "stopped",
                _ => continue,
            };
            let file = h["task_name"].as_str().unwrap_or("");
            let old = known.iter().find(|j| match &j.uuid {
                Some(u) => u == uuid,
                None if j.file != file => false,
                // OctoPrint tells the end; the start is worked out from it, without the pauses.
                None if by_end => j.ended.map_or(j.started < end, |x| (x - end).abs() < 300_000),
                None => (j.started - begin).abs() < 600_000,
            });
            match old {
                Some(j) if Some(j.id) == current => {}
                Some(j) if j.result.is_none() => {
                    let mut j = Job { uuid: j.uuid.clone().or(Some(uuid.into())), ..j.clone() };
                    // Still open here means that nobody watched it end.
                    j.missed |= j.live;
                    (j.live, j.result, j.ended) = (false, Some(result.into()), Some(end.max(j.started)));
                    j.fed_mm = num(&h["used_mm"]).map(|mm| Count::on(j.mark.count, mm, None).fed).or(j.fed_mm);
                    self.led.save_job(&j)?;
                    self.led.sync(j.id)?;
                    self.log_end(t, &j)?;
                }
                // So that the next print of the same file is not taken for this one.
                Some(j) if j.uuid.is_none() => self.led.save_job(&Job { uuid: Some(uuid.into()), ..j.clone() })?,
                Some(_) => {}
                None if begin >= since && !file.is_empty() => {
                    let mut j = Job { printer: id, uuid: Some(uuid.into()), started: begin, ended: Some(end), result: Some(result.into()), file: file.into(), missed: true, fed_mm: num(&h["used_mm"]), ..Default::default() };
                    self.led.add_job(&mut j)?;
                    let how = if result == "completed" { "finished" } else { "was stopped" };
                    self.log(t, if result == "completed" { "print" } else { "warn" }, Some(id), &format!("{file} {how} while the app was closed{}", if result == "completed" || j.fed_mm.is_some() { "" } else { ". Weigh the spool: the filament it used is not known" }))?;
                    asks.push((protocol::GET_FILE_DETAIL, json!({"storage_media": "local", "filename": file})));
                }
                None if !file.is_empty() => past.push((uuid, file, begin, end, result, num(&h["grams"]))),
                None => {}
            }
        }
        self.keep_past(id, &past, asks)?;
        // Nothing prints and the printer has no record: the print is over all the same.
        if current.is_none() && self.live.get(&id).is_some_and(|l| l.tracker.state()["machine_status"]["status"].as_i64() == Some(1)) {
            // Some keep no record, but still show how their last print ended.
            let last = self.live[&id].tracker.state()["print_status"].clone();
            let result = match last["state"].as_str() { Some("complete") => Some("completed"), Some("cancelled") => Some("stopped"), _ => None };
            for mut j in self.led.jobs_where("+printer=?1 AND live=1", [id])? {
                (j.live, j.ended, j.missed) = (false, Some(t), true);
                if let Some(how) = result.filter(|_| !j.file.is_empty() && last["filename"] == j.file.as_str()) {
                    j.result = Some(how.into());
                    j.mark.layer = j.mark.layer.max(last["current_layer"].as_u64().unwrap_or(0));
                    j.fed_mm = num(&last["used_mm"]).filter(|_| how == "stopped").map(|mm| Count::on(j.mark.count, mm, None).fed).or(j.fed_mm);
                    self.led.save_job(&j)?;
                    self.led.sync(j.id)?;
                    self.log_end(t, &j)?;
                    continue;
                }
                self.led.save_job(&j)?;
                self.led.sync(j.id)?;
                self.log(t, "warn", Some(id), &format!("{} ended while the app was closed; its filament use is an estimate", j.file))?;
            }
        }
        Ok(())
    }

    /// The next sliced file worth fetching from an idle printer.
    pub fn wanted_file(&mut self, id: i64, t: Ms) -> Res<Option<(i64, String)>> {
        // The printer handles one file at a time.
        if self.sends.get(&id).is_some_and(|s| s.problem.is_none()) {
            return Ok(None);
        }
        let Some(l) = self.live.get_mut(&id) else { return Ok(None) };
        if l.link != Link::Connected || t < l.next_try || l.tracker.state()["machine_status"]["status"].as_i64() != Some(1) {
            return Ok(None);
        }
        // For a finished print the slicer's own total will do if the file cannot be had.
        let day = t - 3 * 86_400_000;
        let list = self.led.jobs_where("printer=?1 AND live=0 AND info IS NULL AND started>?2 ORDER BY started DESC", params![id, day])?;
        let Some(mut j) = list.into_iter().find(|j| j.tries < MAX_TRIES && !j.file.is_empty()) else { return Ok(None) };
        j.tries += 1;
        l.next_try = t + 5000 * i64::from(j.tries * j.tries);
        self.led.save_job(&j)?;
        Ok(Some((j.id, j.file)))
    }

    pub fn on_file(&mut self, job: i64, t: Ms, r: Result<GcodeInfo, String>) -> Res<()> {
        let mut j = self.led.job(job)?;
        let info = match r {
            Ok(i) if i.total_mm > 0.0 => i,
            _ => return Ok(()),
        };
        // The name can belong to a newer file by now.
        if let (Some(a), Some(b)) = (info.slicer_g, j.planned_g) {
            if (a - b).abs() > 0.02 {
                j.tries = MAX_TRIES;
                return self.led.save_job(&j);
            }
        }
        let before = j.used(1.24).0;
        j.info = Some(info);
        self.led.save_info(&j)?;
        self.led.sync(job)?;
        let after = j.used(1.24).0;
        if (after - before).abs() >= 0.1 {
            self.log(t, "spool", Some(j.printer), &format!("{} counted from its sliced file: {after:.1} g", j.file))?;
        }
        Ok(())
    }

    /// The question in words for the interface.
    pub fn question_text(&self, q: &Question) -> Res<(String, String)> {
        let name = self.printer(q.printer)?.name;
        let old: Option<Spool> = self.led.loaded(q.printer)?.and_then(|s| self.led.spool(s).ok());
        let old = old.map_or("the old spool".to_string(), |s| s.name);
        Ok(match (q.kind.as_str(), q.mark.filter(|_| q.job.is_some())) {
            ("runout", Some(m)) => (format!("Filament ran out on {name}"), format!("The sensor saw the end of {old} at layer {}. Which spool did you put on?", m.layer)),
            (_, Some(m)) => (format!("Filament was changed on {name}"), format!("New filament went in at layer {}. Which spool is on now?", m.layer)),
            _ => (format!("Filament was changed on {name}"), format!("It was taken out and put in again while nothing was printing. Is {old} still on?")),
        })
    }
}
