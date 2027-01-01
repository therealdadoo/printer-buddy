//! Listens to Bambu Lab's printers in the home network, and passes on what they say in the common language,
//! the messages of the Centauri Carbon 2 as in `protocol`.
//!
//! This only reads. The two messages that it sends ask for the state and for the versions; there is no
//! function here that makes the printer do something. Newer firmware lets other programs do that only in its
//! Developer Mode anyway, and none of this has been tried with a real printer yet.
//!
//! The printer reports no filament, but the layer and whole percent. Where it gives its files out, the sliced
//! file is read once at the start of a print, and says what was fed up to there.
use crate::gcode::{GcodeInfo, Track};
use crate::http::{bad, Until};
use crate::octoprint::{detail_of, End};
use crate::protocol::{self, update};
use crate::rest::{num, Place};
use crate::session::{Command, Update};
use crate::tls::{patience, Door, Stream, TESTING};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::fs::File;
use std::io::{self, BufReader, Read, Seek, Write};
use std::net::UdpSocket;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, SyncSender, TryRecvError};
use std::time::{Duration, Instant};

const USER: &str = "bblp";
const PORT: u16 = 8883;
const FILES: u16 = 990;
const CAMERA: u16 = 6000;
/// Where these printers call out who they are.
const CALLS: u16 = 2021;
/// How often the app gets the state at most; the printer speaks more often.
const TELL: Duration = Duration::from_secs(1);
const REPEAT: Duration = Duration::from_secs(5);
const BEAT: Duration = Duration::from_secs(20);
const SILENCE: Duration = Duration::from_secs(65);
/// A state is some 20 KB long.
const MESSAGE: usize = 4 << 20;
const MAX_FILE: u64 = 400 << 20;
/// Unpacked, and no more than the reader of sliced files takes.
const MAX_CODE: u64 = 4 << 30;
const PICTURE: usize = 8 << 20;

/// Something answers in the right way, but with a certificate of its own.
pub const NO_PROOF: &str = "The device at this address cannot prove that it is a printer of Bambu Lab, so it gets no access code.";

#[derive(Debug, Clone)]
pub struct Config {
    pub place: Place,
    pub serial: String,
    pub code: String,
    pub retry: Duration,
}

#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub place: Place,
    pub name: String,
    pub model: String,
    pub serial: String,
}

/// The serial number begins with the model.
pub fn model(serial: &str) -> &'static str {
    match serial.get(..3).unwrap_or("") {
        "00M" => "Bambu Lab X1 Carbon",
        "00W" => "Bambu Lab X1",
        "03W" => "Bambu Lab X1E",
        "01S" => "Bambu Lab P1P",
        "01P" => "Bambu Lab P1S",
        "030" => "Bambu Lab A1 mini",
        "039" => "Bambu Lab A1",
        "094" => "Bambu Lab H2D",
        _ => "Bambu Lab",
    }
}

fn mqtt_port(place: &Place) -> u16 {
    place.port.unwrap_or(PORT)
}

/// Is there a printer of Bambu Lab at this place? Its certificate says so, and which one it is.
pub fn probe(place: &Place) -> Result<Found, String> {
    let none = || "The address answers, but it is no printer of Bambu Lab.".to_string();
    if place.port.is_some_and(|p| p != PORT && TESTING.get().is_none_or(|t| t.mqtt != p)) {
        return Err(none());
    }
    let door = Door::new(&place.host, None);
    match door.open(mqtt_port(place)) {
        Ok(_) => {}
        Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => return Err("No answer at this address. Is the printer on?".into()),
        Err(e) if e.to_string().contains("cannot prove") => return Err(NO_PROOF.into()),
        Err(_) => return Err(none()),
    }
    let serial = door.serial().ok_or_else(none)?;
    let model = model(&serial);
    Ok(Found { place: place.clone(), name: model.into(), model: model.into(), serial })
}

/// Does the printer take this access code?
pub fn allowed(place: &Place, serial: &str, code: &str) -> Result<bool, String> {
    match greet(&Config { place: place.clone(), serial: serial.into(), code: code.into(), retry: Duration::ZERO }) {
        Ok(_) => Ok(true),
        Err(End::WrongCode) => Ok(false),
        Err(End::Lost(why)) => Err(why),
        Err(End::Stop) => Err("the connection was closed".into()),
    }
}

