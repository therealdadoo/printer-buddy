//! Speaks with Prusa's printers through PrusaLink, the web page of the printer itself or of a Raspberry Pi
//! beside it. It asks every two seconds, and passes the answers on in the common language, the messages of
//! the Centauri Carbon 2 as in `protocol`.
//!
//! PrusaLink reports no filament, only whole percent. The slicer has written into the file where each percent
//! begins, so the file is read once at the start of a print, and the time since the last change says how far
//! the printer is on the way to the next one.
//! Questions go through `Api::get` only. What makes a printer do something is at the end.
use crate::gcode::Track;
use crate::http::{bad, encode};
use crate::octoprint::{detail_of, local, End};
use crate::protocol;
use crate::rest::{self, announced, num, Api, Desk, Fail, Place};
use crate::session::{Command, Update};
use serde_json::{json, Value};
use std::io::{self, BufReader, Read, Seek};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::time::{Duration, Instant};

/// The printer has a small computer that also has to print.
const EVERY: Duration = Duration::from_secs(2);
const ORDER: Duration = Duration::from_secs(30);
/// A file larger than this would keep the printer busy for too long during a print.
const MAX_FILE: u64 = 200 << 20;
const ASKS: &str = "The printer asks for something. Look at its screen.";

#[derive(Debug, Clone)]
pub struct Config {
    pub place: Place,
    pub key: Option<String>,
    pub retry: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub place: Place,
    pub name: String,
    /// Empty until it lets the app in.
    pub serial: String,
    pub needs_key: bool,
}

/// Is there a PrusaLink at this place?
pub fn probe(place: &Place, key: Option<&str>) -> Result<Found, String> {
    let mut api = Api::new(&place.host, place.port.unwrap_or(80), key);
    let place = Place { port: place.port.filter(|p| *p != 80), ..place.clone() };
    let version = match api.get("/api/version") {
        Ok(v) if v["text"].as_str().is_some_and(|t| t.starts_with("PrusaLink")) => v,
        // The printer itself asks with the first name, the Raspberry Pi with the second.
        Err(Fail::Key) if api.asks.contains("Printer API") || api.asks.contains("Administrator") => {
            return Ok(Found { name: place.host.clone(), place, serial: String::new(), needs_key: true });
        }
        Err(Fail::Lost(e)) if api.code == 0 => return Err(Fail::Lost(e).words()),
        _ => return Err("The address answers, but PrusaLink does not run there.".into()),
    };
    let info = api.get("/api/v1/info").unwrap_or_default();
    let word = |v: &Value| v.as_str().map(str::trim).filter(|t| !t.is_empty()).map(String::from);
    let name = word(&info["name"]).or(word(&info["hostname"])).or(word(&version["hostname"])).unwrap_or_else(|| place.host.clone());
    let id = word(&info["serial"]).unwrap_or_else(|| place.to_string());
    Ok(Found { serial: format!("prusa-{id}"), place, name, needs_key: false })
}

pub fn search(wait: Duration, key: Option<&str>) -> Vec<Found> {
    announced("_prusalink", wait).into_iter().filter_map(|ip| probe(&Place { host: ip.to_string(), port: None }, key).ok()).collect()
}

/// The print that is followed.
#[derive(Default)]
struct Run {
    /// The printer's number for it, 0 before the first.
    id: i64,
    file: String,
    /// Where its file can be had.
    source: String,
    size: u64,
    on: bool,
    percent: f64,
    /// Seconds of printing, and when the percent changed. None where that was not seen.
    ran: f64,
    since: Option<f64>,
    /// How long the last percent took.
    pace: Option<f64>,
    flow: Option<f64>,
    track: Option<Track>,
    end: Option<&'static str>,
}

/// One look at the printer. `job` says more than `status`, and is asked for each new print.
#[derive(Debug, Default, Clone)]
struct Look {
    status: Value,
    job: Value,
}

impl Look {
    fn state(&self) -> &str {
        self.status["printer"]["state"].as_str().unwrap_or("")
    }
}

