//! A stand-in for a Centauri Carbon 2, built from the community protocol description.
//! It answers discovery, runs an MQTT broker, and serves G-code only while idle.
use bytes::BytesMut;
use rumqttc::mqttbytes::{v4::*, Error, QoS};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::io::{Read, Write};
use std::net::{Shutdown, TcpListener, TcpStream, UdpSocket};
use std::sync::{Arc, Mutex};
use std::time::Duration;

pub const SERIAL: &str = "CC2TESTSERIAL001";

#[derive(Default)]
struct State {
    status: Value,
    event: i64,
    clients: Vec<Peer>,
    /// Every request method received, to prove that nothing but reading happens.
    methods: Vec<u64>,
    registrations: usize,
    clean_goodbyes: usize,
    refuse: Vec<&'static str>,
    /// Room for this many programs; their names stay taken, as when a program ends without a goodbye.
    room: Option<usize>,
    names: Vec<String>,
    /// Names stay taken after the end: Some(true) answers over a held place, Some(false) does not.
    holds: Option<bool>,
    deaf: Vec<String>,
    history: Vec<Value>,
    /// The slicer's grams of each stored file.
    grams: HashMap<String, f64>,
    /// Files that were sent to the printer: how much has arrived, and the finished ones.
    arriving: HashMap<String, Vec<u8>>,
    stored: HashMap<String, Vec<u8>>,
    /// The parameters of every accepted order to print.
    starts: Vec<Value>,
    /// The next order to print gets this answer.
    start_error: i64,
    upload_error: i64,
    /// The next order for the light gets this answer.
    light_error: i64,
    /// Orders for diagnosis, and the answer to the next one.
    orders: Vec<(u64, Value)>,
    order_error: i64,
    /// The camera's picture is on; who watches it; pictures and orders so far.
    video: bool,
    watching: usize,
    switched: Vec<bool>,
    /// Time that every part of a file takes.
    slow: Duration,
}

struct Peer {
    stream: TcpStream,
    topics: Vec<String>,
}

#[derive(Clone)]
pub struct Sim {
    state: Arc<Mutex<State>>,
    pub mqtt: u16,
    pub http: u16,
    pub camera: u16,
    pub udp: u16,
}

impl Sim {
    /// Port 0 picks a free one.
    pub fn start(
        host: &str,
        ports: [u16; 3],
        code: &'static str,
        files: HashMap<String, String>,
    ) -> Sim {
        let mqtt = TcpListener::bind((host, ports[0])).unwrap();
        let http = TcpListener::bind((host, ports[1])).unwrap();
        let camera = TcpListener::bind((host, if ports[1] == 0 { 0 } else { 8080 })).unwrap();
        let udp = UdpSocket::bind((host, ports[2])).unwrap();
        let sim = Sim {
            state: Default::default(),
            mqtt: mqtt.local_addr().unwrap().port(),
            http: http.local_addr().unwrap().port(),
            camera: camera.local_addr().unwrap().port(),
            udp: udp.local_addr().unwrap().port(),
        };
        sim.state.lock().unwrap().status = json!({
            "machine_status": {"status": 1, "sub_status": 0, "exception_status": [], "progress": 0},
            "print_status": {"filename": "", "uuid": "", "current_layer": 0, "total_layer": 0},
            "extruder": {"temperature": 25.0, "target": 0, "filament_detect_enable": 1, "filament_detected": 1},
            "heater_bed": {"temperature": 24.0, "target": 0},
            "gcode_move_inf": {"x": 0.0, "y": 0.0, "z": 0.0, "e": 0.0},
            "led": {"status": 0},
            "external_device": {"camera": true, "u_disk": false, "type": "0"}
        });
        sim.state.lock().unwrap().grams = files
            .iter()
            .filter_map(|(n, body)| {
                let g = body.rsplit("filament used [g] = ").next()?;
                Some((n.clone(), g.lines().next()?.parse().ok()?))
            })
            .collect();
        let needs_code = i32::from(code != "123456");
        std::thread::spawn(move || {
            let mut b = [0; 1024];
            while let Ok((n, from)) = udp.recv_from(&mut b) {
                if serde_json::from_slice::<Value>(&b[..n]).is_ok_and(|v| v["method"] == 7000) {
                    let r = json!({"id": 0, "result": {"host_name": "Workshop", "machine_model": "Centauri Carbon 2",
                        "sn": SERIAL, "token_status": needs_code, "lan_status": 1}});
                    let _ = udp.send_to(r.to_string().as_bytes(), from);
                }
            }
        });
        let s = sim.clone();
        std::thread::spawn(move || {
            for c in mqtt.incoming().flatten() {
                let s = s.clone();
                std::thread::spawn(move || s.client(c, code));
            }
        });
        let s = sim.clone();
        std::thread::spawn(move || {
            for c in camera.incoming().flatten() {
                let s = s.clone();
                std::thread::spawn(move || s.film(c));
            }
        });
        let s = sim.clone();
        let files = Arc::new(files);
        std::thread::spawn(move || {
            for c in http.incoming().flatten() {
                let (s, files) = (s.clone(), files.clone());
                std::thread::spawn(move || s.serve_file(c, code, &files));
            }
        });
        sim
    }

