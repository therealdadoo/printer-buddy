//! Speaks with Klipper printers through Moonraker, their usual network service.
//!
//! The rest of the app knows one language: the messages of the Centauri Carbon 2 as in `protocol`.
//! This file asks a Klipper printer about once a second, and passes its answers on in that language.
//! Questions go through `Api::get` only. The few functions that make a printer do something are at the
//! end of the file, each with the one command of the app that uses it.
use crate::http::encode;
use crate::protocol::{self, Order};
use crate::rest::{self, announced, num, reason, split, Api, Desk, Fail, Place};
use crate::session::{Command, Update};
use serde_json::{json, Value};
use std::io::{self, Read, Seek};
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, SyncSender};
use std::time::{Duration, Instant};

pub const PORT: u16 = 7125;
/// While it prints, and while it rests. Small computers run these printers, so not more often.
const EVERY: Duration = Duration::from_secs(1);
const EVERY_IDLE: Duration = Duration::from_secs(2);
/// Homing or a macro takes its time, and Moonraker answers when it is done.
const SCRIPT: Duration = Duration::from_secs(120);
/// How many prints of its history are read.
const HISTORY: usize = 50;

#[derive(Debug, Clone)]
pub struct Config {
    pub place: Place,
    /// Most printers trust their home network and need none.
    pub key: Option<String>,
    pub retry: Duration,
}

/// A printer that was found on the network.
#[derive(Debug, Clone, PartialEq)]
pub struct Found {
    pub place: Place,
    pub name: String,
    /// Stays the same when the printer gets another address. Empty until it lets the app in.
    pub serial: String,
    pub needs_key: bool,
}

/// Is there a Moonraker at this place? Without a port, the usual one is tried, and that of the web page.
pub fn probe(place: &Place, key: Option<&str>) -> Result<Found, String> {
    let ports = place.port.map_or(vec![PORT, 80], |p| vec![p]);
    let mut first = None;
    for port in ports {
        let mut api = Api::new(&place.host, port, key);
        let there = Place { host: place.host.clone(), port: (port != PORT).then_some(port) };
        match api.get("/server/info") {
            Ok(v) if v["klippy_state"].is_string() || v["moonraker_version"].is_string() => {
                let info = api.get("/printer/info").unwrap_or_default();
                let system = api.get("/machine/system_info").unwrap_or_default();
                let name = info["hostname"].as_str().filter(|h| !h.is_empty()).unwrap_or(&place.host).to_string();
                return Ok(Found { serial: identity(&system["system_info"], &there), place: there, name, needs_key: false });
            }
            Err(Fail::Key) => return Ok(Found { place: there, name: place.host.clone(), serial: String::new(), needs_key: true }),
            Ok(_) | Err(Fail::No(_)) => {}
            Err(e) => { first.get_or_insert(e.words()); }
        }
    }
    Err(first.unwrap_or_else(|| "The address answers, but Moonraker does not run there. Is it a Klipper printer, and is the port right?".into()))
}

/// The computer's own number, or that of its network adapter. One computer can run several printers.
fn identity(system: &Value, place: &Place) -> String {
    let cpu = system["cpu_info"]["serial_number"].as_str().filter(|s| s.chars().any(|c| c != '0'));
    let mac = || {
        let mut all: Vec<&str> = system["network"].as_object()?.values().filter_map(|n| n["mac_address"].as_str()).filter(|m| m.chars().any(|c| c != '0' && c != ':')).collect();
        all.sort_unstable();
        all.first().copied()
    };
    // The web page's port leads to the same Moonraker as the usual one.
    let port = place.port.filter(|p| *p != 80).unwrap_or(PORT);
    format!("klipper-{}-{port}", cpu.or_else(mac).unwrap_or(&place.host))
}

/// Printers that announce themselves. Moonraker does so only if its owner has turned that on.
pub fn search(wait: Duration) -> Vec<Found> {
    announced("_moonraker", wait).into_iter().filter_map(|ip| probe(&Place { host: ip.to_string(), port: None }, None).ok()).collect()
}

/// Which parts this printer has, by their names in Klipper.
#[derive(Debug, Default, Clone, PartialEq)]
struct Parts {
    /// Everything that is asked for.
    all: Vec<String>,
    aux: Option<String>,
    exhaust: Option<String>,
    heater_fan: Option<String>,
    controller_fan: Option<String>,
    chamber: Option<String>,
    sensors: Vec<String>,
    light: Option<String>,
}

impl Parts {
    fn of(list: &Value) -> Parts {
        let have: Vec<&str> = list["objects"].as_array().into_iter().flatten().filter_map(Value::as_str).collect();
        let kind = |s: &str| s.split(' ').next().unwrap_or("").to_string();
        let name = |s: &str| s.split_once(' ').map_or("", |x| x.1).to_ascii_lowercase();
        // The first part of one of these kinds whose name has one of these words, best word first.
        let find = |kinds: &[&str], words: &[&str]| words.iter().find_map(|w| have.iter().find(|o| kinds.contains(&kind(o).as_str()) && name(o).contains(w))).map(|s| s.to_string());
        let mut p = Parts {
            aux: find(&["fan_generic"], &["aux", "side", "rscs"]),
            exhaust: find(&["fan_generic", "temperature_fan"], &["exhaust", "chamber", "box", "enclosure"]),
            heater_fan: find(&["heater_fan"], &[""]),
            controller_fan: find(&["controller_fan"], &[""]),
            chamber: find(&["heater_generic", "temperature_sensor", "temperature_fan"], &["chamber", "enclosure"]),
            sensors: have.iter().filter(|o| ["filament_switch_sensor", "filament_motion_sensor"].contains(&kind(o).as_str())).map(|s| s.to_string()).collect(),
            light: find(&["output_pin", "led", "neopixel", "dotstar", "pca9533", "pca9632"], &["caselight", "case_light", "chamber", "light", "lamp", "led"]),
            all: Vec::new(),
        };
        let wanted = ["webhooks", "print_stats", "virtual_sdcard", "display_status", "gcode_move", "toolhead", "motion_report", "heater_bed", "fan"];
        p.all = have.iter().filter(|o| wanted.contains(o) || o.strip_prefix("extruder").is_some_and(|n| n.chars().all(|c| c.is_ascii_digit()))).map(|s| s.to_string()).collect();
        p.all.extend([&p.aux, &p.exhaust, &p.heater_fan, &p.controller_fan, &p.chamber, &p.light].into_iter().flatten().cloned());
        p.all.extend(p.sensors.iter().cloned());
        p.all.sort();
        p.all.dedup();
        p
    }