/// The name of a file with its folders, and where it can be had.
fn name(file: &Value) -> Option<(String, String)> {
    let leaf = file["display_name"].as_str().or(file["name"].as_str()).filter(|n| !n.is_empty())?;
    // "/usb/FOLDER" at the printer itself, and "/local/folder/name" at a Raspberry Pi.
    let path = file["path"].as_str().unwrap_or("").trim_matches('/');
    let mut parts: Vec<&str> = path.split('/').skip(1).collect();
    if parts.last() == Some(&leaf) || file["name"].as_str().is_some_and(|n| parts.last() == Some(&n)) {
        parts.pop();
    }
    parts.push(leaf);
    Some((parts.join("/"), file["refs"]["download"].as_str().unwrap_or("").to_string()))
}

impl Run {
    /// Takes one look. True when a print has just begun or ended.
    fn see(&mut self, l: &Look) -> bool {
        let (job, state) = (&l.status["job"], l.state());
        let id = job["id"].as_i64().filter(|_| matches!(state, "PRINTING" | "PAUSED" | "ATTENTION"));
        // A question before a print still comes with the number of the one before.
        if let Some(id) = id.filter(|_| self.on || state != "ATTENTION") {
            let other = !self.on || id != self.id;
            if other {
                *self = Run { id, on: true, ..Default::default() };
            }
            self.on = true;
            if let Some((file, source)) = name(&l.job["file"]).filter(|_| l.job["id"] == id) {
                (self.file, self.source) = (file, source);
                self.size = l.job["file"]["size"].as_u64().unwrap_or(0);
            }
            let ran = num(&job["time_printing"]).unwrap_or(self.ran);
            let now = num(&job["progress"]).unwrap_or(0.0).clamp(0.0, 100.0);
            if now > self.percent || (other && ran < 30.0) {
                // Only a change of one says how long one takes.
                self.pace = self.since.filter(|_| now - self.percent <= 1.0).map(|s| ran - s).filter(|s| *s > 0.0).or(self.pace);
                self.since = (!other || ran < 30.0).then_some(ran);
                self.percent = now;
            }
            self.ran = ran.max(self.ran);
            // Zero where no nozzle is chosen.
            self.flow = num(&l.status["printer"]["flow"]).map(|f| f / 100.0).filter(|f| (0.1..=5.0).contains(f)).or(self.flow);
            return other;
        }
        // Busy, it homes again after a crash, or ends a stopped print.
        if !self.on || matches!(state, "BUSY" | "PRINTING" | "PAUSED" | "ATTENTION") {
            return false;
        }
        self.on = false;
        self.end = Some(match state {
            "FINISHED" => "complete",
            "STOPPED" => "cancelled",
            "ERROR" => "error",
            _ if self.percent >= 99.0 => "complete",
            _ => "cancelled",
        });
        true
    }

    /// Filament and layer.
    fn at(&self) -> Option<(f64, u32)> {
        let t = self.track.as_ref()?;
        if self.end == Some("complete") {
            return Some(t.at(u64::MAX));
        }
        // Some versions tell parts of a percent.
        let whole = self.percent.floor();
        let part = self.percent - whole;
        let one = self.pace.or(t.info.time_s.map(|s| s as f64 / 100.0)).filter(|s| *s > 0.0);
        let within = match (part > 0.0, self.since.zip(one)) {
            (true, _) => part,
            (_, Some((since, one))) => (self.ran - since) / one,
            _ => 0.5,
        };
        Some(t.at_part(whole as u8, within))
    }
}