    fn client(&self, mut c: TcpStream, code: &str) {
        let mut buf = BytesMut::new();
        let mut index = None;
        let send = |s: &mut TcpStream, f: &dyn Fn(&mut BytesMut)| {
            let mut b = BytesMut::new();
            f(&mut b);
            let _ = s.write_all(&b);
        };
        loop {
            let packet = match read(&mut buf, 1 << 20) {
                Ok(p) => p,
                Err(Error::InsufficientBytes(_)) => {
                    let mut b = [0; 4096];
                    match c.read(&mut b) {
                        Ok(n) if n > 0 => buf.extend_from_slice(&b[..n]),
                        _ => return,
                    }
                    continue;
                }
                Err(e) => panic!("bad packet: {e}"),
            };
            match packet {
                Packet::Connect(p) => {
                    let ok = p
                        .login
                        .is_some_and(|l| l.username == "elegoo" && l.password == code);
                    let answer = if ok {
                        ConnectReturnCode::Success
                    } else {
                        ConnectReturnCode::BadUserNamePassword
                    };
                    send(&mut c, &|b| {
                        ConnAck::new(answer, false).write(b).ok();
                    });
                    if !ok {
                        return;
                    }
                    let mut st = self.state.lock().unwrap();
                    st.clients.push(Peer {
                        stream: c.try_clone().unwrap(),
                        topics: vec![],
                    });
                    index = Some(st.clients.len() - 1);
                }
                Packet::Subscribe(s) => {
                    let codes =
                        vec![SubscribeReasonCode::Success(QoS::AtMostOnce); s.filters.len()];
                    let mut st = self.state.lock().unwrap();
                    st.clients[index.unwrap()]
                        .topics
                        .extend(s.filters.into_iter().map(|f| f.path));
                    send(&mut c, &|b| {
                        SubAck::new(s.pkid, codes.clone()).write(b).ok();
                    });
                }
                Packet::PingReq => send(&mut c, &|b| {
                    PingResp.write(b).ok();
                }),
                Packet::Disconnect => {
                    self.state.lock().unwrap().clean_goodbyes += 1;
                    return;
                }
                Packet::Publish(p) => {
                    self.request(&p.topic, &serde_json::from_slice(&p.payload).unwrap())
                }
                _ => {}
            }
        }
    }