/// Listens for the calls of printers. Only one program can do that, so none are found beside an open Bambu Studio.
pub fn search(wait: Duration) -> Vec<Found> {
    let Ok(s) = UdpSocket::bind(("0.0.0.0", CALLS)) else { return Vec::new() };
    let until = Instant::now() + wait;
    let (mut found, mut buf): (Vec<Found>, _) = (Vec::new(), [0; 2048]);
    while let Some(left) = until.checked_duration_since(Instant::now()).filter(|d| !d.is_zero()) {
        let _ = s.set_read_timeout(Some(left));
        let Ok((n, from)) = s.recv_from(&mut buf) else { continue };
        if let Some(f) = call(&String::from_utf8_lossy(&buf[..n]), &from.ip().to_string()).filter(|f| found.len() < 50 && !found.iter().any(|x| x.serial == f.serial)) {
            found.push(f);
        }
    }
    found
}

/// Reads such a call. It is not trusted: the certificate decides later.
fn call(text: &str, from: &str) -> Option<Found> {
    let words: HashMap<String, &str> = text.lines().filter_map(|l| l.split_once(':')).map(|(k, v)| (k.trim().to_ascii_lowercase(), v.trim())).collect();
    if !text.contains("urn:bambulab-com:device:3dprinter") {
        return None;
    }
    let serial = words.get("usn").filter(|s| s.len() > 5 && s.len() < 40 && s.bytes().all(|b| b.is_ascii_alphanumeric()))?.to_string();
    let model = model(&serial);
    let name = words.get("devname.bambu.com").map(|n| n.chars().filter(|c| !c.is_control()).take(60).collect::<String>()).filter(|n| !n.is_empty()).unwrap_or(model.into());
    Some(Found { place: Place { host: from.into(), port: None }, name, model: model.into(), serial })
}

// The language of the messages: MQTT 3.1.1, as far as it is needed to listen.

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let (mut p, mut n) = (vec![kind], body.len());
    loop {
        p.push((n % 128) as u8 | if n > 127 { 0x80 } else { 0 });
        n /= 128;
        if n == 0 {
            break;
        }
    }
    p.extend(body);
    p
}

fn words(all: &[&str]) -> Vec<u8> {
    all.iter().flat_map(|s| (s.len() as u16).to_be_bytes().into_iter().chain(s.bytes())).collect()
}

/// Takes one whole packet off the front: its kind and content.
fn unpack(buf: &mut Vec<u8>) -> io::Result<Option<(u8, Vec<u8>)>> {
    let mut n = 0;
    for i in 0..4 {
        let Some(b) = buf.get(1 + i).copied() else { return Ok(None) };
        n |= ((b & 0x7F) as usize) << (7 * i);
        if b < 0x80 {
            if n > MESSAGE {
                return Err(bad("the printer sent a message that is too long"));
            }
            let from = 2 + i;
            if buf.len() < from + n {
                return Ok(None);
            }
            let (kind, body) = (buf[0], buf[from..from + n].to_vec());
            buf.drain(..from + n);
            return Ok(Some((kind, body)));
        }
    }
    Err(bad("the printer does not speak the expected language"))
}

struct Line {
    s: Stream,
    buf: Vec<u8>,
}

impl Line {
    fn send(&mut self, p: &[u8]) -> io::Result<()> {
        self.s.write_all(p)?;
        self.s.flush()
    }

    /// Waits a moment for the next packet.
    fn next(&mut self) -> io::Result<Option<(u8, Vec<u8>)>> {
        if let Some(p) = unpack(&mut self.buf)? {
            return Ok(Some(p));
        }
        let mut part = [0; 16 * 1024];
        match self.s.read(&mut part) {
            Ok(0) => Err(bad("the printer closed the connection")),
            Ok(n) => { self.buf.extend(&part[..n]); unpack(&mut self.buf) }
            Err(e) if matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => Ok(None),
            Err(e) => Err(e),
        }
    }

    fn ask(&mut self, serial: &str, what: &Value) -> io::Result<()> {
        let mut body = words(&[&format!("device/{serial}/request")]);
        body.extend(what.to_string().bytes());
        self.send(&packet(0x30, &body))
    }
}

/// Connects, and says who asks.
fn greet(cfg: &Config) -> Result<Line, End> {
    let lost = |e: io::Error| End::Lost(match e.kind() {
        io::ErrorKind::ConnectionRefused => "The address answers, but no printer of Bambu Lab runs there.".into(),
        io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => "No answer at this address. Is the printer on?".into(),
        _ => e.to_string(),
    });
    let s = Door::new(&cfg.place.host, Some(&cfg.serial)).open(mqtt_port(&cfg.place)).map_err(lost)?;
    let mut l = Line { s, buf: Vec::new() };
    let number = std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() % 1_000_000_000);
    // With a name and a password, a clean start, and a sign of life at least once a minute.
    let mut body = words(&["MQTT"]);
    body.extend([4, 0xC2, 0, 60]);
    body.extend(words(&[&format!("PrinterBuddy{number}"), USER, &cfg.code]));
    l.send(&packet(0x10, &body)).map_err(lost)?;
    let until = Instant::now() + Duration::from_secs(10);
    while Instant::now() < until {
        match l.next().map_err(lost)? {
            Some((0x20, a)) => return match a.get(1) {
                Some(0) => Ok(l),
                Some(4 | 5) => Err(End::WrongCode),
                _ => Err(End::Lost("the printer refused the connection".into())),
            },
            _ => continue,
        }
    }
    Err(End::Lost("the printer did not answer".into()))
}

