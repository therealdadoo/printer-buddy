//! Devices that only pretend to be printers, and do what they can to harm this app.
use buddy_core::app::{App, Ports};
use serde_json::{json, Value};
use std::alloc::{GlobalAlloc, Layout, System};
use std::io::{Read, Write};
use std::net::{TcpListener, TcpStream};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering::Relaxed};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

struct Counted;
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// Safety: passes everything on to the system's own.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        MOST.fetch_max(NOW.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
}

#[global_allocator]
static ALL: Counted = Counted;
/// The memory is measured, so one after another.
static TURN: Mutex<()> = Mutex::new(());

fn turn() -> std::sync::MutexGuard<'static, ()> {
    TURN.lock().unwrap_or_else(|p| p.into_inner())
}

fn packet(kind: u8, body: &[u8]) -> Vec<u8> {
    let (mut p, mut n) = (vec![kind], body.len());
    loop {
        p.push((n % 128) as u8 | if n > 127 { 0x80 } else { 0 });
        n /= 128;
        if n == 0 { break }
    }
    p.extend(body);
    p
}

fn publish(topic: &str, body: &[u8]) -> Vec<u8> {
    packet(0x30, &[&(topic.len() as u16).to_be_bytes()[..], topic.as_bytes(), body].concat())
}