    fn request(&self, topic: &str, v: &Value) {
        let mut st = self.state.lock().unwrap();
        if topic == format!("elegoo/{SERIAL}/api_register") {
            let name = v["client_id"].as_str().unwrap().to_string();
            let held = st.holds.filter(|_| st.names.contains(&name));
            if held == Some(false) {
                st.deaf.push(name.clone());
            }
            if !st.names.contains(&name) {
                st.names.push(name.clone());
            }
            let full = st.room.is_some_and(|n| st.names.iter().position(|x| *x == name).unwrap() >= n);
            let error = st.refuse.pop().unwrap_or(if full { "too many clients" } else if held.is_some() { "already registered" } else { "ok" });
            st.registrations += usize::from(error == "ok");
            let to = format!(
                "elegoo/{SERIAL}/{}/register_response",
                v["request_id"].as_str().unwrap()
            );
            return publish(
                &mut st,
                &to,
                &json!({"client_id": v["client_id"], "error": error}),
            );
        }
        if st.deaf.iter().any(|n| topic.contains(&format!("/{n}/"))) {
            return;
        }
        let to = topic.replace("api_request", "api_response");
        if v["type"] == "PING" {
            return publish(&mut st, &to, &json!({"type": "PONG"}));
        }
        let method = v["method"].as_u64().unwrap();
        st.methods.push(method);
        let result = match method {
            1001 => {
                json!({"error_code": 0, "hostname": "Workshop", "sn": SERIAL, "mac": "AA:BB:CC:DD:EE:FF",
                "ip": "10.1.2.3", "software_version": {"ota_version": "02.01.01.13"},
                "camera_connected": true, "max_video_connections": 1, "video_connections": st.watching})
            }
            1002 => st.status.clone(),
            1036 => json!({"error_code": 0, "history_task_list": st.history}),
            1046 => {
                let name = v["params"]["filename"].as_str().unwrap_or("");
                json!({"error_code": 0, "filename": name, "size": st.stored.get(name).map(Vec::len), "total_filament_used": st.grams.get(name)})
            }
            1020 => {
                let p = &v["params"];
                let name = p["filename"].as_str().unwrap();
                let error = std::mem::take(&mut st.start_error);
                let known = st.stored.contains_key(name);
                if error == 0 && known {
                    st.starts.push(p.clone());
                }
                json!({"error_code": if known { error } else { 1021 }})
            }
            1029 => {
                let on = v["params"]["power"].as_i64().unwrap();
                let error = std::mem::take(&mut st.light_error);
                if error == 0 {
                    buddy_recorder::protocol::merge(&mut st.status, &json!({"led": {"status": on}}));
                }
                json!({"error_code": error})
            }
            1026..=1028 | 1030 => {
                let p = v["params"].clone();
                let error = std::mem::take(&mut st.order_error);
                if error == 0 {
                    let change = match method {
                        1026 => json!({"tool_head": {"homed_axes": "xyz"}, "gcode_move": {"x": 128.0, "y": 128.0, "z": 10.0}}),
                        1027 => {
                            let k = p["axes"].as_str().unwrap();
                            json!({"gcode_move": {k: st.status["gcode_move"][k].as_f64().unwrap() + p["distance"].as_f64().unwrap()}})
                        }
                        1028 => p.as_object().unwrap().iter().map(|(k, t)| (k.clone(), json!({"target": t}))).collect::<serde_json::Map<_, _>>().into(),
                        _ => json!({"fans": p.as_object().unwrap().iter().map(|(k, s)| (k.clone(), json!({"speed": s}))).collect::<serde_json::Map<_, _>>()}),
                    };
                    buddy_recorder::protocol::merge(&mut st.status, &change);
                    st.orders.push((method, p));
                }
                json!({"error_code": error})
            }
            1048 => json!({"error_code": 0, "total_bytes": 8e9, "free_bytes": 5.5e9, "used_bytes": 2.5e9}),
            1042 => {
                st.video = v["params"]["enable"].as_bool().unwrap();
                let on = st.video;
                st.switched.push(on);
                json!({"error_code": 0})
            }
            m => panic!("unexpected method {m}"),
        };
        publish(
            &mut st,
            &to,
            &json!({"id": v["id"], "method": method, "result": result}),
        );
    }

