//! A stand-in for OctoPrint, with the answers in the shapes that the real one (2.0.3) gave.
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

#[derive(Default)]
struct State {
    /// What it is doing, as its flags name it. Empty: not connected to the printer.
    doing: Vec<&'static str>,
    heat: [[f64; 2]; 2],
    /// The chosen file, and how far it is: byte and seconds.
    chosen: Option<String>,
    at: Option<(usize, u64)>,
    files: BTreeMap<String, (Vec<u8>, Value)>,
    /// Everything that was asked with POST, in order.
    orders: Vec<String>,
    /// The user has allowed the app that asks for access.
    allow: Option<bool>,
    /// Its clock is so many seconds ahead.
    ahead: i64,
}

#[derive(Clone)]
pub struct Octoprint {
    pub port: u16,
    state: Arc<Mutex<State>>,
}

pub const KEY: &str = "secretkey";

/// A sliced file as Cura writes it: layers of 100 mm.
pub fn sliced(layers: usize) -> String {
    let mut s = format!(";FLAVOR:Marlin\n;TIME:3600\n;Filament used: {}m\n;Layer height: 0.2\n;TARGET_MACHINE.NAME:Ender 3\n;Generated with Cura_SteamEngine 5.8.0\nM140 S60\nM104 S200\nG28\nM83\n", layers as f64 / 10.0);
    for n in 0..layers {
        s += &format!(";LAYER:{n}\nG1 X10 Y10 E100\n");
    }
    s + "M104 S0\nM84\n"
}

pub fn clock() -> f64 {
    SystemTime::now().duration_since(UNIX_EPOCH).unwrap().as_secs_f64()
}

impl Octoprint {
    pub fn start(ip: &str) -> Octoprint {
        let l = TcpListener::bind((ip, 0)).unwrap();
        let o = Octoprint { port: l.local_addr().unwrap().port(), state: Arc::default() };
        {
            let mut s = o.state.lock().unwrap();
            s.doing = vec!["ready"];
            s.heat = [[22.0, 0.0], [21.0, 0.0]];
        }
        let s = o.clone();
        std::thread::spawn(move || for c in l.incoming().flatten() {
            let s = s.clone();
            std::thread::spawn(move || s.serve(c));
        });
        o
    }

    pub fn address(&self) -> String {
        format!("127.0.0.1:{}", self.port)
    }

    pub fn orders(&self) -> Vec<String> {
        self.state.lock().unwrap().orders.clone()
    }

    pub fn file(&self, name: &str) -> Option<Vec<u8>> {
        self.state.lock().unwrap().files.get(name).map(|f| f.0.clone())
    }

    pub fn store(&self, name: &str, body: Vec<u8>) {
        let mm = String::from_utf8_lossy(&body).matches("E100").count() as f64 * 100.0;
        let entry = json!({"type": "machinecode", "typePath": ["machinecode", "gcode"], "origin": "local", "name": name.rsplit('/').next(), "path": name, "size": body.len(), "gcodeAnalysis": {"estimatedPrintTime": 3000.0, "filament": {"tool0": {"length": mm, "volume": 0.0}}}});
        self.state.lock().unwrap().files.insert(name.into(), (body, entry));
    }

    pub fn allow(&self, yes: bool) {
        self.state.lock().unwrap().allow = Some(yes);
    }

    /// The question of the next app is open again.
    pub fn undecided(&self) {
        self.state.lock().unwrap().allow = None;
    }

    pub fn clock_ahead(&self, s: i64) {
        self.state.lock().unwrap().ahead = s;
    }