    fn question(&self) -> String {
        format!("/printer/objects/query?{}", self.all.iter().map(|o| encode(o)).collect::<Vec<_>>().join("&"))
    }
}

/// The print that is followed, and what its messages do not say by themselves.
#[derive(Debug, Default)]
struct Run {
    /// Its number in Moonraker's history.
    id: Option<String>,
    file: String,
    /// What Moonraker knows about the file.
    meta: Value,
    /// Klipper's count of filament, as the file orders it.
    used: f64,
    /// The part of that which really leaves the spool, as set at the printer now.
    flow: f64,
    /// Highest layer so far, and the height of the last look, where the printer does not tell its layer.
    layer: u64,
    height: f64,
    on: bool,
}

impl Run {
    /// Takes one look at the printer. True when a print has just begun or ended.
    fn see(&mut self, s: &Value) -> bool {
        let p = &s["print_stats"];
        let (file, state) = (p["filename"].as_str().unwrap_or(""), p["state"].as_str().unwrap_or(""));
        let on = matches!(state, "printing" | "paused");
        let used = num(&p["filament_used"]).unwrap_or(0.0);
        // Another file, or the counters began again.
        let other = on && (!self.on || file != self.file || used < self.used - 200.0);
        let ended = self.on && !on;
        if other {
            *self = Run { file: file.into(), on, ..Default::default() };
        }
        self.on = on;
        if file == self.file && !file.is_empty() {
            self.flow = num(&s["gcode_move"]["extrude_factor"]).filter(|f| (0.01..10.0).contains(f)).unwrap_or(1.0);
            self.used = used;
        }
        if on {
            self.count_layer(s);
        }
        other || ended
    }

    /// Slicers can tell Klipper the layer. Where they do not, the height says it.
    fn count_layer(&mut self, s: &Value) {
        if let Some(n) = s["print_stats"]["info"]["current_layer"].as_u64() {
            self.layer = n;
            return;
        }
        let Some(step) = num(&self.meta["layer_height"]).filter(|h| *h > 0.01) else { return };
        let first = num(&self.meta["first_layer_height"]).filter(|h| *h > 0.01).unwrap_or(step);
        let z = num(&s["motion_report"]["live_position"][2]).unwrap_or(0.0);
        let feeds = num(&s["motion_report"]["live_extruder_velocity"]).unwrap_or(0.0) > 0.0;
        // Only while it feeds, and not in the start code, which may purge high above the plate.
        if s["print_stats"]["state"] != "printing" || !feeds || self.part(s) <= 0.001 {
            return;
        }
        let same = (z - self.height).abs() < step / 2.0;
        self.height = z;
        let n = ((z - first) / step).round() + 1.0;
        let most = self.layers().unwrap_or(u64::MAX);
        if same && n >= 1.0 && n as u64 <= most {
            self.layer = self.layer.max(n as u64);
        }
    }

    fn layers(&self) -> Option<u64> {
        layers(&self.meta)
    }

    /// How far the printer has read in the file, without what comes before and after the G-code.
    fn part(&self, s: &Value) -> f64 {
        let v = &s["virtual_sdcard"];
        match (num(&v["file_position"]), num(&self.meta["gcode_start_byte"]), num(&self.meta["gcode_end_byte"])) {
            (Some(at), Some(a), Some(b)) if b > a => ((at - a) / (b - a)).clamp(0.0, 1.0),
            _ => num(&v["progress"]).unwrap_or(0.0).clamp(0.0, 1.0),
        }
    }

    /// The part that is done. Slicers can write it into the file by time (M73), which is better.
    fn done(&self, s: &Value) -> f64 {
        match num(&s["display_status"]["progress"]) {
            Some(d) if num(&s["virtual_sdcard"]["progress"]).is_some_and(|v| (v - d).abs() > 1e-6) => d.clamp(0.0, 1.0),
            _ => self.part(s),
        }
    }

    /// Seconds left. The slicer's time counts at the beginning, and the real pace more and more.
    fn left(&self, s: &Value) -> Option<f64> {
        let p = self.done(s);
        let ran = num(&s["print_stats"]["print_duration"]).unwrap_or(0.0);
        let real = (p > 0.02).then(|| ran * (1.0 - p) / p);
        match (num(&self.meta["estimated_time"]).filter(|t| *t > 0.0), real) {
            (Some(all), Some(real)) => Some((1.0 - p) * all * (1.0 - p) + p * real),
            (Some(all), None) => Some(all * (1.0 - p)),
            (None, real) => real,
        }
    }
}