    /// Pictures for one viewer at a time, as long as the camera is on.
    fn film(&self, mut c: TcpStream) {
        const SHOTS: [&[u8]; 4] = [include_bytes!("cam1.jpg"), include_bytes!("cam2.jpg"), include_bytes!("cam3.jpg"), include_bytes!("cam4.jpg")];
        let _ = c.read(&mut [0; 2048]);
        {
            let mut st = self.state.lock().unwrap();
            if !st.video || st.watching > 0 {
                return;
            }
            st.watching += 1;
        }
        let mut go = write!(c, "HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=--frame_boundary\r\n\r\n").is_ok();
        for n in 0.. {
            if !go || !self.state.lock().unwrap().video {
                break;
            }
            let b = SHOTS[n / 5 % 4];
            go = write!(c, "--frame_boundary\r\nContent-Type: image/jpeg\r\nContent-Length: {}\r\n\r\n", b.len()).is_ok() && c.write_all(b).is_ok() && c.write_all(b"\r\n").is_ok();
            std::thread::sleep(Duration::from_millis(33));
        }
        self.state.lock().unwrap().watching -= 1;
    }

    /// The orders so far; the next one gets `error` as its answer.
    #[allow(dead_code)]
    pub fn orders(&self, error: i64) -> Vec<(u64, Value)> {
        let mut st = self.state.lock().unwrap();
        st.order_error = error;
        st.orders.clone()
    }

    #[allow(dead_code)]
    pub fn refuse_light(&self, error: i64) {
        self.state.lock().unwrap().light_error = error;
    }

    /// How often the camera was turned on and off, and how many watch it. `other` lets another program take or leave it.
    #[allow(dead_code)]
    pub fn camera_use(&self, other: Option<bool>) -> (Vec<bool>, usize) {
        let mut st = self.state.lock().unwrap();
        match other {
            Some(true) => (st.video, st.watching) = (true, st.watching + 1),
            Some(false) => st.watching -= 1,
            None => {}
        }
        (st.switched.clone(), st.watching)
    }

    /// Takes parts of a file as long as the connection stays open.
    fn take_file(&self, mut c: TcpStream, code: &str, mut got: Vec<u8>) {
        loop {
            let mut b = vec![0; 1 << 16];
            let end = loop {
                if let Some(i) = got.windows(4).position(|w| w == b"\r\n\r\n") {
                    break i + 4;
                }
                match c.read(&mut b) {
                    Ok(n) if n > 0 => got.extend_from_slice(&b[..n]),
                    _ => return,
                }
            };
            let head = String::from_utf8(got[..end].to_vec()).unwrap();
            let get = |k: &str| head.lines().find_map(|l| l.strip_prefix(k)?.strip_prefix(": ")).unwrap().to_string();
            assert!(head.starts_with("PUT /upload HTTP/1.1\r\n"), "{head}");
            let length: usize = get("Content-Length").parse().unwrap();
            while got.len() < end + length {
                match c.read(&mut b) {
                    Ok(n) if n > 0 => got.extend_from_slice(&b[..n]),
                    _ => return,
                }
            }
            let rest = got.split_off(end + length);
            let body = got[end..].to_vec();
            got = rest;
            let range = get("Content-Range");
            let (range, total) = range.strip_prefix("bytes ").unwrap().split_once('/').unwrap();
            let (from, to) = range.split_once('-').unwrap();
            let (from, to, total): (usize, usize, usize) = (from.parse().unwrap(), to.parse().unwrap(), total.parse().unwrap());
            assert!(length <= 1 << 20 && to + 1 - from == length);
            let slow = self.state.lock().unwrap().slow;
            std::thread::sleep(slow);
            let mut st = self.state.lock().unwrap();
            let name = get("X-File-Name");
            if from == 0 {
                st.arriving.insert(name.clone(), Vec::new());
            }
            let file = st.arriving.entry(name.clone()).or_default();
            let mut error = 0;
            if get("X-Token") != code {
                error = 1000;
            } else if file.len() != from {
                error = 9000;
            } else {
                file.extend(body);
                if to + 1 == total {
                    let all = st.arriving.remove(&name).unwrap();
                    if format!("{:x}", md5::compute(&all)) != get("X-File-MD5") {
                        error = 9004;
                    } else {
                        if let Some(g) = String::from_utf8_lossy(&all).rsplit("filament used [g] = ").next().and_then(|g| g.lines().next()?.parse().ok()) {
                            st.grams.insert(name.clone(), g);
                        }
                        st.stored.insert(name, all);
                    }
                }
            }
            if st.upload_error != 0 {
                error = st.upload_error;
            }
            drop(st);
            let answer = json!({"error_code": error, "offset": to}).to_string();
            let _ = write!(c, "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: keep-alive\r\n\r\n{answer}", answer.len());
        }
    }

