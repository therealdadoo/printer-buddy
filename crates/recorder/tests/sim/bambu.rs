//! A stand-in for a printer of Bambu Lab: messages, files and camera, all encrypted, with a certificate
//! made for the occasion. Several can run on different addresses of this computer; all use the same ports.
use buddy_recorder::tls::{Testing, TESTING};
use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair};
use rustls::pki_types::{CertificateDer, PrivatePkcs8KeyDer};
use rustls::{HandshakeKind, ServerConfig, ServerConnection, StreamOwned};
use serde_json::{json, Value};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::Duration;

pub const CODE: &str = "12345678";

type Tls = StreamOwned<ServerConnection, TcpStream>;

struct World {
    maker: Vec<u8>,
    key: KeyPair,
    ports: [u16; 3],
}

fn params(name: &str) -> CertificateParams {
    let mut p = CertificateParams::new(vec![]).unwrap();
    p.distinguished_name.push(DnType::CommonName, name);
    p
}

fn maker() -> CertificateParams {
    let mut p = params("Sample maker");
    p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
    p
}

fn world() -> &'static World {
    static W: OnceLock<World> = OnceLock::new();
    W.get_or_init(|| {
        let key = KeyPair::generate().unwrap();
        let maker = maker().self_signed(&key).unwrap().der().to_vec();
        let free = [0; 3].map(|_| TcpListener::bind(("127.0.0.1", 0)).unwrap());
        let ports = [0, 1, 2].map(|i: usize| free[i].local_addr().unwrap().port());
        TESTING.set(Testing { maker: maker.clone(), mqtt: ports[0], files: ports[1], camera: ports[2] }).unwrap();
        World { maker, key, ports }
    })
}

#[derive(Default)]
struct State {
    print: Value,
    /// What the printer has said, for all who listen.
    said: Vec<Value>,
    files: BTreeMap<String, Vec<u8>>,
    closed: bool,
    /// All that was asked of it.
    orders: Vec<String>,
    /// How the connections for files began.
    kinds: Vec<Option<HandshakeKind>>,
}

#[derive(Clone)]
pub struct Bambu {
    pub ip: String,
    pub serial: String,
    state: Arc<Mutex<State>>,
}

/// A project as the slicer sends it, with the commands of one plate.
pub fn project(plate: u32, code: &str) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(std::io::Cursor::new(Vec::new()));
    let how = zip::write::SimpleFileOptions::default();
    z.start_file("3D/3dmodel.model", how).unwrap();
    z.write_all(b"<model/>").unwrap();
    z.start_file(format!("Metadata/plate_{plate}.gcode"), how).unwrap();
    z.write_all(code.as_bytes()).unwrap();
    z.finish().unwrap().into_inner()
}

/// Sliced for this printer: `layers` of 100 mm in ten percent each. `more` comes at the end.
pub fn sliced(layers: usize, more: &str) -> String {
    let mut s = String::from("; HEADER_BLOCK_START\n; BambuStudio 02.00.00.00\n; HEADER_BLOCK_END\nM140 S60\nM104 S220\nM83\nM73 P0 R20\n");
    let all = layers * 10;
    for n in 0..all {
        if n % 10 == 0 {
            s += "; CHANGE_LAYER\n; Z_HEIGHT: 0.2\n; LAYER_HEIGHT: 0.2\n";
        }
        s += &format!("M73 P{} R{}\nG1 X10 Y10 E10\n", n * 100 / all, 20 - n * 20 / all);
    }
    let mm = layers * 100;
    s + &format!("M73 P100 R0\n; filament used [mm] = {mm}\n; filament used [g] = {:.2}\n; filament_density: 1.24\n; filament_diameter: 1.75\n; filament_type = PLA\n; printer_model = Bambu Lab A1\n; nozzle_diameter = 0.4\n{more}", mm as f64 * 2.982_57 / 1000.0)
}

impl Bambu {
    pub fn start(ip: &str, serial: &str) -> Bambu {
        Bambu::with(ip, serial, false)
    }