fn layers(meta: &Value) -> Option<u64> {
    meta["layer_count"].as_u64().filter(|n| *n > 0).or_else(|| {
        let (all, step) = (num(&meta["object_height"])?, num(&meta["layer_height"]).filter(|h| *h > 0.01)?);
        let first = num(&meta["first_layer_height"]).filter(|h| *h > 0.01).unwrap_or(step);
        Some((((all - first) / step).round().max(0.0) + 1.0) as u64)
    })
}

/// The printer's state in the common language.
fn status(parts: &Parts, run: &Run, s: &Value) -> Value {
    let hook = &s["webhooks"];
    match hook["state"].as_str() {
        Some("ready") | None => {}
        Some(other) => return not_ready(other, hook["state_message"].as_str().unwrap_or("")),
    }
    let p = &s["print_stats"];
    let state = p["state"].as_str().unwrap_or("standby");
    let get = |name: &Option<String>| name.as_ref().map_or(&Value::Null, |n| &s[n.as_str()]);
    let nozzle = &s[s["toolhead"]["extruder"].as_str().filter(|e| e.starts_with("extruder")).unwrap_or("extruder")];
    let cold = |h: &Value| num(&h["target"]).zip(num(&h["temperature"])).is_some_and(|(to, now)| to > 0.0 && now < to - 5.0);
    let (status, sub) = match state {
        "paused" => (2, 2502),
        "printing" if run.used <= 0.0 && cold(&s["heater_bed"]) => (2, 1405),
        "printing" if run.used <= 0.0 && cold(nozzle) => (2, 1045),
        "printing" => (2, 2075),
        _ => (1, 0),
    };
    let done = if state == "complete" { 100.0 } else { run.done(s) * 100.0 };
    // A print that ended with a fault did not finish. The message says why.
    let mut print = json!({"state": if state == "error" { "cancelled" } else { state }, "filename": p["filename"], "current_layer": run.layer});
    if !run.file.is_empty() && p["filename"] == run.file.as_str() {
        print["used_mm"] = json!(run.used);
        print["flow"] = json!(run.flow);
        print["progress"] = json!(done);
        print["total_duration"] = p["total_duration"].clone();
        if let Some(id) = &run.id {
            print["uuid"] = json!(id);
        }
        if let Some(n) = p["info"]["total_layer"].as_u64().or(run.layers()) {
            print["total_layer"] = json!(n);
        }
        if let Some(t) = run.left(s).filter(|_| status == 2) {
            print["remaining_time_sec"] = json!(t.round());
        }
    }
    let fan = |f: &Value| num(&f["speed"]).map(|v| json!({"speed": (v * 255.0).round()}));
    let mut fans = json!({});
    for (name, f) in [("fan", &s["fan"]), ("aux_fan", get(&parts.aux)), ("box_fan", get(&parts.exhaust)), ("heater_fan", get(&parts.heater_fan)), ("controller_fan", get(&parts.controller_fan))] {
        if let Some(f) = fan(f) {
            fans[name] = f;
        }
    }
    // Sensors that are switched off say nothing. One that sees no filament is enough. A motion sensor sees none
    // until filament has moved for the first time, and at every hesitation: it counts once it has stopped a print.
    let seen: Vec<bool> = parts.sensors.iter().map(|n| (n, &s[n.as_str()])).filter(|(_, x)| x["enabled"] != false)
        .filter_map(|(n, x)| x["filament_detected"].as_bool().filter(|there| *there || state == "paused" || !n.starts_with("filament_motion_sensor"))).collect();
    let mut extruder = json!({"temperature": nozzle["temperature"], "target": nozzle["target"]});
    // Always said, so that an earlier answer does not stay when no sensor knows.
    extruder["filament_detected"] = if seen.is_empty() { Value::Null } else { json!(i64::from(seen.iter().all(|x| *x))) };
    let at = &s["gcode_move"]["gcode_position"];
    let mut v = json!({
        "machine_status": {"status": status, "sub_status": sub, "progress": if status == 2 { done } else { 0.0 }, "exception_status": [], "message": if state == "error" { p["message"].clone() } else { Value::Null }},
        "print_status": print, "extruder": extruder, "fans": fans,
        "heater_bed": {"temperature": s["heater_bed"]["temperature"], "target": s["heater_bed"]["target"]},
        "gcode_move": {"x": at[0], "y": at[1], "z": at[2]}, "toolhead": {"homed_axes": s["toolhead"]["homed_axes"]},
    });
    if let Some(t) = num(&get(&parts.chamber)["temperature"]) {
        v["ztemperature_sensor"] = json!({"temperature": t});
    }
    let light = get(&parts.light);
    let on = num(&light["value"]).map(|x| x > 0.0).or_else(|| light["color_data"].as_array().map(|a| a.iter().flat_map(|c| c.as_array().into_iter().flatten()).any(|x| num(x).is_some_and(|x| x > 0.0))));
    if let Some(on) = on {
        v["led"] = json!({"status": i64::from(on)});
    }
    v
}

/// Klipper runs, but controls no printer: it starts, or it has stopped because of a fault.
fn not_ready(state: &str, why: &str) -> Value {
    let status = if state == "startup" { 0 } else { protocol::NOT_READY };
    // The first lines say what happened; the rest is the same advice every time.
    let why = why.lines().map(str::trim).take_while(|l| !l.starts_with("Once the underlying issue")).filter(|l| !l.is_empty()).collect::<Vec<_>>().join(" ");
    json!({"machine_status": {"status": status, "sub_status": 0, "exception_status": [], "message": if status == 0 { String::new() } else { reason(&why) }}, "print_status": {"state": "", "filename": ""}})
}

