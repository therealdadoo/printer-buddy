//! Speaks with printers behind OctoPrint. It asks about once a second, and passes the answers on in the
//! common language, the messages of the Centauri Carbon 2 as in `protocol`.
//!
//! OctoPrint sends the sliced file to the printer line by line and tells how far it has come in it. The
//! file is read once at the start of a print, and then that place says filament and layer exactly.
//! Questions go through `Api::get` only. The few functions that make a printer do something are at the end.
use crate::gcode::{GcodeInfo, Track};
use crate::http::encode;
use crate::protocol::{self, Order};
use crate::rest::{self, announced, num, split, Api, Desk, Fail, Place};
use crate::session::{Command, Update};
use serde_json::{json, Value};
use std::io::{self, BufReader, Read, Seek};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender, SyncSender};
use std::time::{Duration, Instant};

/// Its own port, if no other is in front of it.
const PORT: u16 = 5000;
const EVERY: Duration = Duration::from_secs(1);
const EVERY_IDLE: Duration = Duration::from_secs(2);
/// OctoPrint answers an order as soon as it has passed it on.
const ORDER: Duration = Duration::from_secs(30);
/// A file larger than this would take a small computer too long to hand over during a print.
const MAX_FILE: u64 = 400 << 20;
/// How many prints are taken from its list of files.
const HISTORY: usize = 50;

#[derive(Debug, Clone)]
pub struct Config {
    pub place: Place,
    pub key: Option<String>,
    pub retry: Duration,
}

/// An OctoPrint that was found on the network.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub place: Place,
    pub name: String,
    /// Empty until it lets the app in.
    pub serial: String,
    pub needs_key: bool,
}

/// Is this OctoPrint? The answer has no content, which no other web page gives here.
fn is_there(api: &mut Api) -> Result<bool, Fail> {
    match api.get("/plugin/appkeys/probe") {
        Err(Fail::Lost(e)) if api.code == 0 => Err(Fail::Lost(e)),
        _ => Ok(api.code == 204),
    }
}

/// Is there an OctoPrint at this place? Without a port, that of web pages is tried, and its own.
pub fn probe(place: &Place, key: Option<&str>) -> Result<Found, String> {
    let ports = place.port.map_or(vec![80, PORT], |p| vec![p]);
    let mut first = None;
    for port in ports {
        let mut api = Api::new(&place.host, port, key);
        let there = Place { host: place.host.clone(), port: (port != 80).then_some(port) };
        match is_there(&mut api) {
            Ok(true) => {}
            Ok(false) => continue,
            Err(e) => { first.get_or_insert(e.words()); continue }
        }
        return match (api.get("/api/version"), api.get("/api/connection")) {
            (Ok(_), Ok(_)) => {
                let set = api.get("/api/settings").unwrap_or_default();
                let name = set["appearance"]["name"].as_str().filter(|n| !n.is_empty()).unwrap_or(&place.host).to_string();
                // Its own number where it has one, else the address.
                let id = set["plugins"]["discovery"]["upnpUuid"].as_str().filter(|i| !i.is_empty()).map_or_else(|| there.to_string(), str::to_string);
                Ok(Found { serial: format!("octoprint-{id}"), place: there, name, needs_key: false })
            }
            _ => Ok(Found { place: there, name: place.host.clone(), serial: String::new(), needs_key: true }),
        };
    }
    Err(first.unwrap_or_else(|| "The address answers, but OctoPrint does not run there.".into()))
}

/// Those that announce themselves, as OctoPrint usually does.
pub fn search(wait: Duration, key: Option<&str>) -> Vec<Found> {
    announced("_octoprint", wait).into_iter().filter_map(|ip| probe(&Place { host: ip.to_string(), port: None }, key).ok()).collect()
}

/// Asks OctoPrint to ask its user whether this app may come in. Returns a sign for `allowed`.
pub fn ask_access(place: &Place) -> Result<String, String> {
    let mut api = Api::new(&place.host, place.port.unwrap_or(80), None);
    let v = api.call("POST", "/plugin/appkeys/request", Some(&json!({"app": "Printer Buddy"}))).map_err(|e| e.words())?;
    v["app_token"].as_str().map(str::to_string).ok_or_else(|| "OctoPrint gave no answer to the request.".into())
}