    /// `false_maker`: its certificate is signed by nobody known.
    pub fn with(ip: &str, serial: &str, false_maker: bool) -> Bambu {
        let w = world();
        let (key, other) = (KeyPair::generate().unwrap(), KeyPair::generate().unwrap());
        let cert = params(serial).signed_by(&key, &Issuer::new(maker(), if false_maker { &other } else { &w.key })).unwrap();
        let config = ServerConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider())).with_protocol_versions(&[&rustls::version::TLS12]).unwrap()
            .with_no_client_auth().with_single_cert(vec![CertificateDer::from(cert.der().to_vec())], PrivatePkcs8KeyDer::from(key.serialize_der()).into()).unwrap();
        assert!(!w.maker.is_empty());
        let config = Arc::new(config);
        let b = Bambu { ip: ip.into(), serial: serial.into(), state: Arc::default() };
        b.state.lock().unwrap().print = json!({"command": "push_status", "gcode_state": "IDLE", "subtask_name": "", "gcode_file": "", "subtask_id": "0", "task_id": "0", "layer_num": 0, "total_layer_num": 0,
            "mc_percent": 0, "mc_remaining_time": 0, "nozzle_temper": 25.1, "nozzle_target_temper": 0, "bed_temper": 24.0, "bed_target_temper": 0, "chamber_temper": 5, "cooling_fan_speed": "0", "big_fan1_speed": "0", "big_fan2_speed": "0",
            "heatbreak_fan_speed": "0", "nozzle_diameter": "0.4", "stg_cur": 255, "print_error": 0, "lights_report": [{"node": "chamber_light", "mode": "on"}]});
        for (i, port) in w.ports.into_iter().enumerate() {
            let l = TcpListener::bind((ip, port)).unwrap();
            let (b, config) = (b.clone(), config.clone());
            std::thread::spawn(move || for c in l.incoming().flatten() {
                let (b, config) = (b.clone(), config.clone());
                std::thread::spawn(move || {
                    let c = ServerConnection::new(config.clone()).map(|s| StreamOwned::new(s, c)).unwrap();
                    match i { 0 => b.talk(c), 1 => b.shelf(c, config), _ => b.film(c) }
                });
            });
        }
        b
    }

    pub fn address(&self) -> String {
        format!("{}:{}", self.ip, world().ports[0])
    }

    /// Changes what it reports, and tells only the change, as a real one does.
    pub fn push(&self, change: Value) {
        let mut s = self.state.lock().unwrap();
        for (k, v) in change.as_object().unwrap() {
            s.print[k] = v.clone();
        }
        let mut say = change;
        say["command"] = json!("push_status");
        s.said.push(json!({"print": say}));
    }

    pub fn begin(&self, name: &str, layers: u64, plate: u32) {
        self.push(json!({"gcode_state": "PREPARE", "subtask_name": name, "gcode_file": format!("/data/Metadata/plate_{plate}.gcode"), "stg_cur": 2, "nozzle_target_temper": 220}));
        self.push(json!({"gcode_state": "RUNNING", "total_layer_num": layers, "layer_num": 0, "mc_percent": 0, "mc_remaining_time": 20, "stg_cur": 0, "nozzle_temper": 219.8, "cooling_fan_speed": "15"}));
    }

    pub fn at(&self, layer: u64, percent: u64) {
        self.push(json!({"layer_num": layer, "mc_percent": percent, "mc_remaining_time": 20 - percent / 5}));
    }

    pub fn store(&self, path: &str, body: Vec<u8>) {
        self.state.lock().unwrap().files.insert(path.into(), body);
    }

    /// Firmware can refuse files to other programs.
    pub fn close_files(&self) {
        self.state.lock().unwrap().closed = true;
    }

    pub fn orders(&self) -> Vec<String> {
        self.state.lock().unwrap().orders.clone()
    }

    pub fn kinds(&self) -> Vec<Option<HandshakeKind>> {
        self.state.lock().unwrap().kinds.clone()
    }

    fn talk(&self, mut c: Tls) {
        let mut buf = Vec::new();
        let mut next = 0;
        let mut listens = false;
        loop {
            let _ = c.sock.set_read_timeout(Some(Duration::from_millis(20)));
            let mut part = [0; 4096];
            match c.read(&mut part) {
                Ok(0) => return,
                Ok(n) => buf.extend(&part[..n]),
                Err(e) if matches!(e.kind(), std::io::ErrorKind::WouldBlock | std::io::ErrorKind::TimedOut) => {}
                Err(_) => return,
            }
            while let Some((kind, body)) = take(&mut buf) {
                let word = |at: usize| { let n = u16::from_be_bytes([body[at], body[at + 1]]) as usize; (String::from_utf8(body[at + 2..at + 2 + n].to_vec()).unwrap(), at + 2 + n) };
                match kind >> 4 {
                    1 => {
                        let (_, at) = word(10);
                        let (user, at) = word(at);
                        let good = user == "bblp" && word(at).0 == CODE;
                        c.write_all(&[0x20, 2, 0, if good { 0 } else { 5 }]).unwrap();
                        if !good {
                            return;
                        }
                    }
                    8 => {
                        let (subject, _) = word(2);
                        assert_eq!(subject, format!("device/{}/report", self.serial));
                        next = self.state.lock().unwrap().said.len();
                        listens = true;
                        c.write_all(&[0x90, 3, body[0], body[1], 0]).unwrap();
                    }
                    3 => {
                        let (subject, at) = word(0);
                        assert_eq!(subject, format!("device/{}/request", self.serial));
                        let v: Value = serde_json::from_slice(&body[at..]).unwrap();
                        let what = v.as_object().unwrap().values().next().unwrap()["command"].as_str().unwrap().to_string();
                        self.state.lock().unwrap().orders.push(what.clone());
                        let answer = if what == "get_version" {
                            json!({"info": {"command": "get_version", "module": [{"name": "esp32", "sw_ver": "00.01"}, {"name": "ota", "sw_ver": "01.04.00.00", "sn": self.serial}]}})
                        } else {
                            json!({"print": self.state.lock().unwrap().print})
                        };
                        self.say(&mut c, &answer);
                    }
                    12 => c.write_all(&[0xD0, 0]).unwrap(),
                    _ => return,
                }
            }
            let news = { let s = self.state.lock().unwrap(); s.said[next.min(s.said.len())..].to_vec() };
            for v in news.iter().filter(|_| listens) {
                next += 1;
                self.say(&mut c, v);
            }
            if c.flush().is_err() {
                return;
            }
        }
    }

    fn say(&self, c: &mut Tls, v: &Value) {
        let subject = format!("device/{}/report", self.serial);
        let mut body = (subject.len() as u16).to_be_bytes().to_vec();
        body.extend(subject.bytes());
        body.extend(v.to_string().bytes());
        let (mut p, mut n) = (vec![0x30], body.len());
        while n > 127 {
            p.push((n % 128) as u8 | 0x80);
            n /= 128;
        }
        p.push(n as u8);
        p.extend(body);
        let _ = c.write_all(&p);
    }

    fn shelf(&self, c: Tls, config: Arc<ServerConfig>) {
        if self.state.lock().unwrap().closed {
            return;
        }
        let mut c = BufReader::new(c);
        let say = |c: &mut BufReader<Tls>, s: &str| { let w = c.get_mut(); w.write_all(format!("{s}\r\n").as_bytes()).unwrap(); w.flush().unwrap(); };
        say(&mut c, "220 (vsFTPd 3.0.5)");
        let mut data: Option<TcpListener> = None;
        loop {
            let mut line = String::new();
            if c.read_line(&mut line).unwrap_or(0) == 0 {
                return;
            }
            let (order, word) = line.trim_end().split_once(' ').unwrap_or((line.trim_end(), ""));
            match order {
                "USER" => say(&mut c, "331 Please specify the password."),
                "PASS" if word == CODE => say(&mut c, "230-Welcome\r\n230 Login successful."),
                "PASS" => say(&mut c, "530 Login incorrect."),
                "PBSZ" | "PROT" | "TYPE" => say(&mut c, "200 OK."),
                "PASV" => {
                    let l = TcpListener::bind((self.ip.as_str(), 0)).unwrap();
                    let p = l.local_addr().unwrap().port();
                    data = Some(l);
                    // The address in the answer is wrong on purpose: it must not be used.
                    say(&mut c, &format!("227 Entering Passive Mode (0,0,0,0,{},{}).", p >> 8, p & 255));
                }
                "RETR" => {
                    let l = data.take().unwrap();
                    let body = self.state.lock().unwrap().files.get(word).cloned();
                    let Some(body) = body else { say(&mut c, "550 Failed to open file."); continue };
                    say(&mut c, "150 Opening BINARY mode data connection.");
                    let mut d = StreamOwned::new(ServerConnection::new(config.clone()).unwrap(), l.accept().unwrap().0);
                    d.write_all(&body).unwrap();
                    d.flush().unwrap();
                    self.state.lock().unwrap().kinds.push(d.conn.handshake_kind());
                    // It ends without a goodbye, like some printers.
                    drop(d);
                    say(&mut c, "226 Transfer complete.");
                }
                _ => say(&mut c, "500 Unknown command."),
            }
        }
    }

    fn film(&self, mut c: Tls) {
        let mut hello = [0; 80];
        if c.read_exact(&mut hello).is_err() || hello[..8] != [0x40, 0, 0, 0, 0, 0x30, 0, 0] || !hello[16..].starts_with(b"bblp\0") || &hello[48..56] != CODE.as_bytes() {
            return;
        }
        for jpeg in [&include_bytes!("cam1.jpg")[..], include_bytes!("cam2.jpg"), include_bytes!("cam3.jpg"), include_bytes!("cam4.jpg")].iter().cycle() {
            let mut head = [0; 16];
            head[..4].copy_from_slice(&(jpeg.len() as u32).to_le_bytes());
            if c.write_all(&head).and_then(|()| c.write_all(jpeg)).and_then(|()| c.flush()).is_err() {
                return;
            }
            std::thread::sleep(Duration::from_millis(200));
        }
    }
}

fn take(buf: &mut Vec<u8>) -> Option<(u8, Vec<u8>)> {
    let (mut n, mut i) = (0, 1);
    loop {
        let b = *buf.get(i)?;
        n |= ((b & 127) as usize) << (7 * (i - 1));
        i += 1;
        if b < 128 {
            break;
        }
    }
    if buf.len() < i + n {
        return None;
    }
    let r = (buf[0], buf[i..i + n].to_vec());
    buf.drain(..i + n);
    Some(r)
}