fn status(l: &Look, run: &Run) -> Value {
    let p = &l.status["printer"];
    let cold = |to: &str, now: &str| num(&p[to]).zip(num(&p[now])).is_some_and(|(to, now)| to > 0.0 && now < to - 5.0);
    let at = run.at();
    let begun = at.map_or(run.percent > 0.0, |a| a.0 > 0.0);
    let own = p["status_printer"]["message"].as_str().filter(|m| p["status_printer"]["ok"] == false && !m.is_empty());
    let (status, sub, state, message) = match (run.on, l.state()) {
        (true, "PAUSED") => (2, 2502, "paused", None),
        (true, "ATTENTION") => (2, 2502, "paused", Some(ASKS)),
        (true, _) if !begun && cold("target_bed", "temp_bed") => (2, 1405, "printing", None),
        (true, _) if !begun && cold("target_nozzle", "temp_nozzle") => (2, 1045, "printing", None),
        (true, _) => (2, 2075, "printing", None),
        (_, "ERROR") => (protocol::NOT_READY, 0, run.end.unwrap_or(""), Some(own.unwrap_or("The printer reports an error. Look at its screen."))),
        (_, "ATTENTION") => (protocol::NOT_READY, 0, run.end.unwrap_or(""), Some(ASKS)),
        (_, "BUSY") => (protocol::BUSY, 0, run.end.unwrap_or(""), None),
        _ => (1, 0, run.end.unwrap_or("standby"), None),
    };
    let done = if run.end == Some("complete") { 100.0 } else { run.percent };
    let mut print = json!({"state": state, "filename": run.file, "current_layer": at.map_or(0, |a| a.1)});
    if run.id > 0 {
        print["uuid"] = json!(run.id.to_string());
        print["progress"] = json!(done);
        print["total_duration"] = json!(run.ran);
        if let (Some(a), Some(t)) = (at, &run.track) {
            print["used_mm"] = json!(a.0);
            print["flow"] = json!(run.flow);
            print["total_layer"] = json!(t.info.layer_start_mm.len());
        }
        if let Some(s) = num(&l.status["job"]["time_remaining"]).filter(|_| run.on) {
            print["remaining_time_sec"] = json!(s);
        }
    }
    json!({
        "machine_status": {"status": status, "sub_status": sub, "progress": if status == 2 { done } else { 0.0 }, "exception_status": [], "message": message},
        "print_status": print,
        "extruder": {"temperature": p["temp_nozzle"], "target": p["target_nozzle"]}, "heater_bed": {"temperature": p["temp_bed"], "target": p["target_bed"]},
        "gcode_move": {"x": p["axis_x"], "y": p["axis_y"], "z": p["axis_z"]},
    })
}

/// Runs until told to stop, reconnecting as needed.
pub fn run(cfg: &Config, commands: &Receiver<Command>, emit: &SyncSender<Update>) {
    let mut run = Run::default();
    loop {
        match follow(cfg, &mut run, commands, emit) {
            End::Stop => return,
            End::WrongCode => {
                let _ = emit.send(Update::WrongCode);
                return;
            }
            End::Lost(why) => {
                if emit.send(Update::Disconnected(why)).is_err() {
                    return;
                }
            }
        }
        let until = Instant::now() + cfg.retry;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match commands.recv_timeout(left) {
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
        }
    }
}

fn api(cfg: &Config) -> Api {
    Api::new(&cfg.place.host, cfg.place.port.unwrap_or(80), cfg.key.as_deref())
}

fn look(api: &mut Api, run: &Run) -> Result<Look, Fail> {
    let status = api.get("/api/v1/status")?;
    let new = status["job"]["id"].as_i64().is_some_and(|id| id != run.id || run.file.is_empty());
    let job = if new { match api.get("/api/v1/job") { Err(Fail::No(_)) => Value::Null, r => r? } } else { Value::Null };
    Ok(Look { status, job })
}