/// Grams of the whole file. Some slicers give them for each filament only.
fn weight(m: &Value) -> Option<f64> {
    num(&m["filament_weight_total"]).or_else(|| m["filament_weights"].as_array().map(|a| a.iter().filter_map(num).sum())).filter(|g| *g > 0.0)
}

/// The slicer's figures for a file, as Moonraker read them.
fn detail(file: &str, m: &Value) -> Value {
    let first = |v: &Value| -> Option<String> {
        let s = v.as_str().map(str::to_string).or_else(|| v[0].as_str().map(str::to_string))?;
        let s = s.trim_start_matches('[').trim_end_matches(']').split([';', ',']).map(|x| x.trim().trim_matches(['"', '\'']).to_string()).find(|x| !x.is_empty());
        s
    };
    json!({
        "error_code": 0, "filename": file, "size": m["size"], "print_time": num(&m["estimated_time"]).map(|t| t.round() as u64), "layer": layers(m).unwrap_or(0),
        "total_filament_used": weight(m), "total_filament_mm": num(&m["filament_total"]),
        "color_map": [{"color": first(&m["filament_colors"]), "name": first(&m["filament_type"])}],
    })
}

/// Moonraker counts prints again from 1 when its history is deleted, so the time belongs to the name.
fn print_id(job: &Value) -> Option<String> {
    Some(format!("{}-{}", job["job_id"].as_str()?, num(&job["start_time"])? as i64))
}

fn history(v: &Value) -> Value {
    let list: Vec<Value> = v["jobs"].as_array().into_iter().flatten().filter_map(|j| {
        let result = match j["status"].as_str()? {
            "completed" => 1,
            "in_progress" => return None,
            _ => 2,
        };
        let m = &j["metadata"];
        let mm = num(&j["filament_used"]).filter(|n| *n >= 0.0);
        let per = weight(m).zip(num(&m["filament_total"]).filter(|x| *x > 0.0)).map(|(g, mm)| g / mm);
        Some(json!({
            "task_id": print_id(j)?, "task_name": j["filename"], "begin_time": num(&j["start_time"])? as i64, "end_time": num(&j["end_time"])? as i64, "task_status": result,
            "used_mm": mm, "grams": mm.zip(per).map(|(mm, g)| mm * g),
        }))
    }).collect();
    json!({"history_task_list": list})
}

/// Where the first camera sends its pictures. Moonraker only keeps the addresses.
fn camera(v: &Value, host: &str) -> Value {
    let one = v["webcams"].as_array().into_iter().flatten().filter(|c| c["enabled"] != false).find_map(|c| {
        let url = |k: &str| c[k].as_str().filter(|u| !u.is_empty() && u.chars().all(|c| c.is_ascii_graphic()));
        let service = c["service"].as_str().unwrap_or("").to_ascii_lowercase();
        // Other kinds send video that this app cannot show, but their servers can send pictures as well.
        let stream = if service.is_empty() || service.contains("mjpeg") || service.contains("uv4l") { url("stream_url").map(str::to_string) } else { None };
        let stream = stream.or_else(|| url("snapshot_url").filter(|u| u.contains("action=snapshot")).map(|u| u.replace("action=snapshot", "action=stream")))?;
        let (host, port, path) = split(&stream, host)?;
        Some(json!({"host": host, "port": port, "path": path, "flip_x": c["flip_horizontal"] == true, "flip_y": c["flip_vertical"] == true, "turn": c["rotation"].as_i64().unwrap_or(0).rem_euclid(360)}))
    });
    one.unwrap_or(Value::Null)
}

/// How far the printer can move and how hot it may get, from its own settings.
fn limits(config: &Value, head: &Value) -> Value {
    let c = &config["status"]["configfile"]["settings"];
    let t = &head["status"]["toolhead"];
    let axis = |i: usize| num(&t["axis_minimum"][i]).zip(num(&t["axis_maximum"][i])).map(|(a, b)| [a.max(0.0), b]);
    json!({"x": axis(0), "y": axis(1), "z": axis(2), "nozzle": num(&c["extruder"]["max_temp"]), "bed": num(&c["heater_bed"]["max_temp"]), "diameter": num(&c["extruder"]["nozzle_diameter"]), "kinematics": c["printer"]["kinematics"]})
}