/// The print that is followed.
#[derive(Default)]
struct Run {
    on: bool,
    file: String,
    /// The name of the file that it takes the commands from.
    code: String,
    layer: u64,
    percent: f64,
    track: Option<Track>,
    size: u64,
    began: Option<Instant>,
    /// Counts the prints, so that a late file is not taken for the next one.
    number: u32,
    end: Option<&'static str>,
}

fn text<'a>(p: &'a Value, k: &str) -> &'a str {
    p[k].as_str().unwrap_or("")
}

/// Numbers come as such or as text.
fn number(v: &Value) -> Option<f64> {
    num(v).or_else(|| v.as_str()?.trim().parse().ok()).filter(|n: &f64| n.is_finite())
}

fn file_of(p: &Value) -> String {
    let own = text(p, "subtask_name").trim();
    if own.is_empty() { text(p, "gcode_file").rsplit('/').next().unwrap_or("").into() } else { own.into() }
}

/// Which plate of a project, if it says so.
fn plate(code: &str) -> Option<u32> {
    code.rsplit('/').next()?.strip_prefix("plate_")?.strip_suffix(".gcode")?.parse().ok()
}

impl Run {
    fn see(&mut self, p: &Value) {
        let state = text(p, "gcode_state");
        let on = match state {
            "PREPARE" | "RUNNING" | "PAUSE" | "SLICING" => true,
            "IDLE" | "FINISH" | "FAILED" => false,
            // It says nothing, or something new.
            _ => self.on,
        };
        let (file, layer, percent) = (file_of(p), number(&p["layer_num"]).unwrap_or(0.0).max(0.0) as u64, number(&p["mc_percent"]).unwrap_or(0.0).clamp(0.0, 100.0));
        // While it prepares, the figures can still be those of the print before.
        let fresh = !matches!(state, "PREPARE" | "SLICING");
        let other = on && (!self.on || (!file.is_empty() && !self.file.is_empty() && file != self.file) || (fresh && layer + 1 < self.layer && percent + 2.0 < self.percent));
        if other {
            *self = Run { number: self.number + 1, began: Some(Instant::now()), ..Default::default() };
        }
        if on {
            self.end = None;
            if !file.is_empty() {
                self.file = file;
            }
            if !text(p, "gcode_file").is_empty() {
                self.code = text(p, "gcode_file").into();
            }
            if fresh {
                (self.layer, self.percent) = (self.layer.max(layer), self.percent.max(percent));
            }
        } else if self.on || self.number == 0 {
            // The end of a print that was not seen is told as well; the app may have followed it earlier.
            if self.file.is_empty() {
                self.file = file;
            }
            (self.layer, self.percent) = (self.layer.max(layer), self.percent.max(percent));
            self.end = match state { "FINISH" => Some("complete"), "FAILED" => Some("cancelled"), _ if self.on => Some(if self.percent >= 99.0 { "complete" } else { "cancelled" }), _ => None };
        }
        self.on = on;
    }

    /// Filament so far. The percent say it within a layer.
    fn used(&self) -> Option<f64> {
        let t = self.track.as_ref()?;
        let i = &t.info;
        if self.end == Some("complete") {
            return Some(i.total_mm);
        }
        let by_part = t.at_part(self.percent as u8, 0.5).0;
        let Some(start) = i.mm_into_layer(self.layer, 0.0) else {
            // Not in the first layer yet: at most what comes before it.
            return Some(if self.layer == 0 { by_part.min(i.layer_start_mm.first().copied().unwrap_or(by_part)) } else { by_part });
        };
        Some(by_part.clamp(start, start + i.layer_length(self.layer).unwrap_or(0.0)))
    }
}

/// What the printer does at the moment, in the numbers of the common language.
fn stage(p: &Value) -> i64 {
    match number(&p["stg_cur"]).unwrap_or(0.0) as i64 {
        1 | 8 => 2901,
        2 => 1405,
        7 => 1045,
        13 => 2801,
        22 => 1144,
        24 => 1133,
        _ => 2075,
    }
}

/// The user has ended the print; that is no fault.
const ENDED: [i64; 2] = [0x0300_400C, 0x0500_400E];