fn follow(cfg: &Config, run: &mut Run, commands: &Receiver<Command>, emit: &SyncSender<Update>) -> End {
    let mut api = api(cfg);
    let about = match attributes(&mut api) {
        Ok(a) => a,
        Err(f) => return f.into(),
    };
    if emit.send(Update::Connected).is_err() {
        return End::Stop;
    }
    let tell = |method: u32, result: Value| emit.send(Update::Message(json!({"method": method, "result": result}))).is_ok();
    tell(protocol::GET_ATTRIBUTES, about);
    let (to, answers) = channel();
    let mut desk = Desk { to, open: 0 };
    let mut done = Vec::new();
    let (hand, tracks) = channel::<(i64, Option<Track>)>();
    // For which print the file is on its way, how often it was tried, and when it may be again.
    let mut asked = (0, 0, Instant::now());
    loop {
        let l = match look(&mut api, run) {
            Ok(l) => l,
            Err(f) => return f.into(),
        };
        run.see(&l);
        while let Ok((id, t)) = tracks.try_recv() {
            match t.filter(|_| id == run.id) {
                Some(t) => {
                    tell(protocol::GET_FILE_DETAIL, detail_of(&run.file, run.size, &t.info));
                    run.track = Some(t);
                }
                // The wireless connection of these printers is weak.
                None => asked.2 = Instant::now() + Duration::from_secs(30),
            }
        }
        if run.on && run.track.is_none() && !run.source.is_empty() && run.size <= MAX_FILE {
            if asked.0 != run.id {
                asked = (run.id, 0, Instant::now());
            }
            if asked.1 < 4 && Instant::now() >= asked.2 {
                asked.1 += 1;
                asked.2 = Instant::now() + Duration::from_secs(3600);
                fetch(cfg, run, &hand);
            }
        }
        if !tell(protocol::GET_STATUS, status(&l, run)) {
            return End::Stop;
        }
        // Answers to orders follow the state after them, so that nobody acts on an old one.
        for a in done.drain(..) {
            if emit.send(Update::Message(a)).is_err() {
                return End::Stop;
            }
        }
        let until = Instant::now() + EVERY;
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            if let Ok(a) = answers.try_recv() {
                desk.open -= 1;
                done.push(a);
                break;
            }
            let left = if desk.open > 0 { left.min(Duration::from_millis(50)) } else { left };
            match commands.recv_timeout(left) {
                // The next look answers this one.
                Ok(Command::Ask(protocol::GET_STATUS, _)) => break,
                Ok(Command::Ask(protocol::GET_FILE_DETAIL, q)) if run.track.is_some() && q["filename"] == run.file.as_str() => {
                    if let Some(t) = &run.track {
                        tell(protocol::GET_FILE_DETAIL, detail_of(&run.file, run.size, &t.info));
                    }
                }
                Ok(Command::Ask(method, params)) => answer(&mut api, method, &params, &tell),
                Ok(Command::Start(s)) => start(cfg, &mut desk, &s.file),
                Ok(Command::Light(_)) => missing(&desk.to, protocol::LIGHT, &mut desk.open),
                Ok(Command::Order(o)) => missing(&desk.to, o.method(), &mut desk.open),
                Ok(Command::Camera(_)) => {}
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return End::Stop,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// Reads the sliced file beside the questions. Without it, only the progress is known.
fn fetch(cfg: &Config, run: &Run, hand: &Sender<(i64, Option<Track>)>) {
    let (cfg, id, source, hand) = (cfg.clone(), run.id, run.source.clone(), hand.clone());
    std::thread::spawn(move || {
        let t = bring(&cfg, &source).and_then(|r| Track::read(BufReader::with_capacity(1 << 16, r))).ok();
        let _ = hand.send((id, t.filter(|t| t.info.total_mm > 0.0)));
    });
}

/// `source` as the printer gave it, which is not written the way that web addresses are.
fn bring(cfg: &Config, source: &str) -> io::Result<Box<dyn Read + Send>> {
    let path = if source.contains('%') { source.to_string() } else { local(source) };
    if !path.starts_with('/') || path.contains(char::is_whitespace) {
        return Err(bad("the printer did not say where the file is"));
    }
    rest::download(&api(cfg), &path)
}

fn attributes(api: &mut Api) -> Result<Value, Fail> {
    let version = api.get("/api/version")?;
    let info = match api.get("/api/v1/info") { Err(Fail::No(_)) => Value::Null, r => r? };
    let firmware = ["firmware", "printer", "server"].iter().find_map(|k| version[k].as_str().filter(|t| !t.is_empty()));
    Ok(json!({"software_version": {"ota_version": firmware}, "limits": {"diameter": num(&info["nozzle_diameter"]).or(num(&version["nozzle_diameter"])).filter(|d| *d > 0.0)}, "camera_connected": false, "camera": null}))
}

/// The storage that takes files: "usb" at the printer itself, "local" at a Raspberry Pi.
fn storage(api: &mut Api) -> Result<Value, Fail> {
    let v = api.get("/api/v1/storage")?;
    let one = v["storage_list"].as_array().into_iter().flatten().find(|s| s["available"] == true && s["read_only"] != true && s["path"].as_str().is_some_and(|p| p.trim_matches('/') != "internal"));
    one.cloned().ok_or_else(|| Fail::No("no USB drive is in the printer".into()))
}

/// Where the web service has this file.
fn place_of(api: &mut Api, file: &str) -> Result<String, Fail> {
    let s = storage(api)?;
    Ok(format!("/api/v1/files/{}/{}", encode(s["path"].as_str().unwrap_or("").trim_matches('/')), local(file)))
}

/// Answers a question of the app. All of these only read.
fn answer(api: &mut Api, method: u32, params: &Value, tell: &dyn Fn(u32, Value) -> bool) {
    let result = match method {
        protocol::GET_ATTRIBUTES => attributes(api).ok(),
        // It keeps no list of its prints.
        protocol::GET_HISTORY => Some(json!({"history_task_list": []})),
        protocol::GET_DISK => storage(api).ok().map(|s| json!({"free_bytes": s["free_space"], "total_bytes": s["total_space"]})),
        protocol::GET_FILE_DETAIL => {
            let file = params["filename"].as_str().unwrap_or("");
            Some(match place_of(api, file).and_then(|p| api.get(&p)) {
                Ok(f) => json!({"error_code": 0, "filename": file, "size": f["size"], "color_map": []}),
                Err(f) => json!({"error_code": 1021, "error": f.words(), "filename": file}),
            })
        }
        _ => None,
    };
    if let Some(r) = result {
        tell(method, r);
    }
}

/// Brings a sliced file back.
pub fn download(cfg: &Config, file: &str) -> io::Result<Box<dyn Read + Send>> {
    let mut api = api(cfg);
    let f = place_of(&mut api, file).and_then(|p| api.get(&p)).map_err(|f| bad(&f.words()))?;
    bring(cfg, f["refs"]["download"].as_str().unwrap_or(""))
}

/// Stores a file under `name`. It does not start it. See `rest::upload`.
pub fn upload(cfg: &Config, name: &str, file: &mut (impl Read + Seek), sent: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let mut api = api(cfg);
    let path = place_of(&mut api, name).map_err(|f| bad(&f.words()))?;
    let head = format!("PUT {path} HTTP/1.1\r\n{}Content-Type: application/octet-stream\r\nOverwrite: ?1\r\nPrint-After-Upload: ?0\r\n", api.headers());
    rest::hand_over(&api, &head, "", "", file, sent)
}

// From here on, the printer does something.

/// PrusaLink has no orders for heat, movement or light.
fn missing(to: &Sender<Value>, method: u32, open: &mut usize) {
    *open += 1;
    let _ = to.send(json!({"method": method, "result": {"error_code": -1, "error": "PrusaLink has no order for this"}}));
}

fn start(cfg: &Config, desk: &mut Desk, file: &str) {
    let (mut api, to, file) = (api(cfg), desk.to.clone(), file.to_string());
    desk.open += 1;
    api.patience = Some(ORDER);
    std::thread::spawn(move || {
        let r = place_of(&mut api, &file).and_then(|p| api.call("POST", &p, None));
        let result = match r {
            Ok(_) => json!({"error_code": 0}),
            Err(f) => json!({"error_code": -1, "error": f.words()}),
        };
        let _ = to.send(json!({"method": protocol::START_PRINT, "result": result}));
    });
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(state: &str, job: Option<(i64, f64, f64)>) -> Look {
        let mut s = json!({"printer": {"state": state, "temp_nozzle": 215.0, "target_nozzle": 215.0, "temp_bed": 60.0, "target_bed": 60.0, "axis_z": 1.2, "flow": 100, "speed": 100, "fan_print": 5000}});
        if let Some((id, percent, ran)) = job {
            s["job"] = json!({"id": id, "progress": percent, "time_remaining": 90, "time_printing": ran});
        }
        Look { status: s, job: json!({"id": job.map(|j| j.0), "file": {"name": "CUBE~1.BGC", "display_name": "cube.bgcode", "path": "/usb/TOYS", "size": 900, "refs": {"download": "/usb/TOYS/CUBE~1.BGC"}}}) }
    }

    /// 100 mm in 100 seconds, one per percent, four layers.
    fn track() -> Track {
        let mut f = String::from("; estimated printing time (normal mode) = 1m 40s\nM83\n");
        for p in 0..100 {
            f += &format!("M73 P{p} R1\n{}G1 X1 E1\n", if p % 25 == 0 { ";LAYER_CHANGE\n" } else { "" });
        }
        Track::read((f + "M73 P100 R0\n").as_bytes()).unwrap()
    }

    #[test]
    fn percent_and_time_give_the_filament() {
        let mut r = Run::default();
        assert!(!r.see(&at("IDLE", None)));
        assert_eq!(status(&at("IDLE", None), &r)["machine_status"]["status"], 1);
        let look = |r: &mut Run, state: &str, percent: f64, ran: f64| {
            let l = at(state, Some((7, percent, ran)));
            r.see(&l);
            status(&l, r)
        };
        let v = look(&mut r, "PRINTING", 0.0, 0.0);
        assert_eq!((&v["print_status"]["filename"], &v["print_status"]["uuid"], &v["print_status"]["used_mm"]), (&json!("TOYS/cube.bgcode"), &json!("7"), &Value::Null));
        r.track = Some(track());
        let used = |v: &Value| v["print_status"]["used_mm"].as_f64().unwrap();
        assert!(used(&look(&mut r, "PRINTING", 0.0, 0.5)) < 0.8);
        look(&mut r, "PRINTING", 30.0, 30.0);
        let v = look(&mut r, "PRINTING", 30.0, 30.5);
        assert!((used(&v) - 30.5).abs() < 0.4, "{v}");
        assert_eq!(v["print_status"]["current_layer"], 2);
        // A long wait within one percent does not run on.
        assert!(used(&look(&mut r, "PRINTING", 30.0, 90.0)) < 31.3);
        assert_eq!(look(&mut r, "PAUSED", 30.0, 90.0)["print_status"]["state"], "paused");
        let v = look(&mut r, "ATTENTION", 30.0, 90.0);
        assert_eq!((&v["machine_status"]["status"], &v["machine_status"]["message"]), (&json!(2), &json!(ASKS)));
        // It parks and homes after a crash: that is still the same print.
        assert!(!r.see(&at("BUSY", None)) && r.on);
        assert!(r.see(&at("STOPPED", None)));
        let v = status(&at("STOPPED", None), &r);
        assert_eq!((&v["print_status"]["state"], &v["machine_status"]["status"]), (&json!("cancelled"), &json!(1)));
        assert!((used(&v) - 31.0).abs() < 0.4, "{v}");
        // The next question comes with the old number: nothing prints.
        let v = look(&mut r, "ATTENTION", 0.0, 0.0);
        assert_eq!(v["machine_status"]["status"], protocol::NOT_READY);
        let l = at("PRINTING", Some((8, 0.0, 0.0)));
        assert!(r.see(&l) && r.track.is_none());
        r.track = Some(track());
        r.see(&at("PRINTING", Some((8, 99.0, 99.0))));
        assert!(r.see(&at("IDLE", None)));
        let v = status(&at("IDLE", None), &r);
        assert_eq!((&v["print_status"]["state"], used(&v)), (&json!("complete"), 100.0));
    }

    #[test]
    fn a_print_that_already_runs_is_taken_in_the_middle_of_its_percent() {
        let mut r = Run::default();
        r.see(&at("PRINTING", Some((3, 50.0, 700.0))));
        r.track = Some(track());
        assert_eq!(r.since, None);
        assert!((r.at().unwrap().0 - 50.5).abs() < 0.4);
        r.see(&at("PRINTING", Some((3, 51.0, 710.0))));
        assert_eq!((r.since, r.pace), (Some(710.0), None));
        r.see(&at("PRINTING", Some((3, 52.0, 724.0))));
        assert_eq!(r.pace, Some(14.0));
    }

    #[test]
    fn names_at_the_printer_and_at_a_raspberry_pi() {
        let n = |v: Value| name(&v).unwrap().0;
        assert_eq!(n(json!({"name": "A~1.GCO", "display_name": "a long name.gcode", "path": "/usb"})), "a long name.gcode");
        assert_eq!(n(json!({"name": "a.gcode", "display_name": "a.gcode", "path": "/local/sub/a.gcode"})), "sub/a.gcode");
        assert!(name(&json!({})).is_none());
    }

    #[test]
    fn faults_and_other_work_are_told() {
        let r = Run::default();
        let s = |state: &str| status(&at(state, None), &r)["machine_status"].clone();
        assert_eq!((&s("ERROR")["status"], &s("BUSY")["status"], &s("READY")["status"], &s("FINISHED")["status"]), (&json!(protocol::NOT_READY), &json!(protocol::BUSY), &json!(1), &json!(1)));
        assert!(s("ERROR")["message"].as_str().unwrap().contains("screen"));
    }
}