/// None as long as the user has not decided. The question ends when nobody asks for some seconds.
pub fn allowed(place: &Place, sign: &str) -> Result<Option<String>, String> {
    let mut api = Api::new(&place.host, place.port.unwrap_or(80), None);
    match api.get(&format!("/plugin/appkeys/request/{}", encode(sign))) {
        Ok(v) => Ok(v["api_key"].as_str().map(str::to_string)),
        Err(Fail::No(_)) => Err("The request was refused in OctoPrint, or it took too long.".into()),
        Err(e) => Err(e.words()),
    }
}

/// The print that is followed.
#[derive(Default)]
struct Run {
    file: String,
    on: bool,
    /// Where it was in the file when it was last seen printing.
    byte: u64,
    size: u64,
    ran: f64,
    /// The sliced file, once it is here.
    track: Option<Track>,
    /// It has ended: how.
    end: Option<&'static str>,
}

/// One look at OctoPrint.
#[derive(Debug, Default, Clone)]
struct Look {
    job: Value,
    /// Null when OctoPrint is not connected to the printer.
    printer: Value,
}

impl Look {
    fn flag(&self, k: &str) -> bool {
        self.printer["state"]["flags"][k] == true
    }

    /// Also while it stops for a pause, goes on after one, or is told to end.
    fn on(&self) -> bool {
        ["printing", "paused", "pausing", "resuming", "finishing", "cancelling"].iter().any(|f| self.flag(f))
    }
}

/// Files on the card in the printer have the names of others.
fn name(file: &Value) -> Option<String> {
    let path = file["path"].as_str().filter(|p| !p.is_empty())?;
    Some(if file["origin"].as_str().is_none_or(|o| o == "local") { path.into() } else { format!("sd:{path}") })
}

impl Run {
    /// Takes one look. True when a print has just begun or ended.
    fn see(&mut self, l: &Look) -> bool {
        let p = &l.job["progress"];
        let file = name(&l.job["job"]["file"]).unwrap_or_default();
        let (on, ran) = (l.on(), num(&p["printTime"]));
        // Another file, or the clock began again.
        let other = on && (!self.on || file != self.file || ran.is_some_and(|r| r + 5.0 < self.ran));
        let ended = self.on && !on;
        if other {
            *self = Run { file: file.clone(), ..Default::default() };
        }
        self.on = on;
        if file == self.file && (on || ended) {
            // After a stop, these are empty, and the last look counts.
            self.ran = ran.unwrap_or(self.ran);
            self.byte = p["filepos"].as_u64().unwrap_or(self.byte);
            self.size = l.job["job"]["file"]["size"].as_u64().unwrap_or(self.size);
        }
        if ended {
            self.end = Some(if num(&p["completion"]).is_some_and(|c| c >= 100.0) { "complete" } else { "cancelled" });
        }
        other || ended
    }

    fn done(&self) -> f64 {
        if self.end == Some("complete") { 1.0 } else if self.size == 0 { 0.0 } else { (self.byte as f64 / self.size as f64).clamp(0.0, 1.0) }
    }

    /// Seconds left. The slicer's time counts at the beginning, and the real pace more and more. OctoPrint's
    /// own guess is used where there is no slicer's time.
    fn left(&self, l: &Look) -> Option<f64> {
        let p = self.done();
        let all = self.track.as_ref().and_then(|t| t.info.time_s).map(|t| t as f64);
        match all {
            Some(all) if p > 0.02 => Some((1.0 - p) * all * (1.0 - p) + self.ran * (1.0 - p)),
            Some(all) => Some(all * (1.0 - p)),
            None => num(&l.job["progress"]["printTimeLeft"]),
        }
    }
}