    fn serve_file(&self, mut c: TcpStream, code: &str, files: &HashMap<String, String>) {
        let mut b = [0; 4096];
        let n = c.read(&mut b).unwrap_or(0);
        if b.starts_with(b"PUT") {
            return self.take_file(c, code, b[..n].to_vec());
        }
        let head = String::from_utf8_lossy(&b[..n]).to_string();
        let name = head
            .split("file_name=")
            .nth(1)
            .and_then(|s| s.split(' ').next())
            .unwrap_or("")
            .replace("%20", " ");
        let idle = self.state.lock().unwrap().status["machine_status"]["status"] == 1;
        let sent = self.state.lock().unwrap().stored.get(&name).map(|b| String::from_utf8_lossy(b).into_owned());
        match sent.as_ref().or(files.get(&name)) {
            Some(body) if idle && head.contains(&format!("X-Token={code}&")) => {
                let _ = write!(
                    c,
                    "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nTransfer-Encoding: chunked\r\n\r\n",
                    body.len()
                );
                for part in body.as_bytes().chunks(1000) {
                    let _ = write!(c, "{:x}\r\n", part.len());
                    let _ = c.write_all(part);
                    let _ = write!(c, "\r\n");
                }
                let _ = write!(c, "0\r\n\r\n");
            }
            // The real printer says nothing at all here.
            _ => std::thread::sleep(Duration::from_secs(20)),
        }
    }

    /// Changes the printer's state and tells every listener, as the printer does.
    pub fn push(&self, change: Value) {
        let mut st = self.state.lock().unwrap();
        buddy_recorder::protocol::merge(&mut st.status, &change);
        st.event += 1;
        let m = json!({"id": st.event, "method": 6000, "result": change});
        publish(&mut st, &format!("elegoo/{SERIAL}/api_status"), &m);
    }

    /// Changes the state without telling anyone, like a lost message.
    pub fn change_silently(&self, change: Value) {
        let mut st = self.state.lock().unwrap();
        buddy_recorder::protocol::merge(&mut st.status, &change);
        st.event += 1;
    }

    pub fn drop_connections(&self) {
        for p in &self.state.lock().unwrap().clients {
            let _ = p.stream.shutdown(Shutdown::Both);
        }
    }

    /// What was sent and started, and faults to come.
    #[allow(dead_code)]
    pub fn sent<T>(&self, f: impl FnOnce(&mut HashMap<String, Vec<u8>>, &mut Vec<Value>, &mut [i64; 2], &mut Duration) -> T) -> T {
        let st = &mut *self.state.lock().unwrap();
        let mut errors = [st.upload_error, st.start_error];
        let r = f(&mut st.stored, &mut st.starts, &mut errors, &mut st.slow);
        [st.upload_error, st.start_error] = errors;
        r
    }

    #[allow(dead_code)]
    pub fn room_for(&self, programs: usize) {
        self.state.lock().unwrap().room = Some(programs);
    }