fn status(p: &Value, run: &Run) -> Value {
    let heat = |now: &str, to: &str| json!({"temperature": number(&p[now]), "target": number(&p[to])});
    let fault = p["print_error"].as_i64().filter(|n| *n > 0 && !ENDED.contains(n) && (run.on || run.end == Some("cancelled")));
    let message = fault.map(|n| format!("The printer reports error {:04X}-{:04X}. Look at its screen.", n >> 16, n & 0xFFFF));
    let (status, sub, state) = match text(p, "gcode_state") {
        _ if !run.on => (1, 0, run.end.unwrap_or("standby")),
        "PAUSE" => (2, 2502, "paused"),
        _ => (2, stage(p), "printing"),
    };
    let done = if run.end == Some("complete") { 100.0 } else { run.percent };
    let mut print = json!({"state": state, "filename": run.file, "current_layer": run.layer});
    if !run.file.is_empty() {
        print["progress"] = json!(done);
        print["used_mm"] = json!(run.used());
        print["total_layer"] = json!(number(&p["total_layer_num"]).map(|n| n as u64));
    }
    if run.on {
        print["remaining_time_sec"] = json!(number(&p["mc_remaining_time"]).map(|m| m * 60.0));
        let id = [text(p, "subtask_id"), text(p, "task_id")].into_iter().find(|i| !i.is_empty() && *i != "0");
        if let Some(id) = id {
            print["uuid"] = json!(id);
        }
    }
    let mut fans = json!({});
    // Fifteen steps.
    for (name, k) in [("fan", "cooling_fan_speed"), ("aux_fan", "big_fan1_speed"), ("box_fan", "big_fan2_speed"), ("heater_fan", "heatbreak_fan_speed")] {
        if let Some(n) = number(&p[k]) {
            fans[name] = json!({"speed": (n.clamp(0.0, 15.0) * 17.0).round()});
        }
    }
    let mut v = json!({
        "machine_status": {"status": status, "sub_status": sub, "progress": if status == 2 { done } else { 0.0 }, "exception_status": [], "message": message},
        "print_status": print, "extruder": heat("nozzle_temper", "nozzle_target_temper"), "heater_bed": heat("bed_temper", "bed_target_temper"), "fans": fans,
    });
    // Printers without this sensor report 5 °C.
    if let Some(c) = number(&p["chamber_temper"]).filter(|c| *c > 5.0) {
        v["ztemperature_sensor"] = json!({"temperature": c});
    }
    let lamp = p["lights_report"].as_array().into_iter().flatten().find(|l| l["node"] == "chamber_light");
    if let Some(l) = lamp {
        v["led"] = json!({"status": i64::from(l["mode"] == "on")});
    }
    v
}

/// Its models with a simple camera send single pictures. The others send a film, which the app cannot show yet.
fn camera_of(serial: &str) -> Value {
    if ["01S", "01P", "030", "039"].iter().any(|m| serial.starts_with(m)) { json!({"bambu": true}) } else { Value::Null }
}