fn status(l: &Look, run: &Run) -> Value {
    if l.printer.is_null() || !l.flag("operational") {
        let why = l.job["error"].as_str().or(l.printer["state"]["error"].as_str()).filter(|e| !e.is_empty());
        let state = l.job["state"].as_str().unwrap_or("");
        // It looks for the printer.
        if ["Opening", "Connecting", "Detecting"].iter().any(|s| state.starts_with(s)) {
            return json!({"machine_status": {"status": 0, "sub_status": 0, "exception_status": [], "message": ""}, "print_status": {"state": "", "filename": ""}});
        }
        let why = why.map_or_else(|| "OctoPrint is not connected to the printer. Is it switched on?".into(), |w| w.chars().take(300).collect::<String>());
        return json!({"machine_status": {"status": protocol::NOT_READY, "sub_status": 0, "exception_status": [], "message": why}, "print_status": {"state": "", "filename": ""}});
    }
    let t = &l.printer["temperature"];
    let cold = |h: &Value| num(&h["target"]).zip(num(&h["actual"])).is_some_and(|(to, now)| to > 0.0 && now < to - 5.0);
    let at = run.track.as_ref().map(|t| t.at(if run.end == Some("complete") { u64::MAX } else { run.byte }));
    let begun = at.map_or(run.ran > 0.0, |a| a.0 > 0.0);
    let (status, sub, state) = if !l.on() {
        (1, 0, run.end.unwrap_or("standby"))
    } else if l.flag("paused") {
        (2, 2502, "paused")
    } else if !begun && cold(&t["bed"]) {
        (2, 1405, "printing")
    } else if !begun && cold(&t["tool0"]) {
        (2, 1045, "printing")
    } else {
        (2, 2075, "printing")
    };
    let done = run.done() * 100.0;
    let mut print = json!({"state": state, "filename": run.file, "current_layer": at.map_or(0, |a| a.1)});
    if !run.file.is_empty() {
        print["progress"] = json!(done);
        print["total_duration"] = json!(run.ran);
        if let (Some(a), Some(t)) = (at, &run.track) {
            print["used_mm"] = json!(a.0);
            print["total_layer"] = json!(t.info.layer_start_mm.len());
        }
        if let Some(s) = run.left(l).filter(|_| status == 2) {
            print["remaining_time_sec"] = json!(s.round());
        }
    }
    let heat = |h: &Value| json!({"temperature": h["actual"], "target": h["target"]});
    let mut v = json!({
        "machine_status": {"status": status, "sub_status": sub, "progress": if status == 2 { done } else { 0.0 }, "exception_status": [], "message": Value::Null},
        "print_status": print, "extruder": heat(&t["tool0"]), "heater_bed": heat(&t["bed"]),
    });
    if let Some(c) = num(&t["chamber"]["actual"]) {
        v["ztemperature_sensor"] = json!({"temperature": c});
    }
    v
}

/// Filament that OctoPrint found in a file, for all nozzles.
fn length(a: &Value) -> Option<f64> {
    let tools = a["filament"].as_object()?;
    Some(tools.values().filter_map(|t| num(&t["length"])).sum::<f64>()).filter(|mm| *mm > 0.0)
}

/// All files in a list with folders, at most this deep.
fn files<'a>(list: &'a Value, into: &mut Vec<&'a Value>, depth: usize) {
    for f in list.as_array().into_iter().flatten() {
        if f["type"] == "folder" {
            if depth < 20 {
                files(&f["children"], into, depth + 1);
            }
        } else {
            into.push(f);
        }
    }
}

/// OctoPrint keeps no list of prints, but with each file when it was last printed, and how that ended.
/// `ahead` is how far its clock is ahead.
fn history(v: &Value, ahead: i64) -> Value {
    let mut all = Vec::new();
    files(&v["files"], &mut all, 0);
    let mut list: Vec<Value> = all.into_iter().filter_map(|f| {
        let last = &f["prints"]["last"];
        let (end, file, good) = (num(&last["date"])?, name(f)?, last["success"].as_bool()?);
        let ran = num(&last["printTime"]).unwrap_or(0.0).max(0.0);
        // How far a stopped print came is not kept.
        Some(json!({"task_id": format!("{file}-{end:.0}"), "task_name": file, "begin_time": (end - ran) as i64 - ahead, "end_time": end as i64 - ahead, "task_status": if good { 1 } else { 2 },
            "used_mm": length(&f["gcodeAnalysis"]).filter(|_| good)}))
    }).collect();
    list.sort_by_key(|h| std::cmp::Reverse(h["end_time"].as_i64()));
    list.truncate(HISTORY);
    json!({"history_task_list": list})
}