    /// Keeps the places of programs that have ended, and answers over them or not.
    #[allow(dead_code)]
    pub fn hold_places(&self, answers: bool) {
        self.state.lock().unwrap().holds = Some(answers);
    }

    pub fn refuse_next(&self, why: &'static str) {
        self.state.lock().unwrap().refuse.push(why);
    }

    pub fn add_history(&self, id: &str, status: i64) {
        self.state
            .lock()
            .unwrap()
            .history
            .push(json!({"task_id": id, "task_name": id, "task_status": status}));
    }

    /// A print from before the app knew the printer. Times in seconds.
    pub fn add_past(&self, id: &str, file: &str, begin: i64, end: i64, status: i64) {
        self.state.lock().unwrap().history.push(json!({"task_id": id, "task_name": file, "begin_time": begin, "end_time": end, "task_status": status}));
    }

    pub fn methods(&self) -> Vec<u64> {
        self.state.lock().unwrap().methods.clone()
    }

    pub fn registrations(&self) -> usize {
        self.state.lock().unwrap().registrations
    }

    pub fn clean_goodbyes(&self) -> usize {
        self.state.lock().unwrap().clean_goodbyes
    }

    /// One print of `layers` layers, 100 mm each, that runs out in layer `runout` if given.
    pub fn print(&self, id: &str, file: &str, layers: u64, runout: Option<u64>, step: Duration) {
        let wait = || std::thread::sleep(step);
        self.push(json!({"machine_status": {"status": 2, "sub_status": 1405, "progress": 0},
            "print_status": {"filename": file, "uuid": id, "current_layer": 0, "total_layer": layers, "progress": 0}}));
        wait();
        self.push(json!({"machine_status": {"sub_status": 2075}}));
        for n in 1..=layers {
            self.push(json!({"print_status": {"current_layer": n, "progress": n * 100 / layers, "filament_used": n as f64 * 100.0},
                "gcode_move_inf": {"e": n as f64 * 100.0}, "extruder": {"temperature": 220.0}}));
            wait();
            if runout == Some(n) {
                self.push(json!({"extruder": {"filament_detected": 0}}));
                self.push(
                    json!({"machine_status": {"sub_status": 2502, "exception_status": [109]}}),
                );
                wait();
                self.push(json!({"machine_status": {"status": 3, "sub_status": 1133}}));
                wait();
                self.push(json!({"extruder": {"filament_detected": 1}, "machine_status": {"sub_status": 1136, "exception_status": []}}));
                wait();
                self.push(json!({"machine_status": {"status": 2, "sub_status": 2075}}));
            }
        }
        self.add_history(id, 1);
        self.push(json!({"machine_status": {"status": 1, "sub_status": 0, "progress": 0},
            "print_status": {"filename": "", "uuid": "", "current_layer": 0, "progress": 0, "filament_used": 0.0}}));
    }
}

fn publish(st: &mut State, topic: &str, v: &Value) {
    let mut b = BytesMut::new();
    Publish::new(topic, QoS::AtMostOnce, v.to_string())
        .write(&mut b)
        .unwrap();
    for p in &mut st.clients {
        if p.topics.iter().any(|t| t == topic) {
            let _ = p.stream.write_all(&b);
        }
    }
}

/// A file whose layers feed 100 mm each.
pub fn gcode(layers: usize) -> String {
    let mut s = String::from("; filament_density: 1.24\n; filament_diameter: 1.75\nM83\n");
    for n in 1..=layers {
        s += &format!("SET_PRINT_STATS_INFO CURRENT_LAYER={n}\n");
        s += &"G1 X10 Y10 E10\n".repeat(10);
    }
    let mm = layers as f64 * 100.0;
    s + &format!(
        "; filament used [mm] = {mm}\n; filament used [g] = {:.2}\n",
        mm * 2.983 / 1000.0
    )
}