    /// Empty: the printer is switched off.
    pub fn doing(&self, flags: &[&'static str]) {
        self.state.lock().unwrap().doing = flags.to_vec();
    }

    /// Notes with a file how its last print ended.
    pub fn past(&self, file: &str, end: f64, secs: f64, good: bool) {
        let mut s = self.state.lock().unwrap();
        let end = end + s.ahead as f64;
        let mut last = json!({"date": end, "success": good});
        if good {
            last["printTime"] = json!(secs);
        }
        s.files.get_mut(file).unwrap().1["prints"] = json!({"success": 1, "failure": 0, "last": last});
    }

    /// Prints the file up to this layer, one after the other.
    pub fn print(&self, file: &str, until: usize, step: Duration) {
        let body = self.file(file).unwrap();
        let text = String::from_utf8(body).unwrap();
        {
            let mut s = self.state.lock().unwrap();
            (s.doing, s.chosen, s.at) = (vec!["printing"], Some(file.into()), Some((0, 0)));
            s.heat = [[200.0, 200.0], [60.0, 60.0]];
        }
        let mut byte = 0;
        for n in 0..until {
            std::thread::sleep(step);
            byte += text[byte..].find("E100\n").unwrap() + 5;
            self.state.lock().unwrap().at = Some((byte, n as u64 * 10));
        }
        std::thread::sleep(step);
    }

    pub fn end(&self, file: &str, good: bool) {
        {
            let mut s = self.state.lock().unwrap();
            s.doing = vec!["ready"];
            s.heat = [[200.0, 0.0], [60.0, 0.0]];
            // After a stop it forgets the place at once.
            s.at = good.then(|| (s.files[file].0.len(), 3600));
        }
        self.past(file, clock(), 2.0, good);
    }

    fn serve(&self, mut c: TcpStream) -> Option<()> {
        let mut r = BufReader::new(c.try_clone().ok()?);
        loop {
            let mut first = String::new();
            if r.read_line(&mut first).ok()? == 0 {
                return None;
            }
            let (mut length, mut key, mut mark) = (0, None, String::new());
            loop {
                let mut h = String::new();
                r.read_line(&mut h).ok()?;
                let Some((k, v)) = h.trim().split_once(": ") else { break };
                match k.to_ascii_lowercase().as_str() {
                    "content-length" => length = v.parse().ok()?,
                    "x-api-key" => key = Some(v.to_string()),
                    "content-type" => mark = v.split_once("boundary=").map_or(String::new(), |x| x.1.into()),
                    _ => {}
                }
            }
            let mut body = vec![0; length];
            r.read_exact(&mut body).ok()?;
            let mut words = first.split(' ');
            let (method, url) = (words.next()?, words.next()?);
            let path = plain(url.split('?').next()?);
            let (code, body) = self.answer(method, &path, key, &body, &mark);
            let ahead = self.state.lock().unwrap().ahead;
            let date = (chrono::Utc::now() + chrono::Duration::seconds(ahead)).format("%a, %d %b %Y %H:%M:%S GMT");
            // "No content" comes without a length.
            let size = if code == 204 { String::new() } else { format!("Content-Length: {}\r\n", body.len()) };
            write!(c, "HTTP/1.1 {code} WHATEVER\r\nServer: TornadoServer/6.4\r\nDate: {date}\r\nContent-Type: application/json\r\n{size}\r\n").ok()?;
            c.write_all(&body).ok()?;
        }
    }

    fn answer(&self, method: &str, path: &str, key: Option<String>, body: &[u8], mark: &str) -> (u16, Vec<u8>) {
        let mut s = self.state.lock().unwrap();
        let ok = |v: Value| (200, v.to_string().into_bytes());
        let none = || (204, Vec::new());
        let no = |n: u16, why: &str| (n, json!({"error": why}).to_string().into_bytes());
        // These need no key.
        match (method, path) {
            ("GET", "/plugin/appkeys/probe") => return none(),
            ("POST", "/plugin/appkeys/request") => return (201, json!({"app_token": "sign", "auth_dialog": "x"}).to_string().into_bytes()),
            ("GET", "/plugin/appkeys/request/sign") => return match s.allow {
                None => (202, json!({"message": "Awaiting decision"}).to_string().into_bytes()),
                Some(true) => ok(json!({"api_key": KEY})),
                Some(false) => no(404, "The requested URL was not found"),
            },
            ("GET", _) if !path.starts_with("/api/") && !path.starts_with("/downloads/") => return no(404, "The requested URL was not found"),
            _ => {}
        }
        if key.as_deref() != Some(KEY) {
            return no(403, "You don't have the permission to access the requested resource.");
        }
        let on = !s.doing.is_empty();
        let file = path.strip_prefix("/api/files/local/").map(String::from);
        if method == "POST" && path == "/api/files/local" {
            let text = String::from_utf8_lossy(body);
            let (name, from) = (text.split("filename=\"").nth(1).and_then(|t| t.split('"').next()).unwrap().to_string(), text.find("octet-stream\r\n\r\n").unwrap() + 16);
            let part = body[from..body.len() - mark.len() - 8].to_vec();
            drop(s);
            self.store(&name, part);
            return (201, json!({"done": true, "files": {"local": {"name": name, "path": name}}}).to_string().into_bytes());
        }
        if method == "POST" {
            s.orders.push(format!("{path} {}", serde_json::from_slice::<Value>(body).unwrap()));
            return match file {
                Some(f) if !s.files.contains_key(&f) => no(404, "File not found on 'local'"),
                Some(f) => {
                    (s.chosen, s.doing, s.at) = (Some(f), vec!["printing"], Some((0, 0)));
                    none()
                }
                None if !on => no(409, "Printer is not operational"),
                None => none(),
            };
        }
        let flags = |s: &State| {
            let mut f = json!({"operational": true, "sdReady": false, "closedOrError": false});
            s.doing.iter().for_each(|k| f[k] = json!(true));
            f
        };
        let heat = |h: [f64; 2]| json!({"actual": h[0], "target": h[1], "offset": 0});
        match path {
            "/api/version" => ok(json!({"api": "0.1", "server": "1.10.2", "text": "OctoPrint 1.10.2"})),
            "/api/connection" => ok(json!({"current": {"state": "Operational", "port": "VIRTUAL", "baudrate": 115_200, "printerProfile": "_default"}, "options": {}})),
            "/api/settings" => ok(json!({"appearance": {"name": "Ender"}, "plugins": {"discovery": {"upnpUuid": format!("test{}", self.port)}}, "webcam": {"webcamEnabled": true, "streamUrl": ""}})),
            "/api/printerprofiles/_default" => ok(json!({"id": "_default", "volume": {"width": 220.0, "depth": 220.0, "height": 250.0, "origin": "lowerleft"}, "heatedBed": true, "extruder": {"count": 1, "nozzleDiameter": 0.4}})),
            "/api/printer" if on => ok(json!({"temperature": {"tool0": heat(s.heat[0]), "bed": heat(s.heat[1])}, "state": {"text": "x", "flags": flags(&s), "error": ""}})),
            "/api/printer" => no(409, "Printer is not operational"),
            "/api/job" => {
                let f = s.chosen.as_ref().map(|f| (f, s.files[f].0.len()));
                ok(json!({"state": if on { "Operational" } else { "Offline" }, "job": {"file": {"name": f.map(|f| f.0), "path": f.map(|f| f.0), "size": f.map(|f| f.1), "origin": "local"}},
                    "progress": {"completion": s.at.zip(f).map(|(a, f)| a.0 as f64 * 100.0 / f.1 as f64), "filepos": s.at.map(|a| a.0), "printTime": s.at.map(|a| a.1), "printTimeLeft": null}}))
            }
            "/api/files/local" => ok(json!({"files": s.files.values().map(|f| &f.1).collect::<Vec<_>>(), "free": 24_000_000_000u64, "total": 32_000_000_000u64})),
            _ => match (file, path.strip_prefix("/downloads/files/local/")) {
                (Some(f), _) => s.files.get(&f).map_or_else(|| no(404, "not found"), |f| ok(f.1.clone())),
                (_, Some(f)) => s.files.get(f).map_or_else(|| no(404, "not found"), |f| (200, f.0.clone())),
                _ => no(404, "The requested URL was not found"),
            },
        }
    }
}

fn plain(s: &str) -> String {
    let (b, mut out, mut i) = (s.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        match (b[i], s.get(i + 1..i + 3).and_then(|h| u8::from_str_radix(h, 16).ok())) {
            (b'%', Some(n)) => { out.push(n); i += 3 }
            (n, _) => { out.push(n); i += 1 }
        }
    }
    String::from_utf8_lossy(&out).into()
}