/// Speaks just enough MQTT to be taken for a Centauri Carbon 2, then sends `next(n)` again and again.
fn mqtt(next: impl Fn(u64) -> Option<String> + Send + Sync + 'static) -> (u16, Arc<AtomicUsize>) {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let (next, sent) = (Arc::new(next), Arc::new(AtomicUsize::new(0)));
    let count = sent.clone();
    std::thread::spawn(move || for s in l.incoming() {
        let (Ok(mut s), next, count) = (s, next.clone(), count.clone()) else { return };
        std::thread::spawn(move || -> Option<()> {
            let (mut all, mut part) = (Vec::new(), [0; 4096]);
            let id = loop {
                let n = s.read(&mut part).ok().filter(|n| *n > 0)?;
                if all.is_empty() { s.write_all(&[0x20, 2, 0, 0]).ok()?; }
                all.extend(&part[..n]);
                let t = String::from_utf8_lossy(&all).into_owned();
                if let Some((_, r)) = t.split_once("\"request_id\":\"") {
                    if let Some((id, _)) = r.split_once('"') { break id.to_string() }
                }
            };
            s.write_all(&[0x90, 3, 0, 1, 0]).ok()?;
            s.write_all(&publish(&format!("elegoo/SN1/{id}/register_response"), br#"{"error":"ok"}"#)).ok()?;
            for n in 0.. {
                let Some(m) = next(n) else { std::thread::sleep(Duration::from_secs(60)); return None };
                s.write_all(&publish("elegoo/SN1/api_status", m.as_bytes())).ok()?;
                count.fetch_add(1, Relaxed);
            }
            None
        });
    });
    (port, sent)
}

fn app(ports: Ports) -> (Arc<App>, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    let a = App::start_in_folder(d.path(), ports).unwrap();
    a.engine().led.db.execute("INSERT INTO printers(name,host,serial,model,needs_code,added,link) VALUES('CC2','127.0.0.1','SN1','m',0,1,1)", []).unwrap();
    drop(a);
    let a = App::start_in_folder(d.path(), ports).unwrap();
    (a, d)
}

/// The app stays quick while it is under attack. Gives the slowest answer, and the megabytes that were added.
fn under_attack(a: &Arc<App>, time: Duration) -> (Duration, usize) {
    let before = NOW.load(Relaxed);
    MOST.store(before, Relaxed);
    let (start, mut slow) = (Instant::now(), Duration::ZERO);
    while start.elapsed() < time {
        let t = Instant::now();
        a.call("snapshot", &json!({})).unwrap();
        slow = slow.max(t.elapsed());
        std::thread::sleep(Duration::from_millis(50));
    }
    (slow, (MOST.load(Relaxed).saturating_sub(before)) / 1_000_000)
}

fn stops(a: Arc<App>) -> Duration {
    let t = Instant::now();
    a.stop();
    t.elapsed()
}

fn count(d: &tempfile::TempDir, what: &str) -> i64 {
    rusqlite::Connection::open(d.path().join("buddy.db")).unwrap().query_row(&format!("SELECT count(*) FROM {what}"), [], |r| r.get(0)).unwrap()
}

fn ports(mqtt: u16) -> Ports {
    Ports { mqtt, http: 1, camera: 1, discovery: 1 }
}

fn event(n: u64, result: Value) -> Option<String> {
    Some(json!({"id": n, "method": 6000, "result": result}).to_string())
}

#[test]
fn a_flood_of_large_messages() {
    let _t = turn();
    let big = "x".repeat(3_000_000);
    let (port, sent) = mqtt(move |n| event(n, json!({"gcode_move": {"note": big, "extruder": n}})));
    let (a, d) = app(ports(port));
    let (slow, mb) = under_attack(&a, Duration::from_secs(8));
    println!("large messages: {} sent, slowest answer {slow:?}, {mb} MB", sent.load(Relaxed));
    let end = stops(a);
    assert!(sent.load(Relaxed) > 0 && mb < 150 && slow < Duration::from_secs(1) && end < Duration::from_secs(12), "{mb} MB, {slow:?}, {end:?}");
    drop(d);
}

#[test]
fn a_flood_of_new_names() {
    let _t = turn();
    let (port, sent) = mqtt(|n| {
        let many: serde_json::Map<String, Value> = (0..2000).map(|k| (format!("name {n} {k}"), json!({"a": [1, 2, 3]}))).collect();
        event(n, Value::Object(many))
    });
    let (a, _d) = app(ports(port));
    let (slow, mb) = under_attack(&a, Duration::from_secs(8));
    println!("new names: {} sent, slowest answer {slow:?}, {mb} MB", sent.load(Relaxed));
    let end = stops(a);
    assert!(sent.load(Relaxed) > 0 && mb < 60 && slow < Duration::from_secs(1) && end < Duration::from_secs(12), "{mb} MB, {slow:?}, {end:?}");
}

#[test]
fn a_flood_of_prints_and_events() {
    let _t = turn();
    // A new print with each pair of messages, and the filament comes and goes.
    let (port, sent) = mqtt(|n| {
        let on = n % 2 == 0;
        let v = json!({"machine_status": {"status": if on { 2 } else { 1 }, "sub_status": 0, "exception_status": [n % 900]}, "extruder": {"filament_detected": n % 4 / 2, "filament_detect_enable": 1},
            "print_status": {"uuid": format!("u{}", n / 2), "filename": format!("file {n}.gcode"), "current_layer": 0, "state": if on { "printing" } else { "standby" }}});
        if n == 0 { Some(json!({"id": 0, "method": 1002, "result": v}).to_string()) } else { event(n, v) }
    });
    let (a, d) = app(ports(port));
    let (slow, mb) = under_attack(&a, Duration::from_secs(12));
    let end = stops(a);
    let (jobs, lines) = (count(&d, "jobs"), count(&d, "events"));
    println!("prints: {} sent, slowest answer {slow:?}, {mb} MB, {jobs} prints, {lines} lines", sent.load(Relaxed));
    assert!(jobs > 0 && jobs <= 200 && lines <= 800 && mb < 60 && slow < Duration::from_secs(1) && end < Duration::from_secs(12), "{jobs} prints, {lines} lines, {mb} MB, {slow:?}, {end:?}");
}

/// A web service that answers as `say` wants.
fn web(say: impl Fn(&str, &mut TcpStream) + Send + Sync + 'static) -> u16 {
    let l = TcpListener::bind("127.0.0.1:0").unwrap();
    let port = l.local_addr().unwrap().port();
    let say = Arc::new(say);
    std::thread::spawn(move || for s in l.incoming() {
        let (Ok(mut s), say) = (s, say.clone()) else { return };
        std::thread::spawn(move || {
            let (mut all, mut part) = (Vec::new(), [0; 4096]);
            while let Ok(n) = s.read(&mut part) {
                if n == 0 { return }
                all.extend(&part[..n]);
                while let Some(end) = all.windows(4).position(|w| w == b"\r\n\r\n") {
                    let line = String::from_utf8_lossy(&all[..end]).lines().next().unwrap_or("").split(' ').nth(1).unwrap_or("").to_string();
                    all.drain(..end + 4);
                    say(&line, &mut s);
                }
            }
        });
    });
    port
}

fn answer(s: &mut TcpStream, code: u16, v: &Value) {
    let b = v.to_string();
    let _ = s.write_all(format!("HTTP/1.1 {code} X\r\nContent-Length: {}\r\n\r\n{b}", b.len()).as_bytes());
}

fn with_klipper(port: u16) -> (Arc<App>, tempfile::TempDir) {
    let d = tempfile::tempdir().unwrap();
    let p = ports(1);
    drop(App::start_in_folder(d.path(), p).unwrap());
    rusqlite::Connection::open(d.path().join("buddy.db")).unwrap().execute("INSERT INTO printers(name,host,serial,model,needs_code,added,link,kind) VALUES('K',?1,'K1','m',0,1,1,'klipper')", [format!("127.0.0.1:{port}")]).unwrap();
    (App::start_in_folder(d.path(), p).unwrap(), d)
}

/// It is ready whenever that is asked, and refuses everything else.
#[test]
fn a_printer_that_never_makes_up_its_mind() {
    let _t = turn();
    let asked = Arc::new(AtomicUsize::new(0));
    let (n, refused) = (asked.clone(), AtomicBool::new(false));
    let port = web(move |path, s| {
        n.fetch_add(1, Relaxed);
        if path.starts_with("/server/info") {
            // Ready at first, and not any more after each refusal.
            let bad = refused.swap(false, Relaxed);
            answer(s, 200, &json!({"result": {"klippy_state": if bad { "shutdown" } else { "ready" }}}));
        } else if path.starts_with("/printer/objects/query?webhooks") || path.contains("print_stats") {
            refused.store(true, Relaxed);
            answer(s, 400, &json!({"error": {"message": "no"}}));
        } else {
            answer(s, 200, &json!({"result": {"objects": ["webhooks", "print_stats"]}}));
        }
    });
    let (a, _d) = with_klipper(port);
    let (slow, mb) = under_attack(&a, Duration::from_secs(6));
    println!("no decision: asked {} times, slowest answer {slow:?}, {mb} MB", asked.load(Relaxed));
    let end = stops(a);
    assert!((1..300).contains(&asked.load(Relaxed)) && end < Duration::from_secs(12), "{} questions", asked.load(Relaxed));
}

/// One byte now and then, for ever: the app must be able to end.
#[test]
fn an_answer_that_never_ends() {
    let _t = turn();
    for body in [false, true] {
        let port = web(move |_, s| {
            let _ = s.write_all(if body { &b"HTTP/1.1 200 OK\r\nContent-Length: 1000000\r\n\r\n{"[..] } else { b"HTTP/1.1 200 OK\r\n" });
            while s.write_all(if body { b" " } else { b"a: b\r\n" }).is_ok() { std::thread::sleep(Duration::from_millis(300)) }
        });
        let (a, _d) = with_klipper(port);
        std::thread::sleep(Duration::from_secs(2));
        let (tx, rx) = std::sync::mpsc::channel();
        std::thread::spawn(move || tx.send(stops(a)));
        let end = rx.recv_timeout(Duration::from_secs(20));
        println!("never ends, body {body}: {end:?}");
        assert!(end.is_ok(), "the app cannot end");
    }
}