fn attributes(state: &Value, serial: &str) -> Value {
    let camera = camera_of(serial);
    let version = state["info"]["module"].as_array().into_iter().flatten().find(|m| m["name"] == "ota").and_then(|m| m["sw_ver"].as_str());
    json!({"software_version": {"ota_version": version}, "limits": {"diameter": number(&state["print"]["nozzle_diameter"]).filter(|d| *d > 0.0)}, "camera_connected": !camera.is_null(), "camera": camera})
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

fn follow(cfg: &Config, run: &mut Run, commands: &Receiver<Command>, emit: &SyncSender<Update>) -> End {
    let mut line = match greet(cfg) {
        Ok(l) => l,
        Err(e) => return e,
    };
    match talk(cfg, &mut line, run, commands, emit) {
        Ok(end) => end,
        Err(e) => End::Lost(e.to_string()),
    }
}

fn talk(cfg: &Config, line: &mut Line, run: &mut Run, commands: &Receiver<Command>, emit: &SyncSender<Update>) -> io::Result<End> {
    patience(&line.s, Duration::from_millis(200))?;
    line.send(&packet(0x82, &[&[0, 1][..], &words(&[&format!("device/{}/report", cfg.serial)]), &[0]].concat()))?;
    line.ask(&cfg.serial, &json!({"info": {"sequence_id": "0", "command": "get_version"}}))?;
    line.ask(&cfg.serial, &json!({"pushing": {"sequence_id": "0", "command": "pushall", "version": 1, "push_target": 1}}))?;
    if emit.send(Update::Connected).is_err() {
        return Ok(End::Stop);
    }
    let tell = |method: u32, result: Value| emit.send(Update::Message(json!({"method": method, "result": result}))).is_ok();
    let mut state = json!({});
    let (mut heard, mut beat, mut told) = (Instant::now(), Instant::now(), None::<Instant>);
    // The app settles earlier prints with the answer to this, and needs the state first.
    let (mut news, mut owed) = (false, false);
    let (hand, tracks) = channel::<(u32, u64, Option<Track>)>();
    // For which print the file was asked, and how often.
    let mut asked = (0, 0, Instant::now());
    loop {
        if let Some((kind, body)) = line.next()? {
            heard = Instant::now();
            if kind >> 4 == 3 {
                let said = message(kind, &body).unwrap_or_default();
                if said["print"]["command"] == "push_status" {
                    update(&mut state["print"], &said["print"]);
                    run.see(&state["print"]);
                    news = true;
                } else if said["info"]["command"] == "get_version" {
                    state["info"] = said["info"].clone();
                }
                if told.is_none() && !state["print"].is_null() && !state["info"].is_null() {
                    tell(protocol::GET_ATTRIBUTES, attributes(&state, &cfg.serial));
                }
            }
        }
        if heard.elapsed() > SILENCE {
            return Ok(End::Lost("the printer has gone silent".into()));
        }
        if beat.elapsed() > BEAT {
            beat = Instant::now();
            line.send(&[0xC0, 0])?;
        }
        while let Ok((n, size, t)) = tracks.try_recv() {
            if let Some(t) = t.filter(|_| n == run.number) {
                tell(protocol::GET_FILE_DETAIL, detail_of(&run.file, size, &t.info));
                (run.size, run.track, news) = (size, Some(t), true);
            }
        }
        // The file has to arrive at the printer first.
        if run.on && run.track.is_none() && !run.file.is_empty() && run.began.is_some_and(|b| b.elapsed() > Duration::from_secs(2)) && text(&state["print"], "gcode_state") != "PREPARE" {
            if asked.0 != run.number {
                asked = (run.number, 0, Instant::now());
            }
            if asked.1 < 3 && Instant::now() >= asked.2 {
                asked.1 += 1;
                asked.2 = Instant::now() + Duration::from_secs(120 * asked.1);
                let (cfg, name, code, n, hand) = (cfg.clone(), run.file.clone(), run.code.clone(), run.number, hand.clone());
                std::thread::spawn(move || {
                    let r = fetch(&cfg, &name, &code).and_then(|(f, size)| Ok((Track::read(BufReader::with_capacity(1 << 16, f))?, size)));
                    let _ = hand.send(r.map_or((n, 0, None), |(t, size)| (n, size, Some(t).filter(|t| t.info.total_mm > 0.0))));
                });
            }
        }
        loop {
            match commands.try_recv() {
                Ok(Command::Ask(protocol::GET_STATUS, _)) => { news |= told.is_some(); },
                Ok(Command::Ask(protocol::GET_ATTRIBUTES, _)) if !state["info"].is_null() => { tell(protocol::GET_ATTRIBUTES, attributes(&state, &cfg.serial)); }
                Ok(Command::Ask(protocol::GET_HISTORY, _)) => owed = true,
                Ok(Command::Ask(protocol::GET_FILE_DETAIL, q)) => {
                    if let Some(t) = run.track.as_ref().filter(|_| q["filename"] == run.file.as_str()) {
                        tell(protocol::GET_FILE_DETAIL, detail_of(&run.file, run.size, &t.info));
                    }
                }
                Ok(Command::Ask(..) | Command::Camera(_)) => {}
                Ok(Command::Start(_)) => refuse(protocol::START_PRINT, &tell),
                Ok(Command::Light(_)) => refuse(protocol::LIGHT, &tell),
                Ok(Command::Order(o)) => refuse(o.method(), &tell),
                Ok(Command::Stop) | Err(TryRecvError::Disconnected) => {
                    let _ = line.send(&[0xE0, 0]);
                    return Ok(End::Stop);
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        // The app writes the count down only now and then, so the last word is repeated while a print runs.
        news |= run.on && told.is_some_and(|t| t.elapsed() >= REPEAT);
        if news && told.is_none_or(|t| t.elapsed() >= TELL) {
            (news, told) = (false, Some(Instant::now()));
            if !tell(protocol::GET_STATUS, status(&state["print"], run)) {
                return Ok(End::Stop);
            }
        }
        // It keeps no list of its prints.
        if owed && told.is_some() {
            owed = false;
            tell(protocol::GET_HISTORY, json!({"history_task_list": []}));
        }
    }
}

fn refuse(method: u32, tell: &dyn Fn(u32, Value) -> bool) {
    tell(method, json!({"error_code": -1, "error": "this app only reads from printers of Bambu Lab"}));
}

/// The content of a message, behind the name of its subject.
fn message(kind: u8, body: &[u8]) -> Option<Value> {
    let n = 2 + u16::from_be_bytes([*body.first()?, *body.get(1)?]) as usize;
    // One that wants an answer has a number.
    serde_json::from_slice(body.get(n + if kind & 6 == 0 { 0 } else { 2 }..)?).ok()
}

// Files, in the encrypted kind of FTP.

struct Shelf {
    door: Door,
    host: String,
    line: BufReader<Stream>,
}

impl Shelf {
    fn open(cfg: &Config) -> io::Result<Shelf> {
        let door = Door::new(&cfg.place.host, Some(&cfg.serial));
        let port = TESTING.get().map_or(FILES, |t| t.files);
        let mut s = Shelf { line: BufReader::new(door.open(port)?), door, host: cfg.place.host.clone() };
        s.answer("2")?;
        // A line break in the code must not become an order of its own.
        let code: String = cfg.code.chars().filter(char::is_ascii_graphic).collect();
        if s.ask(&format!("USER {USER}"), "23")?.starts_with('3') {
            s.ask(&format!("PASS {code}"), "2")?;
        }
        for order in ["PBSZ 0", "PROT P", "TYPE I"] {
            s.ask(order, "2")?;
        }
        Ok(s)
    }

    /// The last line of an answer whose number begins with one of these digits.
    fn answer(&mut self, good: &str) -> io::Result<String> {
        let mut line = Until::new(&mut self.line, Duration::from_secs(60));
        for _ in 0..100 {
            let line = crate::http::head_line(&mut line)?;
            if line.len() >= 4 && line.as_bytes()[..3].iter().all(u8::is_ascii_digit) && line.as_bytes()[3] == b' ' {
                return if line.starts_with(|c| good.contains(c)) { Ok(line) } else { Err(bad(&format!("the printer answered: {line}"))) };
            }
        }
        Err(bad("the printer gave no clear answer"))
    }

    fn ask(&mut self, order: &str, good: &str) -> io::Result<String> {
        let s = self.line.get_mut();
        s.write_all(format!("{order}\r\n").as_bytes())?;
        s.flush()?;
        self.answer(good)
    }

    /// Copies a file into `to`. Returns its size.
    fn get(&mut self, path: &str, to: &mut File) -> io::Result<u64> {
        let a = self.ask("PASV", "2")?;
        // "(192,168,1,20,200,10)": only the port counts, or the printer could send the app elsewhere.
        let n: Vec<u16> = a.rsplit('(').next().unwrap_or("").split(|c: char| !c.is_ascii_digit()).filter_map(|n| n.parse().ok()).collect();
        let [.., high @ 0..=255, low @ 0..=255] = n[..] else { return Err(bad("the printer gave no place for the file")) };
        let s = crate::http::connect(&self.host, high << 8 | low)?;
        self.ask(&format!("RETR {path}"), "1")?;
        let mut r = self.door.over(s)?;
        let size = match io::copy(&mut Until::new(&mut r, Duration::from_secs(2 * 3600)).take(MAX_FILE + 1), to) {
            // Some end the connection without a goodbye. The last answer says whether all was sent.
            Err(e) if e.kind() == io::ErrorKind::UnexpectedEof => to.stream_position()?,
            n => n?,
        };
        if size > MAX_FILE {
            return Err(bad("the file is too large"));
        }
        drop(r);
        self.answer("2")?;
        to.rewind()?;
        Ok(size)
    }
}

/// Where a print can lie on the printer.
fn places(name: &str, code: &str) -> Vec<String> {
    let mut all = Vec::new();
    let mut add = |n: &str| {
        for folder in ["/cache/", "/"] {
            all.push(format!("{folder}{n}"));
        }
    };
    let own = code.rsplit('/').next().unwrap_or("");
    if plate(code).is_none() && !own.is_empty() {
        add(own);
    }
    if name.ends_with(".3mf") || name.ends_with(".gcode") {
        add(name);
    } else {
        add(&format!("{name}.gcode.3mf"));
        add(&format!("{name}.3mf"));
    }
    all.retain(|p| !p.contains(char::is_control));
    all.dedup();
    all
}

/// Brings the commands of a print, and the size of the file that they come from.
fn fetch(cfg: &Config, name: &str, code: &str) -> io::Result<(File, u64)> {
    let mut shelf = Shelf::open(cfg)?;
    let mut last = bad("the printer does not have the file any more");
    for path in places(name, code) {
        let mut f = tempfile::tempfile()?;
        match shelf.get(&path, &mut f) {
            Ok(size) if path.ends_with(".3mf") => return Ok((unzip(f, plate(code))?, size)),
            Ok(size) => return Ok((f, size)),
            Err(e) if e.to_string().contains("answered: 5") => last = e,
            Err(e) => return Err(e),
        }
    }
    Err(last)
}

/// Takes the commands of one plate out of a project.
fn unzip(f: File, plate: Option<u32>) -> io::Result<File> {
    let broken = |_| bad("this project cannot be read");
    let mut z = zip::ZipArchive::new(BufReader::new(f)).map_err(broken)?;
    let mut names: Vec<String> = z.file_names().flatten().map(|n| n.into_owned()).filter(|n| n.starts_with("Metadata/plate_") && n.ends_with(".gcode")).collect();
    if names.len() > 1 {
        names.retain(|n| Some(n.as_str()) == plate.map(|p| format!("Metadata/plate_{p}.gcode")).as_deref());
    }
    let [name] = &names[..] else { return Err(bad("this project does not say which plate was printed")) };
    let mut to = tempfile::tempfile()?;
    io::copy(&mut z.by_name(name).map_err(broken)?.take(MAX_CODE), &mut to)?;
    to.rewind()?;
    Ok(to)
}

/// Brings the commands of a finished print back.
pub fn download(cfg: &Config, file: &str) -> io::Result<Box<dyn Read + Send>> {
    fetch(cfg, file, "").map(|(f, _)| Box::new(f) as Box<dyn Read + Send>)
}

/// Does a sliced file from the user's folders fit what the printer says about a print?
pub fn is_same(name: &str, layers: u64, file: &str, info: &GcodeInfo) -> bool {
    let stem = |n: &str| { let n = n.to_lowercase(); let n = n.strip_suffix(".3mf").unwrap_or(&n); n.strip_suffix(".gcode").unwrap_or(n).to_string() };
    let (a, b) = (stem(name), stem(file));
    // Plates after the first are sent as "name_plate_2".
    let a = a.rsplit_once("_plate_").filter(|(_, n)| n.parse::<u32>().is_ok()).map_or(a.as_str(), |x| x.0);
    a == b && layers > 0 && info.layer_start_mm.len() as u64 == layers
}

/// Reads the pictures of a P1 or A1 until `show` returns false.
pub fn camera(cfg: &Config, show: &mut dyn FnMut(Vec<u8>) -> bool) -> io::Result<()> {
    let mut s = Door::new(&cfg.place.host, Some(&cfg.serial)).open(TESTING.get().map_or(CAMERA, |t| t.camera))?;
    let mut hello = Vec::with_capacity(80);
    for n in [0x40u32, 0x3000, 0, 0] {
        hello.extend(n.to_le_bytes());
    }
    for (n, w) in [(48, USER), (80, cfg.code.as_str())] {
        hello.extend(w.bytes().take(32));
        hello.resize(n, 0);
    }
    s.write_all(&hello)?;
    s.flush()?;
    loop {
        // A picture that comes byte by byte would otherwise hold this thread for ever.
        let s = &mut Until::new(&mut s, Duration::from_secs(30));
        let mut head = [0; 16];
        s.read_exact(&mut head)?;
        let n = u32::from_le_bytes([head[0], head[1], head[2], head[3]]) as usize;
        let mut jpeg = vec![0; if n <= PICTURE { n } else { 0 }];
        s.read_exact(&mut jpeg)?;
        if !jpeg.starts_with(b"\xFF\xD8") {
            return Err(bad("the camera sent something that is not a picture"));
        }
        if !show(jpeg) {
            return Ok(());
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn at(state: &str, layer: u64, percent: u32) -> Value {
        json!({"gcode_state": state, "subtask_name": "vase", "subtask_id": "0", "gcode_file": "/data/Metadata/plate_1.gcode", "layer_num": layer, "total_layer_num": 10, "mc_percent": percent, "mc_remaining_time": 12,
            "nozzle_temper": 219.5, "nozzle_target_temper": 220.0, "cooling_fan_speed": "15", "big_fan1_speed": "0", "chamber_temper": 5.0, "stg_cur": 0, "print_error": 0, "lights_report": [{"node": "chamber_light", "mode": "on"}]})
    }

    /// 10 layers of 100 mm; the percent count the time.
    fn track() -> Track {
        let mut f = String::from("M83\nM73 P0 R10\nG1 X1 E5\n");
        for p in 0..100 {
            f += &format!("M73 P{p} R1\n{}G1 X1 E10\n", if p % 10 == 0 { "; CHANGE_LAYER\n" } else { "" });
        }
        Track::read(f.as_bytes()).unwrap()
    }

    #[test]
    fn a_print_is_followed_by_layer_and_percent() {
        let mut r = Run::default();
        r.see(&at("PREPARE", 10, 100));
        let s = |r: &mut Run, state: &str, layer, percent| { let p = at(state, layer, percent); r.see(&p); status(&p, r) };
        let v = s(&mut r, "RUNNING", 0, 0);
        assert_eq!((&v["print_status"]["filename"], &v["print_status"]["used_mm"], &v["print_status"]["progress"], &v["print_status"]["remaining_time_sec"]), (&json!("vase"), &Value::Null, &json!(0.0), &json!(720.0)));
        assert_eq!((&v["fans"]["fan"]["speed"], &v["ztemperature_sensor"], &v["led"]["status"], &v["print_status"]["uuid"]), (&json!(255.0), &Value::Null, &json!(1), &Value::Null));
        r.track = Some(track());
        let used = |v: &Value| v["print_status"]["used_mm"].as_f64().unwrap();
        assert!(used(&s(&mut r, "RUNNING", 0, 3)) <= 5.0, "before the first layer");
        let v = s(&mut r, "RUNNING", 4, 35);
        assert!((used(&v) - 360.0).abs() < 8.0, "{v}");
        // The percent of the slicer are ahead of the printer: the layer counts.
        let v = s(&mut r, "PAUSE", 5, 90);
        assert_eq!((used(&v), &v["print_status"]["state"]), (505.0, &json!("paused")));
        let v = s(&mut r, "FAILED", 5, 90);
        assert_eq!((used(&v), &v["print_status"]["state"], &v["machine_status"]["status"]), (505.0, &json!("cancelled"), &json!(1)));
        // The same file again, to its end.
        s(&mut r, "RUNNING", 0, 0);
        assert!(r.track.is_none() && r.number == 2);
        r.track = Some(track());
        let v = s(&mut r, "FINISH", 10, 100);
        assert_eq!((used(&v), &v["print_status"]["state"]), (1005.0, &json!("complete")));
    }

    #[test]
    fn faults_are_told_but_not_the_users_own_stop() {
        let mut r = Run::default();
        let mut p = at("PAUSE", 3, 30);
        p["print_error"] = json!(0x0300_8000);
        r.see(&p);
        assert_eq!(status(&p, &r)["machine_status"]["message"], "The printer reports error 0300-8000. Look at its screen.");
        p["gcode_state"] = json!("FAILED");
        p["print_error"] = json!(ENDED[0]);
        r.see(&p);
        assert_eq!(status(&p, &r)["machine_status"]["message"], Value::Null);
    }

    #[test]
    fn packets_are_put_together_and_taken_apart() {
        let long = packet(0x30, &[words(&["device/X/report"]), vec![b'7'; 300]].concat());
        assert_eq!(long[1..3], [0x80 | (317 % 128) as u8, 2]);
        let mut buf = Vec::new();
        for b in &long[..long.len() - 1] {
            buf.push(*b);
            assert!(unpack(&mut buf).unwrap().is_none());
        }
        buf.extend([b'7', 0xD0, 0]);
        let (kind, body) = unpack(&mut buf).unwrap().unwrap();
        assert_eq!((kind, body.len(), buf.len()), (0x30, 317, 2));
        assert_eq!(unpack(&mut buf).unwrap(), Some((0xD0, vec![])));
        assert!(unpack(&mut vec![0x30, 0xFF, 0xFF, 0xFF, 0x7F]).is_err());
        assert_eq!(message(0x30, &[&words(&["a"])[..], b"{\"x\":1}"].concat()), Some(json!({"x": 1})));
        assert_eq!(message(0x30, &[0, 99, 1]), None);
    }

    #[test]
    fn calls_and_files() {
        let f = call("NOTIFY * HTTP/1.1\r\nHOST: 239.255.255.250:1900\r\nLocation: 192.168.1.20\r\nNT: urn:bambulab-com:device:3dprinter:1\r\nUSN: 03900SAMPLE0001\r\nDevName.bambu.com: Desk\r\n", "192.168.1.20").unwrap();
        assert_eq!((f.name.as_str(), f.model.as_str(), f.serial.as_str()), ("Desk", "Bambu Lab A1", "03900SAMPLE0001"));
        assert!(call("NOTIFY * HTTP/1.1\r\nNT: upnp:rootdevice\r\nUSN: 12345678\r\n", "x").is_none());
        assert_eq!(places("vase", "/data/Metadata/plate_2.gcode"), ["/cache/vase.gcode.3mf", "/vase.gcode.3mf", "/cache/vase.3mf", "/vase.3mf"]);
        assert_eq!(places("a.gcode", "a.gcode")[..2], ["/cache/a.gcode", "/a.gcode"]);
        assert!(places("a\r\nDELE b", "").is_empty());
        let i = GcodeInfo { layer_start_mm: vec![0.0; 10], ..Default::default() };
        assert!(is_same("Vase_plate_2", 10, "vase.gcode.3mf", &i) && is_same("vase", 10, "Vase.3mf", &i));
        assert!(!is_same("vase", 11, "vase.3mf", &i) && !is_same("vase", 10, "vase2.3mf", &i));
    }
}