enum End {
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
    loop {
        match follow(cfg, commands, emit) {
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
    Api::new(&cfg.place.host, cfg.place.port.unwrap_or(PORT), cfg.key.as_deref())
}

/// What must be true for the parts and limits that were read to count.
#[derive(Default)]
struct Known {
    parts: Parts,
    ready: bool,
}

fn follow(cfg: &Config, commands: &Receiver<Command>, emit: &SyncSender<Update>) -> End {
    let mut api = api(cfg);
    if let Err(f) = api.get("/server/info") {
        return f.into();
    }
    if emit.send(Update::Connected).is_err() {
        return End::Stop;
    }
    let tell = |method: u32, result: Value| emit.send(Update::Message(json!({"method": method, "result": result}))).is_ok();
    let (mut known, mut run) = (Known::default(), Run::default());
    // Moonraker closes a print in its history a moment after Klipper has ended it.
    let mut again: Option<Instant> = None;
    let mut tries = 0u32;
    let (to, answers) = channel();
    let mut desk = Desk { to, open: 0 };
    let mut done = Vec::new();
    loop {
        let look = match look(&mut api, &mut known, &tell) {
            Ok(v) => v,
            Err(f) => return f.into(),
        };
        let mut pace = EVERY_IDLE;
        let message = match look {
            Look::Not(v) => {
                run.on = false;
                v
            }
            Look::At(s) => {
                let before = run.on;
                if run.see(&s) {
                    tries = 0;
                    if before {
                        again = Some(Instant::now() + Duration::from_secs(3));
                    }
                }
                if run.on {
                    pace = EVERY;
                    if run.meta.is_null() {
                        // An empty answer counts, too: not every file has these figures.
                        run.meta = api.get(&format!("/server/files/metadata?filename={}", encode(&run.file))).unwrap_or(json!({}));
                        run.see(&s);
                    }
                    // Its entry may come a moment later. Some printers keep no history.
                    if run.id.is_none() && (tries < 5 || tries.is_multiple_of(60)) {
                        let last = api.get("/server/history/list?limit=1&order=desc").unwrap_or_default();
                        run.id = Some(&last["jobs"][0]).filter(|j| j["status"] == "in_progress" && j["filename"] == run.file.as_str()).and_then(print_id);
                    }
                    tries += 1;
                }
                status(&known.parts, &run, &s)
            }
        };
        if !tell(protocol::GET_STATUS, message) {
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
        let until = Instant::now() + pace;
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
                Ok(Command::Ask(method, params)) => answer(&mut api, method, &params, &tell),
                Ok(Command::Start(s)) => start(cfg, &mut desk, &s.file),
                Ok(Command::Light(on)) => light(cfg, &mut desk, known.parts.light.as_deref(), on),
                Ok(Command::Order(o)) => order(cfg, &mut desk, &known.parts, &o),
                // The camera of these printers is always on.
                Ok(Command::Camera(_)) => {}
                Ok(Command::Stop) | Err(RecvTimeoutError::Disconnected) => return End::Stop,
                Err(RecvTimeoutError::Timeout) => {}
            }
        }
    }
}

enum Look {
    At(Value),
    /// Klipper is not ready; the message says so.
    Not(Value),
}

/// Reads the state. After Klipper has started again, its parts may be others.
fn look(api: &mut Api, known: &mut Known, tell: &dyn Fn(u32, Value) -> bool) -> Result<Look, Fail> {
    if !known.ready {
        let info = api.get("/server/info")?;
        let state = info["klippy_state"].as_str().unwrap_or("disconnected");
        if state != "ready" {
            let why = match api.get("/printer/info") {
                Ok(v) => v["state_message"].as_str().unwrap_or("").to_string(),
                Err(Fail::No(_)) => "Klipper does not run on the printer's computer".into(),
                Err(f) => return Err(f),
            };
            return Ok(Look::Not(not_ready(state, &why)));
        }
        let list = match api.get("/printer/objects/list") {
            Err(Fail::No(why)) => return Ok(Look::Not(not_ready("startup", &why))),
            r => r?,
        };
        known.parts = Parts::of(&list);
        tell(protocol::GET_ATTRIBUTES, attributes(api)?);
        known.ready = true;
    }
    match api.get(&known.parts.question()) {
        Ok(mut v) => {
            let s = v["status"].take();
            known.ready = matches!(s["webhooks"]["state"].as_str(), Some("ready") | None);
            Ok(Look::At(s)).map(|l| match l {
                Look::At(s) if !known.ready => Look::Not(status(&known.parts, &Run::default(), &s)),
                l => l,
            })
        }
        // It has just ended or begins again. Its state tells more than this refusal.
        Err(Fail::No(why)) => {
            known.ready = false;
            // The next look asks for the reason.
            let info = api.get("/server/info")?;
            let state = info["klippy_state"].as_str().unwrap_or("disconnected");
            if state == "ready" {
                return Ok(Look::Not(not_ready("startup", &why)));
            }
            let why = api.get("/printer/info").ok().and_then(|v| v["state_message"].as_str().map(String::from)).unwrap_or(why);
            Ok(Look::Not(not_ready(state, &why)))
        }
        Err(f) => Err(f),
    }
}

fn attributes(api: &mut Api) -> Result<Value, Fail> {
    // One of these may be missing on an older version. Only a lost connection is a reason to stop.
    let mut ask = |path: &str| match api.get(path) { Err(Fail::No(_)) => Ok(Value::Null), r => r };
    let info = ask("/printer/info")?;
    let config = ask("/printer/objects/query?configfile=settings")?;
    let head = ask("/printer/objects/query?toolhead=axis_minimum,axis_maximum")?;
    let cams = ask("/server/webcams/list")?;
    let camera = camera(&cams, &api.host);
    Ok(json!({"software_version": {"ota_version": info["software_version"]}, "limits": limits(&config, &head), "camera_connected": !camera.is_null(), "camera": camera}))
}

/// Answers a question of the app. All of these only read.
fn answer(api: &mut Api, method: u32, params: &Value, tell: &dyn Fn(u32, Value) -> bool) {
    let result = match method {
        protocol::GET_ATTRIBUTES => attributes(api).ok(),
        protocol::GET_HISTORY => api.get(&format!("/server/history/list?limit={HISTORY}&order=desc")).ok().map(|v| {
            let mut all = history(&v);
            // Moonraker adds up every print it has ever kept.
            if let Ok(t) = api.get("/server/history/totals") {
                (all["total_secs"], all["total_prints"]) = (t["job_totals"]["total_print_time"].clone(), json!(num(&t["job_totals"]["total_jobs"]).map(|n| n as u64)));
            }
            all
        }),
        protocol::GET_DISK => api.get("/server/files/directory?path=config").ok().map(|v| json!({"free_bytes": v["disk_usage"]["free"], "total_bytes": v["disk_usage"]["total"]})),
        protocol::GET_FILE_DETAIL => {
            let file = params["filename"].as_str().unwrap_or("");
            Some(match api.get(&format!("/server/files/metadata?filename={}", encode(file))) {
                Ok(m) => detail(file, &m),
                Err(f) => json!({"error_code": 1021, "error": f.words(), "filename": file}),
            })
        }
        _ => None,
    };
    if let Some(r) = result {
        tell(method, r);
    }
}

/// Brings a sliced file back from the printer.
pub fn download(cfg: &Config, file: &str) -> io::Result<Box<dyn Read + Send>> {
    rest::download(&api(cfg), &format!("/server/files/gcodes/{}", file.split('/').map(encode).collect::<Vec<_>>().join("/")))
}

/// Stores a file on the printer under `name`. It does not start it. See `rest::upload`.
pub fn upload(cfg: &Config, name: &str, file: &mut (impl Read + Seek), sent: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    rest::upload(&api(cfg), "/server/files/upload", &[("root", "gcodes")], name, file, sent)
}

// From here on, the printer does something.

/// Gives one order. It runs beside the questions, because Moonraker answers only when it is done.
fn act(cfg: &Config, desk: &mut Desk, method: u32, path: String) {
    let (mut api, to) = (api(cfg), desk.to.clone());
    desk.open += 1;
    api.patience = Some(SCRIPT);
    std::thread::spawn(move || {
        let result = match api.call("POST", &path, None) {
            Ok(_) => json!({"error_code": 0}),
            Err(f) => json!({"error_code": -1, "error": f.words()}),
        };
        let _ = to.send(json!({"method": method, "result": result}));
    });
}

fn script(cfg: &Config, desk: &mut Desk, method: u32, gcode: &str) {
    act(cfg, desk, method, format!("/printer/gcode/script?script={}", encode(gcode)));
}

fn start(cfg: &Config, desk: &mut Desk, file: &str) {
    act(cfg, desk, protocol::START_PRINT, format!("/printer/print/start?filename={}", encode(file)));
}

fn missing(desk: &mut Desk, method: u32) {
    desk.open += 1;
    let _ = desk.to.send(json!({"method": method, "result": {"error_code": -1, "error": "it does not have this part"}}));
}

/// Names come from the printer's own list of parts, and are used only if they are plain words.
fn word(part: Option<&str>) -> Option<(&str, &str)> {
    let (kind, name) = part?.split_once(' ')?;
    (!name.is_empty() && name.chars().all(|c| c.is_alphanumeric() || "_-.".contains(c))).then_some((kind, name))
}

fn light(cfg: &Config, desk: &mut Desk, part: Option<&str>, on: bool) {
    let n = u8::from(on);
    match word(part) {
        Some(("output_pin", name)) => script(cfg, desk, protocol::LIGHT, &format!("SET_PIN PIN={name} VALUE={n}")),
        Some((_, name)) => script(cfg, desk, protocol::LIGHT, &format!("SET_LED LED={name} RED={n} GREEN={n} BLUE={n} WHITE={n}")),
        None => missing(desk, protocol::LIGHT),
    }
}

/// The G-code for an order, or None if the printer lacks the part.
fn gcode(parts: &Parts, o: &Order) -> Option<String> {
    Some(match o {
        Order::Home => "G28".into(),
        // The way of counting is put back as it was.
        Order::Move(axis, by) if by.is_finite() => format!("SAVE_GCODE_STATE NAME=printer_buddy\nG91\nG1 {}{by:.3} F{}\nRESTORE_GCODE_STATE NAME=printer_buddy\nM400", axis.to_ascii_uppercase(), if *axis == 'z' { 600 } else { 3000 }),
        Order::Move(..) => return None,
        Order::Heat { nozzle, bed } => [("extruder", nozzle), ("heater_bed", bed)].iter().filter_map(|(h, t)| Some(format!("SET_HEATER_TEMPERATURE HEATER={h} TARGET={:.0}", (**t)?))).collect::<Vec<_>>().join("\n"),
        Order::Fan(name, part) => {
            let part = f64::from(*part).min(100.0) / 100.0;
            if name == "fan" {
                return Some(format!("M106 S{:.0}", part * 255.0));
            }
            match word(if name == "aux_fan" { parts.aux.as_deref() } else { parts.exhaust.as_deref() })? {
                ("fan_generic", f) => format!("SET_FAN_SPEED FAN={f} SPEED={part:.2}"),
                _ => return None,
            }
        }
    })
}

fn order(cfg: &Config, desk: &mut Desk, parts: &Parts, o: &Order) {
    match gcode(parts, o) {
        Some(g) => script(cfg, desk, o.method(), &g),
        None => missing(desk, o.method()),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn state(change: Value) -> Value {
        let mut s = json!({"webhooks": {"state": "ready"}, "print_stats": {"state": "printing", "filename": "a.gcode", "filament_used": 0.0, "print_duration": 0.0, "info": {"current_layer": null, "total_layer": null}},
            "virtual_sdcard": {"progress": 0.0, "file_position": 0}, "display_status": {"progress": 0.0}, "gcode_move": {"extrude_factor": 1.0, "gcode_position": [1.0, 2.0, 3.0, 0.0]},
            "toolhead": {"extruder": "extruder", "homed_axes": "xyz"}, "motion_report": {"live_position": [0.0, 0.0, 0.0, 0.0], "live_extruder_velocity": 0.0},
            "extruder": {"temperature": 215.0, "target": 215.0}, "heater_bed": {"temperature": 60.0, "target": 60.0}});
        protocol::merge(&mut s, &change);
        s
    }

    #[test]
    fn addresses_are_read_as_people_write_them() {
        for (s, to) in [("192.168.1.20", "192.168.1.20"), (" http://voron.local/ ", "voron.local"), ("192.168.1.20:7126", "192.168.1.20:7126"), ("mainsail", "mainsail")] {
            assert_eq!(Place::read(s).map(|p| p.to_string()).as_deref(), Some(to), "{s}");
        }
        for s in ["", "192.168.1", "192.168.1.300", "a b", "voron:0", "voron:x", "a\r\nb", "https://voron", "voron/x", "a..b"] {
            assert_eq!(Place::read(s), None, "{s}");
        }
    }

    #[test]
    fn parts_are_found_by_their_names() {
        let p = Parts::of(&json!({"objects": ["webhooks", "extruder", "extruder1", "extruder_stepper x", "heater_bed", "fan", "fan_generic exhaust_fan", "fan_generic RSCS", "heater_fan hotend_fan", "controller_fan electronics",
            "temperature_sensor raspberry_pi", "temperature_sensor Chamber", "output_pin beeper", "neopixel sb_leds", "output_pin caselight", "filament_motion_sensor enc", "gcode_macro PRINT_START"]}));
        assert_eq!([&p.aux, &p.exhaust, &p.chamber, &p.light].map(|x| x.as_deref().unwrap()), ["fan_generic RSCS", "fan_generic exhaust_fan", "temperature_sensor Chamber", "output_pin caselight"]);
        assert_eq!(p.sensors, ["filament_motion_sensor enc"]);
        assert!(p.all.contains(&"extruder1".into()) && !p.all.iter().any(|x| x.contains("macro") || x.contains("stepper") || x.contains("beeper") || x.contains("raspberry")));
        assert!(!p.question().contains(' '));
        assert_eq!(Parts::of(&json!({"objects": ["output_pin beeper"]})).light, None);
    }

    /// A motion sensor says "no filament" until filament has moved. That is no runout.
    #[test]
    fn a_motion_sensor_counts_only_when_it_has_stopped_the_print() {
        let sees = |kind: &str, state_now: &str, there: bool, enabled: bool| {
            let name = format!("{kind} a");
            let parts = Parts::of(&json!({"objects": [name]}));
            status(&parts, &Run::default(), &state(json!({"print_stats": {"state": state_now}, name: {"filament_detected": there, "enabled": enabled}})))["extruder"]["filament_detected"].clone()
        };
        let (switch, motion) = ("filament_switch_sensor", "filament_motion_sensor");
        for (kind, now, there, on, want) in [
            (switch, "standby", false, true, json!(0)), (switch, "printing", true, true, json!(1)), (switch, "printing", false, false, Value::Null),
            (motion, "standby", false, true, Value::Null), (motion, "printing", false, true, Value::Null), (motion, "printing", true, true, json!(1)), (motion, "paused", false, true, json!(0)),
        ] {
            assert_eq!(sees(kind, now, there, on), want, "{kind} {now} {there} {on}");
        }
    }

    #[test]
    fn layers_come_from_the_slicer_or_from_the_height() {
        let mut r = Run::default();
        assert!(r.see(&state(json!({}))), "a print has begun");
        r.meta = json!({"layer_height": 0.2, "first_layer_height": 0.3, "object_height": 10.3, "gcode_start_byte": 100, "gcode_end_byte": 1100});
        assert_eq!(r.layers(), Some(51));
        let mut at = |z: f64, feeds: f64, pos: u64| {
            r.see(&state(json!({"motion_report": {"live_position": [0.0, 0.0, z, 0.0], "live_extruder_velocity": feeds}, "virtual_sdcard": {"file_position": pos}})));
            r.layer
        };
        assert_eq!((at(20.0, 2.0, 50), at(20.0, 2.0, 60)), (0, 0), "purging in the start code");
        assert_eq!((at(0.3, 2.0, 200), at(0.3, 2.0, 210)), (0, 1), "seen twice at the same height");
        assert_eq!((at(5.0, 0.0, 220), at(0.5, 2.0, 230), at(0.5, 2.0, 240)), (1, 1, 2), "a lift between two layers is no layer");
        assert_eq!((at(0.9, 2.0, 250), at(0.9, 2.0, 260), at(0.3, 2.0, 270), at(0.3, 2.0, 280)), (2, 4, 4, 4));
        r.see(&state(json!({"print_stats": {"info": {"current_layer": 9}}})));
        assert_eq!(r.layer, 9);
        assert!(r.see(&state(json!({"print_stats": {"state": "complete"}}))), "it has ended");
        assert!(!r.see(&state(json!({"print_stats": {"state": "complete"}}))));
    }

    #[test]
    fn progress_and_time_left() {
        let mut r = Run::default();
        r.see(&state(json!({})));
        r.meta = json!({"estimated_time": 1000, "gcode_start_byte": 100, "gcode_end_byte": 1100});
        let s = |pos: u64, card: f64, shown: f64, ran: f64| state(json!({"virtual_sdcard": {"file_position": pos, "progress": card}, "display_status": {"progress": shown}, "print_stats": {"print_duration": ran}}));
        assert_eq!(r.left(&s(100, 0.0, 0.0, 0.0)), Some(1000.0));
        assert!((r.done(&s(600, 0.55, 0.55, 0.0)) - 0.5).abs() < 1e-9, "without the thumbnails before the G-code");
        assert!((r.done(&s(600, 0.55, 0.3, 0.0)) - 0.3).abs() < 1e-9, "the slicer's own progress");
        // Half done after 600 s instead of 500 s.
        assert!((r.left(&s(600, 0.55, 0.55, 600.0)).unwrap() - 550.0).abs() < 1e-6);
        r.meta = json!({});
        assert_eq!(r.left(&s(0, 0.01, 0.01, 5.0)), None);
    }

    #[test]
    fn states_are_translated() {
        let of = |v: Value| { let s = status(&Parts::default(), &Run::default(), &state(v)); (s["machine_status"]["status"].as_i64().unwrap(), s["machine_status"]["sub_status"].as_i64().unwrap(), s["print_status"]["state"].as_str().unwrap().to_string()) };
        assert_eq!(of(json!({})), (2, 2075, "printing".into()));
        assert_eq!(of(json!({"heater_bed": {"temperature": 30.0}})).1, 1405);
        assert_eq!(of(json!({"extruder": {"temperature": 30.0}})).1, 1045);
        assert_eq!(of(json!({"print_stats": {"state": "paused"}})).1, 2502);
        assert_eq!(of(json!({"print_stats": {"state": "error"}})), (1, 0, "cancelled".into()));
        assert_eq!(of(json!({"webhooks": {"state": "startup"}})).0, 0);
        let s = status(&Parts::default(), &Run::default(), &state(json!({"webhooks": {"state": "shutdown", "state_message": "MCU 'mcu' shutdown: Heater extruder not heating at expected rate\nOnce the underlying issue is corrected, use the\n\"FIRMWARE_RESTART\" command.\nPrinter is shutdown"}})));
        assert_eq!((s["machine_status"]["status"].as_i64(), s["machine_status"]["message"].as_str()), (Some(protocol::NOT_READY), Some("MCU 'mcu' shutdown: Heater extruder not heating at expected rate")));
    }

    #[test]
    fn the_camera_is_found_by_its_address() {
        let cam = |v: Value| { let c = camera(&json!({"webcams": [v]}), "voron"); (c["host"].as_str().unwrap_or("").to_string(), c["port"].as_u64().unwrap_or(0), c["path"].as_str().unwrap_or("").to_string()) };
        assert_eq!(cam(json!({"service": "mjpegstreamer", "stream_url": "/webcam/?action=stream"})), ("voron".into(), 80, "/webcam/?action=stream".into()));
        assert_eq!(cam(json!({"service": "webrtc-camerastreamer", "stream_url": "/webcam/webrtc", "snapshot_url": "http://10.0.0.5:8080/?action=snapshot"})), ("10.0.0.5".into(), 8080, "/?action=stream".into()));
        for v in [json!({"enabled": false, "stream_url": "/x"}), json!({"stream_url": "https://x/y"}), json!({"stream_url": "/a\r\nX: 1"}), json!({"service": "hlsstream", "stream_url": "/x"}), json!({})] {
            assert_eq!(cam(v.clone()).1, 0, "{v}");
        }
        let c = camera(&json!({"webcams": [{"stream_url": "/x", "rotation": -90, "flip_horizontal": true}]}), "voron");
        assert_eq!((&c["turn"], &c["flip_x"], &c["flip_y"]), (&json!(270), &json!(true), &json!(false)));
    }

    #[test]
    fn orders_use_only_parts_that_are_there() {
        let p = Parts::of(&json!({"objects": ["fan", "fan_generic aux", "fan_generic exhaust;M112"]}));
        assert_eq!(gcode(&p, &Order::Home).as_deref(), Some("G28"));
        assert!(gcode(&p, &Order::Move('z', 10.0)).unwrap().contains("G91\nG1 Z10.000 F600\nRESTORE"));
        assert_eq!(gcode(&p, &Order::Move('x', f64::NAN)), None);
        assert_eq!(word(Some("output_pin a b")), None);
        assert_eq!(word(Some("led \"x\"")), None);
        assert_eq!(word(Some("led my_light")), Some(("led", "my_light")));
    }

    #[test]
    fn refusals_keep_klippers_own_words() {
        assert_eq!(reason("{'error': 'WebRequestError', 'message': 'Must home axis first: 0.000 0.000 5.000 [0.000]'}"), "Must home axis first: 0.000 0.000 5.000 [0.000]");
        assert_eq!(reason("Heater not hot enough.\\nTry again"), "Heater not hot enough. Try again");
    }

    #[test]
    fn the_history_has_the_filament_of_each_print() {
        let h = history(&json!({"jobs": [
            {"job_id": "00000A", "filename": "b.gcode", "status": "in_progress", "start_time": 5.5, "end_time": null},
            {"job_id": "000009", "filename": "a.gcode", "status": "completed", "start_time": 100.7, "end_time": 200.2, "filament_used": 500.0, "metadata": {"filament_total": 1000.0, "filament_weights": [2.0, 1.0]}},
            {"job_id": "000008", "filename": "a.gcode", "status": "klippy_shutdown", "start_time": 10.0, "end_time": 20.0, "filament_used": 5.0, "metadata": {}}]}));
        let l = h["history_task_list"].as_array().unwrap();
        assert_eq!(l.len(), 2);
        assert_eq!((&l[0]["task_id"], &l[0]["task_status"], &l[0]["used_mm"], &l[0]["grams"]), (&json!("000009-100"), &json!(1), &json!(500.0), &json!(1.5)));
        assert_eq!((&l[1]["task_status"], &l[1]["grams"]), (&json!(2), &Value::Null));
    }
}