fn detail(file: &str, f: &Value) -> Value {
    json!({"error_code": 0, "filename": file, "size": f["size"], "total_filament_mm": length(&f["gcodeAnalysis"]), "color_map": []})
}

/// The same from the file itself, which says much more than OctoPrint does.
pub(crate) fn detail_of(file: &str, size: u64, i: &GcodeInfo) -> Value {
    json!({
        "error_code": 0, "filename": file, "size": size, "print_time": i.time_s, "layer": i.layer_start_mm.len(), "total_filament_used": i.slicer_g.or(i.grams()),
        "total_filament_mm": i.slicer_mm.unwrap_or(i.total_mm), "color_map": [{"color": null, "name": i.material}],
    })
}

/// Its settings know one camera. OctoPrint turns the picture after it has flipped it, to the left.
fn camera(set: &Value, host: &str) -> Value {
    let w = &set["webcam"];
    let url = w["streamUrl"].as_str().filter(|u| w["webcamEnabled"] != false && !u.is_empty() && u.chars().all(|c| c.is_ascii_graphic()));
    let Some((host, port, path)) = url.and_then(|u| split(u, host)) else { return Value::Null };
    json!({"host": host, "port": port, "path": path, "flip_x": w["flipH"] == true, "flip_y": w["flipV"] == true, "turn": if w["rotate90"] == true { 270 } else { 0 }})
}

/// What the profile in OctoPrint says. It has no limits for heat; the firmware has, and these are what a
/// usual printer stands.
fn limits(p: &Value) -> Value {
    let v = &p["volume"];
    let half = |k: &str| num(&v[k]).map(|n| n / 2.0);
    let axis = |k: &str| if v["origin"] == "center" { half(k).map(|h| [-h, h]) } else { num(&v[k]).map(|n| [0.0, n]) };
    json!({"x": axis("width"), "y": axis("depth"), "z": num(&v["height"]).map(|n| [0.0, n]), "nozzle": 260, "bed": if p["heatedBed"] == true { 110 } else { 0 }, "diameter": num(&p["extruder"]["nozzleDiameter"])})
}

pub(crate) enum End {
    Stop,
    WrongCode,
    Lost(String),
}

