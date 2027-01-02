//! The whole core against simulated printers of Bambu Lab, used the way the window uses it.
#[allow(dead_code, deprecated)]
#[path = "../../recorder/tests/sim/bambu.rs"]
mod bambu;

use bambu::{project, sliced, Bambu, CODE};
use buddy_core::app::{App, Ports};
use rustls::HandshakeKind;
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Grams of 10 mm.
const G: f64 = 0.029_825_7;

fn open(dir: &std::path::Path) -> Arc<App> {
    App::start_in_folder(dir, Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap()
}

fn add(app: &Arc<App>, p: &Bambu) -> Value {
    let id = app.call("add_printer", &json!({"address": p.address(), "code": CODE})).unwrap();
    wait(app, "a connection", |v| v["printers"][0]["state"] == "ready");
    app.call("add_spool", &json!({"name": "Orange", "material": "PLA", "color": "#ff8800", "left": "new", "printer": id})).unwrap();
    id
}

#[track_caller]
fn wait(app: &Arc<App>, what: &str, f: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let v = app.call("snapshot", &json!({})).unwrap();
        if f(&v) {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "still waiting for {what}: {v:#}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

/// In units of 10 mm.
fn used(v: &Value) -> f64 {
    (1000.0 - v["spools"][0]["balance"]["left"].as_f64().unwrap()) / G
}

#[test]
fn a_print_is_counted_from_the_printers_own_file_also_after_a_restart() {
    let p = Bambu::start("127.0.0.2", "03900SAMPLE0001");
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path());
    let with = |code: &str| app.call("add_printer", &json!({"address": p.address(), "code": code})).unwrap_err();
    assert!(with("").contains("Enter the access code") && with("87654321").contains("refused this access code"));
    let id = add(&app, &p);
    let v = wait(&app, "the versions", |v| v["printers"][0]["firmware"] != "");
    let one = &v["printers"][0];
    assert_eq!((&one["kind"], &one["model"], &one["firmware"], &one["light"], &one["camera"], &one["chamber"], &one["obeys"]), (&json!("bambu"), &json!("Bambu Lab A1"), &json!("01.04.00.00"), &json!(true), &json!(true), &Value::Null, &json!(false)));
    let start = Instant::now();
    let shot = loop {
        let b = app.film(id.as_i64().unwrap(), 0).unwrap();
        if b[4] == 1 {
            break b;
        }
        assert!(start.elapsed() < Duration::from_secs(10), "{:?}", String::from_utf8_lossy(&b[5..]));
    };
    assert!(shot[5..].starts_with(b"\xFF\xD8"));

    p.store("/cache/Vase.gcode.3mf", project(2, &sliced(20, "")));
    p.begin("Vase", 20, 2);
    p.at(4, 17);
    // The layer and the percent agree: 30 to 40 mm into the fourth layer.
    let v = wait(&app, "layer 4", |v| used(v) > 34.0);
    assert!((used(&v) - 35.0).abs() < 1.1, "{}", used(&v));
    let job = &v["printers"][0]["job"];
    assert_eq!((&job["file"], &job["layers"], &job["material"], &job["layer"]), (&json!("Vase"), &json!(20), &json!("PLA"), &json!(4)));
    // Files come over a connection that goes on with the first one, as these printers demand.
    assert_eq!(p.kinds(), [Some(HandshakeKind::Resumed)]);
    p.push(json!({"gcode_state": "PAUSE", "print_error": 0x0300_8004}));
    let v = wait(&app, "the pause", |v| v["printers"][0]["state"] == "paused" && !v["printers"][0]["fault"].is_null());
    assert!(v["printers"][0]["fault"].as_str().unwrap().contains("0300-8004"));
    p.push(json!({"gcode_state": "RUNNING", "print_error": 0}));
    wait(&app, "going on", |v| v["printers"][0]["state"] == "printing" && v["printers"][0]["fault"].is_null());
    app.stop();
    drop(app);

    p.at(12, 57);
    let app = open(dir.path());
    let v = wait(&app, "layer 12", |v| used(v) > 114.0);
    assert!((used(&v) - 115.0).abs() < 1.1, "{}", used(&v));
    app.stop();
    drop(app);
    // It ends while the app is closed, and the printer still shows how.
    p.at(20, 100);
    p.push(json!({"gcode_state": "FINISH"}));
    let app = open(dir.path());
    let v = wait(&app, "the end", |v| used(v) > 199.0);
    assert!((used(&v) - 200.0).abs() < 0.5 && v["printers"][0]["last"]["result"] == "completed", "{} {v:#}", used(&v));
    assert!(p.orders().iter().all(|o| o == "get_version" || o == "pushall"), "{:?}", p.orders());
    assert!(app.call("order", &json!({"printer": id, "order": "home"})).unwrap_err().contains("only reads"));
    assert!(app.call("light", &json!({"printer": id, "on": false})).is_err());
    app.stop();
}

#[test]
fn without_the_printers_file_the_one_in_the_users_folder_counts() {
    let p = Bambu::start("127.0.0.3", "01P00SAMPLE0002");
    p.close_files();
    let dir = tempfile::tempdir().unwrap();
    let folder = dir.path().join("prints");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("Clip.gcode.3mf"), project(1, &sliced(20, ""))).unwrap();
    std::fs::write(folder.join("Clip.gcode"), sliced(10, "")).unwrap();
    let app = open(dir.path());
    app.call("add_folder", &json!({"path": folder})).unwrap();
    let id = add(&app, &p);
    wait(&app, "the folder", |_| app.call("files", &json!({"printer": id})).unwrap()["files"].as_array().unwrap().iter().filter(|f| f["need"].is_number()).count() == 2);
    let all = app.call("files", &json!({"printer": id})).unwrap()["files"].clone();
    let path = all.as_array().unwrap().iter().find(|f| f["name"] == "Clip.gcode").unwrap();
    let check = app.call("print_check", &json!({"printer": id, "path": path["path"], "plate": path["plate"]})).unwrap();
    assert!(check["problems"].to_string().contains("cannot start prints"), "{check}");
    p.begin("Clip", 20, 1);
    p.at(5, 22);
    let v = wait(&app, "layer 5", |v| used(v) > 44.0);
    assert!((used(&v) - 45.0).abs() < 1.1 && v["printers"][0]["job"]["exact"] == true, "{}", used(&v));
    // The user ends it on the printer: that is no fault.
    p.push(json!({"gcode_state": "FAILED", "print_error": 0x0300_400C}));
    let v = wait(&app, "the stop", |v| v["printers"][0]["job"].is_null());
    assert!((used(&v) - 45.0).abs() < 1.1 && v["printers"][0]["fault"].is_null() && v["printers"][0]["last"]["result"] == "stopped", "{}", used(&v));
    app.stop();
}

#[test]
fn a_device_that_cannot_prove_who_it_is_never_gets_the_code() {
    let dir = tempfile::tempdir().unwrap();
    let app = open(dir.path());
    let fake = Bambu::with("127.0.0.4", "03900SAMPLE0003", true);
    let why = app.call("add_printer", &json!({"address": fake.address(), "code": CODE})).unwrap_err();
    assert!(why.contains("cannot prove"), "{why}");
    // Another real printer at the address that one had.
    let (a, b) = (Bambu::start("127.0.0.5", "03900SAMPLE0004"), Bambu::start("127.0.0.6", "03900SAMPLE0005"));
    let id = add(&app, &a);
    app.call("edit_printer", &json!({"printer": id, "host": b.address()})).unwrap();
    let v = wait(&app, "the refusal", |v| v["printers"][0]["state"] == "not reachable");
    assert!(v["printers"][0]["note"].as_str().unwrap().contains("another printer answers"), "{v:#}");
    assert!(b.orders().is_empty() && fake.orders().is_empty());
    app.stop();
}