impl From<Fail> for End {
    fn from(f: Fail) -> End {
        match f {
            Fail::Key => End::WrongCode,
            f => End::Lost(f.words()),
        }
    }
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

fn look(api: &mut Api) -> Result<Look, Fail> {
    let printer = match api.get("/api/printer?exclude=sd") {
        // Not connected to the printer.
        Err(Fail::No(_)) if api.code == 409 => Value::Null,
        r => r?,
    };
    // Asked second, so that a print that has just ended is not taken for one that goes on.
    Ok(Look { job: api.get("/api/job")?, printer })
}

fn follow(cfg: &Config, run: &mut Run, commands: &Receiver<Command>, emit: &SyncSender<Update>) -> End {
    let mut api = api(cfg);
    if let Err(f) = api.get("/api/version") {
        return f.into();
    }
    if emit.send(Update::Connected).is_err() {
        return End::Stop;
    }
    let tell = |method: u32, result: Value| emit.send(Update::Message(json!({"method": method, "result": result}))).is_ok();
    let mut known = false;
    // OctoPrint notes the end of a print with its file a moment later.
    let mut again: Option<Instant> = None;
    let (to, answers) = channel();
    let mut desk = Desk { to, open: 0 };
    let mut done = Vec::new();
    let (hand, tracks) = channel::<(String, Option<Track>)>();
    let mut fetched = String::new();
    loop {
        let l = match look(&mut api) {
            Ok(l) => l,
            Err(f) => return f.into(),
        };
        if !known && !l.printer.is_null() {
            known = true;
            match attributes(&mut api) {
                Ok(a) => { tell(protocol::GET_ATTRIBUTES, a); }
                Err(f) => return f.into(),
            }
        }
        let before = run.on;
        if run.see(&l) {
            fetched.clear();
            if before {
                again = Some(Instant::now() + Duration::from_secs(3));
            }
        }
        while let Ok((file, t)) = tracks.try_recv() {
            if let Some(t) = t.filter(|_| file == run.file) {
                tell(protocol::GET_FILE_DETAIL, detail_of(&file, run.size, &t.info));
                run.track = Some(t);
            }
        }
        if run.on && run.track.is_none() && fetched != run.file && !run.file.is_empty() {
            fetched.clone_from(&run.file);
            fetch(cfg, &run.file, run.size, &hand);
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
        if again.is_some_and(|t| Instant::now() >= t) {
            again = None;
            answer(&mut api, protocol::GET_HISTORY, &Value::Null, &tell);
        }
        let until = Instant::now() + if run.on { EVERY } else { EVERY_IDLE };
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
                Ok(Command::Light(_)) => missing(&mut desk, protocol::LIGHT),
                Ok(Command::Order(o)) => order(cfg, &mut desk, &o),
                Ok(Command::Camera(_)) => {}
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return End::Stop,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

/// Reads the sliced file beside the questions. Without it, only the progress is known.
fn fetch(cfg: &Config, file: &str, size: u64, hand: &Sender<(String, Option<Track>)>) {
    if size > MAX_FILE || file.starts_with("sd:") {
        return;
    }
    let (cfg, file, hand) = (cfg.clone(), file.to_string(), hand.clone());
    std::thread::spawn(move || {
        let t = download(&cfg, &file).and_then(|r| Track::read(BufReader::with_capacity(1 << 16, r))).ok();
        // One that feeds nothing cannot say how much was used.
        let _ = hand.send((file, t.filter(|t| t.info.total_mm > 0.0)));
    });
}

fn attributes(api: &mut Api) -> Result<Value, Fail> {
    // A key may lack a permission for one of these.
    let mut ask = |path: &str| match api.get(path) { Err(Fail::No(_) | Fail::Key) => Ok(Value::Null), r => r };
    let version = ask("/api/version")?;
    let set = ask("/api/settings")?;
    let profile = ask("/api/connection")?["current"]["printerProfile"].as_str().unwrap_or("_default").to_string();
    let profile = ask(&format!("/api/printerprofiles/{}", encode(&profile)))?;
    let camera = camera(&set, &api.host);
    Ok(json!({"software_version": {"ota_version": version["server"]}, "limits": limits(&profile), "camera_connected": !camera.is_null(), "camera": camera}))
}

pub(crate) fn local(file: &str) -> String {
    file.split('/').map(encode).collect::<Vec<_>>().join("/")
}

/// Answers a question of the app. All of these only read.
fn answer(api: &mut Api, method: u32, params: &Value, tell: &dyn Fn(u32, Value) -> bool) {
    let result = match method {
        protocol::GET_ATTRIBUTES => attributes(api).ok(),
        protocol::GET_HISTORY => api.get("/api/files/local?recursive=true").ok().map(|v| history(&v, api.ahead)),
        protocol::GET_DISK => api.get("/api/files/local").ok().map(|v| json!({"free_bytes": v["free"], "total_bytes": v["total"]})),
        protocol::GET_FILE_DETAIL => {
            let file = params["filename"].as_str().unwrap_or("");
            Some(match api.get(&format!("/api/files/local/{}", local(file))) {
                Ok(f) => detail(file, &f),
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
    rest::download(&api(cfg), &format!("/downloads/files/local/{}", local(file)))
}

/// Stores a file in OctoPrint under `name`. It does not start it. See `rest::upload`.
pub fn upload(cfg: &Config, name: &str, file: &mut (impl Read + Seek), sent: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    rest::upload(&api(cfg), "/api/files/local", &[("select", "false"), ("print", "false")], name, file, sent)
}

// From here on, the printer does something.

/// Gives one order, beside the questions.
fn act(cfg: &Config, desk: &mut Desk, method: u32, orders: Vec<(String, Value)>) {
    let (mut api, to) = (api(cfg), desk.to.clone());
    desk.open += 1;
    api.patience = Some(ORDER);
    std::thread::spawn(move || {
        let r = orders.iter().try_for_each(|(path, body)| api.call("POST", path, Some(body)).map(|_| ()));
        let result = match r {
            Ok(()) => json!({"error_code": 0}),
            Err(f) => json!({"error_code": -1, "error": f.words()}),
        };
        let _ = to.send(json!({"method": method, "result": result}));
    });
}

fn missing(desk: &mut Desk, method: u32) {
    desk.open += 1;
    let _ = desk.to.send(json!({"method": method, "result": {"error_code": -1, "error": "it does not have this part"}}));
}

fn start(cfg: &Config, desk: &mut Desk, file: &str) {
    act(cfg, desk, protocol::START_PRINT, vec![(format!("/api/files/local/{}", local(file)), json!({"command": "select", "print": true}))]);
}

/// None for what OctoPrint has no command for.
fn orders(o: &Order) -> Option<Vec<(String, Value)>> {
    Some(match o {
        Order::Home => vec![("/api/printer/printhead".into(), json!({"command": "home", "axes": ["x", "y", "z"]}))],
        Order::Heat { nozzle, bed } => {
            let mut all = Vec::new();
            if let Some(n) = nozzle {
                all.push(("/api/printer/tool".into(), json!({"command": "target", "targets": {"tool0": n}})));
            }
            if let Some(b) = bed {
                all.push(("/api/printer/bed".into(), json!({"command": "target", "target": b})));
            }
            all
        }
        Order::Fan(name, part) if name == "fan" => vec![("/api/printer/command".into(), json!({"command": format!("M106 S{}", (f64::from(*part).min(100.0) * 255.0 / 100.0).round())}))],
        // It does not tell where the nozzle is, so a move could end in the plate.
        Order::Move(..) | Order::Fan(..) => return None,
    })
}

fn order(cfg: &Config, desk: &mut Desk, o: &Order) {
    match orders(o) {
        Some(all) => act(cfg, desk, o.method(), all),
        None => missing(desk, o.method()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(state: &str, flags: &[&str], byte: Option<u64>) -> Look {
        let mut f = json!({"operational": true});
        flags.iter().for_each(|x| f[x] = json!(true));
        Look {
            job: json!({"state": state, "error": null, "job": {"file": {"path": "sub/a.gcode", "origin": "local", "size": 1000}}, "progress": {"filepos": byte, "completion": byte.map(|b| b as f64 / 10.0), "printTime": byte.map(|b| b / 10), "printTimeLeft": 7}}),
            printer: json!({"state": {"text": state, "error": "", "flags": f}, "temperature": {"tool0": {"actual": 200.0, "target": 200.0}, "bed": {"actual": 60.0, "target": 60.0}}}),
        }
    }

    /// 1000 bytes that feed 100 mm in two layers.
    fn track() -> Track {
        let mut f = String::from("M83\n");
        for l in 0..2 {
            f += &format!(";LAYER:{l}\n");
            for _ in 0..25 {
                f += "G1 X100.00 E2\n";
            }
        }
        f += &" ".repeat(999 - f.len());
        f += "\n";
        Track::read(f.as_bytes()).unwrap()
    }

    #[test]
    fn a_print_is_followed_by_its_place_in_the_file() {
        let mut r = Run::default();
        let s = |r: &Run, l: &Look| status(l, r);
        assert!(!r.see(&at("Operational", &["ready"], None)));
        assert_eq!(s(&r, &at("Operational", &["ready"], None))["machine_status"]["status"], 1);
        assert!(r.see(&at("Printing", &["printing"], Some(0))), "it has begun");
        let v = s(&r, &at("Printing", &["printing"], Some(0)));
        assert_eq!((&v["print_status"]["filename"], &v["print_status"]["used_mm"], &v["machine_status"]["sub_status"]), (&json!("sub/a.gcode"), &Value::Null, &json!(2075)));
        r.track = Some(track());
        let l = at("Printing", &["printing"], Some(364));
        assert!(!r.see(&l));
        let v = s(&r, &l);
        assert!((v["print_status"]["used_mm"].as_f64().unwrap() - 50.0).abs() < 2.1, "{v}");
        assert_eq!((&v["print_status"]["total_layer"], &v["print_status"]["remaining_time_sec"]), (&json!(2), &json!(7.0)));
        assert_eq!(s(&r, &at("Paused", &["paused"], Some(364)))["machine_status"]["sub_status"], 2502);
        // Told to stop: OctoPrint forgets the place at once.
        let l = at("Operational", &["ready"], None);
        assert!(r.see(&l));
        let e = s(&r, &l);
        assert_eq!((&e["print_status"]["state"], &e["print_status"]["used_mm"]), (&json!("cancelled"), &v["print_status"]["used_mm"]));
        // The same file again, to its end.
        assert!(r.see(&at("Printing", &["printing"], Some(5))) && r.track.is_none());
        r.track = Some(track());
        let l = at("Operational", &["ready"], Some(1000));
        assert!(r.see(&l));
        let e = s(&r, &l);
        assert_eq!((&e["print_status"]["state"], &e["print_status"]["used_mm"], &e["print_status"]["progress"]), (&json!("complete"), &json!(100.0), &json!(100.0)));
    }

    #[test]
    fn heating_and_faults_are_told() {
        let mut l = at("Printing", &["printing"], Some(0));
        l.printer["temperature"]["bed"]["actual"] = json!(20.0);
        let mut r = Run::default();
        r.see(&l);
        assert_eq!(status(&l, &r)["machine_status"]["sub_status"], 1405);
        l.printer = Value::Null;
        l.job["state"] = json!("Offline");
        let v = status(&l, &r);
        assert_eq!((v["machine_status"]["status"].as_i64(), v["machine_status"]["message"].as_str().unwrap().contains("switched on")), (Some(protocol::NOT_READY), true));
        l.job["error"] = json!("Too many consecutive timeouts");
        assert_eq!(status(&l, &r)["machine_status"]["message"], "Too many consecutive timeouts");
        l.job["state"] = json!("Opening serial connection");
        assert_eq!(status(&l, &r)["machine_status"]["status"], 0);
    }

    #[test]
    fn the_last_print_of_each_file_is_the_history() {
        let h = history(&json!({"files": [
            {"type": "machinecode", "path": "a.gcode", "origin": "local", "gcodeAnalysis": {"filament": {"tool0": {"length": 100.0}, "tool1": {"length": 20.0}}}, "prints": {"last": {"date": 5000.0, "printTime": 600.4, "success": true}}},
            {"type": "folder", "path": "sub", "children": [{"type": "machinecode", "path": "sub/b.gcode", "origin": "local", "gcodeAnalysis": {"filament": {"tool0": {"length": 9.0}}}, "prints": {"last": {"date": 9000.0, "success": false}}}]},
            {"type": "machinecode", "path": "new.gcode", "origin": "local"}, {"type": "model", "path": "x.stl"}]}), 100);
        assert_eq!(h["history_task_list"], json!([
            {"task_id": "sub/b.gcode-9000", "task_name": "sub/b.gcode", "begin_time": 8900, "end_time": 8900, "task_status": 2, "used_mm": null},
            {"task_id": "a.gcode-5000", "task_name": "a.gcode", "begin_time": 4299, "end_time": 4900, "task_status": 1, "used_mm": 120.0}]));
    }

    #[test]
    fn camera_and_limits_come_from_the_settings() {
        let c = |v: Value| camera(&json!({"webcam": v}), "octopi");
        assert_eq!(c(json!({"streamUrl": "/webcam/?action=stream", "flipV": true, "rotate90": true})), json!({"host": "octopi", "port": 80, "path": "/webcam/?action=stream", "flip_x": false, "flip_y": true, "turn": 270}));
        for v in [json!({"streamUrl": ""}), json!({"streamUrl": "webrtc://x"}), json!({"streamUrl": "/x", "webcamEnabled": false}), json!({})] {
            assert_eq!(c(v), Value::Null);
        }
        let l = limits(&json!({"volume": {"width": 220.0, "depth": 200.0, "height": 250.0, "origin": "center"}, "heatedBed": false, "extruder": {"nozzleDiameter": 0.6}}));
        assert_eq!(l, json!({"x": [-110.0, 110.0], "y": [-100.0, 100.0], "z": [0.0, 250.0], "nozzle": 260, "bed": 0, "diameter": 0.6}));
    }

    #[test]
    fn no_moves_without_a_position() {
        assert!(orders(&Order::Move('z', 5.0)).is_none() && orders(&Order::Fan("box_fan".into(), 50)).is_none());
        assert_eq!(orders(&Order::Fan("fan".into(), 100)).unwrap()[0].1, json!({"command": "M106 S255"}));
        assert_eq!(orders(&Order::Heat { nozzle: Some(0.0), bed: Some(0.0) }).unwrap().len(), 2);
    }
}
