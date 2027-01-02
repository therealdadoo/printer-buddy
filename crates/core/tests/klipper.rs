//! The whole core against a simulated Klipper printer, used the way the window uses it.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/klipper.rs"]
mod klipper;

use buddy_core::app::{App, Ports};
use klipper::{sliced, Klipper};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_millis(400);
/// Grams of 100 mm.
const G: f64 = 0.298_257;

fn setup() -> (Klipper, Arc<App>, tempfile::TempDir) {
    let k = Klipper::start("127.0.0.1");
    let dir = tempfile::tempdir().unwrap();
    // No Centauri Carbon 2 is there.
    let app = App::start_in_folder(dir.path(), Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap();
    (k, app, dir)
}

fn add(app: &Arc<App>, k: &Klipper) -> Value {
    let p = app.call("add_printer", &json!({"address": k.address(), "code": "", "name": "Voron"})).unwrap();
    wait(app, "a connection", |v| v["printers"][0]["state"] == "ready");
    app.call("add_spool", &json!({"name": "Orange", "material": "PLA", "color": "#ff8800", "left": "new", "printer": p})).unwrap();
    p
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

fn left(v: &Value) -> f64 {
    v["spools"][0]["balance"]["left"].as_f64().unwrap()
}

#[test]
fn the_printers_own_count_with_its_flow_is_what_leaves_the_spool() {
    let (k, app, dir) = setup();
    k.store("part.gcode", sliced(10).into());
    let p = add(&app, &k);
    let v = app.call("snapshot", &json!({})).unwrap();
    let one = &v["printers"][0];
    assert_eq!((&one["kind"], &one["filament"], &one["chamber"], &one["light"], &one["fans"]), (&json!("klipper"), &json!(true), &json!(24.0), &json!(false), &json!([0.0, null, null])));
    let k2 = k.clone();
    let printing = std::thread::spawn(move || k2.print("000001", "part.gcode", 10, 0.9, STEP));
    let v = wait(&app, "layer 3", |v| v["printers"][0]["job"]["layer"].as_i64() >= Some(3));
    let job = &v["printers"][0]["job"];
    assert_eq!((&job["layers"], &v["printers"][0]["state"]), (&json!(10), &json!("printing")));
    assert!((job["used"].as_f64().unwrap() / G - job["layer"].as_f64().unwrap()).abs() < 0.05, "{job}");
    printing.join().unwrap();
    // Five layers in full, and five with 90 %. It asks once a second, so two steps may count with the other flow.
    let v = wait(&app, "the end", |v| v["printers"][0]["job"].is_null() && left(v) < 1000.0);
    let used = (1000.0 - left(&v)) / G;
    assert!((9.2..=9.8).contains(&used), "{used}");
    assert_eq!(v["printers"][0]["last"]["result"], "completed");
    // Nothing but questions.
    assert!(k.orders().is_empty(), "{:?}", k.orders());
    app.call("remove_printer", &json!({"printer": p})).unwrap();
    app.stop();
    drop(dir);
}

#[test]
fn a_print_that_ended_while_the_app_was_closed_is_added_from_the_history() {
    let (k, app, dir) = setup();
    k.store("part.gcode", sliced(10).into());
    k.past("000001", "part.gcode", 1000.0, Some(2000.0), "completed", 1000.0);
    add(&app, &k);
    let k2 = k.clone();
    let printing = std::thread::spawn(move || k2.print("000002", "part.gcode", 10, 1.0, Duration::from_millis(300)));
    wait(&app, "layer 2", |v| v["printers"][0]["job"]["layer"].as_i64() >= Some(2));
    app.stop();
    drop(app);
    printing.join().unwrap();
    let app = App::start_in_folder(dir.path(), Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap();
    let v = wait(&app, "the missed end", |v| v["printers"][0]["state"] == "ready" && v["printers"][0]["job"].is_null() && left(v) < 1000.0);
    assert!(((1000.0 - left(&v)) / G - 10.0).abs() < 0.01, "{}", left(&v));
    // The print from before the spool was added belongs to the history only.
    let h = wait_history(&app);
    assert_eq!(h["prints"].as_array().unwrap().len(), 2, "{h}");
    let r = app.call("care", &json!({"printer": 1})).unwrap()["printed"]["record"].take();
    assert_eq!(r, json!({"secs": 864_000.0, "prints": 2, "whole": true, "full": false, "from": null}), "Moonraker's own total");
    app.stop();
}

fn wait_history(app: &Arc<App>) -> Value {
    std::thread::sleep(Duration::from_millis(500));
    app.call("history", &json!({"printer": 1})).unwrap()
}

#[test]
fn a_key_is_asked_for_and_kept_secret() {
    let (k, app, dir) = setup();
    k.ask_for_key("0123secretkey");
    let add = |code: &str| app.call("add_printer", &json!({"address": k.address(), "code": code, "name": "Voron"}));
    assert!(add("").unwrap_err().contains("API key"));
    assert!(add("wrong").unwrap_err().contains("API key"));
    add("0123secretkey").unwrap();
    wait(&app, "a connection", |v| v["printers"][0]["state"] == "ready");
    assert!(add("0123secretkey").unwrap_err().contains("already"));
    k.ask_for_key("another");
    app.call("edit_printer", &json!({"printer": 1, "link": false})).unwrap();
    app.call("edit_printer", &json!({"printer": 1, "link": true})).unwrap();
    let v = wait(&app, "a refusal", |v| v["printers"][0]["state"] == "wrong access code");
    assert!(v["printers"][0]["note"].as_str().unwrap().contains("API key"), "{}", v["printers"][0]["note"]);
    app.stop();
    for d in [dir.path().to_path_buf(), dir.path().join("logs")] {
        for f in std::fs::read_dir(d).unwrap().flatten().filter(|f| f.path().is_file() && f.file_name() != "codes.json") {
            assert!(!String::from_utf8_lossy(&std::fs::read(f.path()).unwrap()).contains("0123secretkey"), "{:?}", f.path());
        }
    }
}

#[test]
fn a_file_is_checked_sent_and_started() {
    let (k, app, dir) = setup();
    add(&app, &k);
    let prints = dir.path().join("prints");
    std::fs::create_dir(&prints).unwrap();
    let path = prints.join("part one.gcode");
    std::fs::write(&path, sliced(10)).unwrap();
    std::fs::File::options().write(true).open(&path).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(60)).unwrap();
    app.call("add_folder", &json!({"path": prints})).unwrap();
    let ask = json!({"printer": 1, "path": path, "plate": ""});
    let start = Instant::now();
    let c = loop {
        match app.call("print_check", &ask) {
            Ok(c) => break c,
            Err(e) => assert!(start.elapsed() < Duration::from_secs(10), "{e}"),
        }
        std::thread::sleep(Duration::from_millis(50));
    };
    assert_eq!(c["problems"], json!([]));
    assert!(c["warnings"].to_string().contains("sliced for Voron 2.4 300. Make sure"), "{c}");
    let mut go = ask.clone();
    (go["ticket"], go["clear"]) = (c["ticket"].clone(), json!(true));
    app.call("print", &go).unwrap();
    let start = Instant::now();
    while k.orders().is_empty() {
        assert!(start.elapsed() < Duration::from_secs(20));
        std::thread::sleep(Duration::from_millis(30));
    }
    let orders = k.orders();
    let name = orders[0].strip_prefix("/printer/print/start filename=").unwrap_or_else(|| panic!("{orders:?}"));
    assert_eq!(k.file(name).unwrap(), sliced(10).into_bytes());
    // What does not fit this printer is refused.
    for (from, to, why) in [("nozzle_diameter = 0.4", "nozzle_diameter = 0.6", "0.6 mm nozzle"), ("nozzle_temperature = 215", "nozzle_temperature = 300", "more heat")] {
        let other = prints.join(format!("{}.gcode", why.replace(' ', "_")));
        std::fs::write(&other, sliced(10).replace(from, to).replace("initial_layer = 220", if why == "more heat" { "initial_layer = 300" } else { "initial_layer = 220" })).unwrap();
        let start = Instant::now();
        loop {
            if let Ok(c) = app.call("print_check", &json!({"printer": 1, "path": other, "plate": ""})) {
                assert!(c["problems"].to_string().contains(why), "{c}");
                break;
            }
            assert!(start.elapsed() < Duration::from_secs(20));
            std::thread::sleep(Duration::from_millis(100));
        }
    }
    app.stop();
}

#[test]
fn controls_stay_within_the_printers_own_limits() {
    let (k, app, _dir) = setup();
    add(&app, &k);
    let order = |o: Value| { let mut o = o; o["printer"] = json!(1); app.call("order", &o) };
    app.call("light", &json!({"printer": 1, "on": true})).unwrap();
    wait(&app, "the light", |v| v["printers"][0]["light"] == true);
    assert!(order(json!({"order": "move", "axis": "x", "by": 10})).is_err(), "not homed");
    order(json!({"order": "home"})).unwrap();
    order(json!({"order": "move", "axis": "x", "by": 10})).unwrap();
    assert!(order(json!({"order": "heat", "nozzle": 290, "bed": 50})).unwrap_err().contains("280"));
    order(json!({"order": "heat", "nozzle": 270, "bed": 50})).unwrap();
    assert!(order(json!({"order": "fan", "fan": "aux_fan", "part": 50})).is_err(), "it has none");
    k.refuse("{'error': 'WebRequestError', 'message': 'Fan is stuck'}");
    assert!(order(json!({"order": "fan", "fan": "fan", "part": 50})).unwrap_err().contains("Fan is stuck"));
    let all = k.orders().join("\n");
    assert!(all.contains("SET_PIN PIN=caselight VALUE=1") && all.contains("G28") && all.contains("G1 X10.000") && all.contains("TARGET=270") && !all.contains("290"), "{all}");
    app.stop();
}

#[test]
fn a_fault_of_klipper_is_shown_in_its_own_words() {
    let (k, app, _dir) = setup();
    add(&app, &k);
    k.down(Some(("shutdown", "Heater extruder not heating at expected rate\nOnce the underlying issue is corrected, use the")));
    let v = wait(&app, "the fault", |v| v["printers"][0]["state"] == "fault");
    assert_eq!(v["printers"][0]["fault"], "Heater extruder not heating at expected rate");
    assert!(app.call("order", &json!({"printer": 1, "order": "home"})).is_err());
    k.down(None);
    wait(&app, "its end", |v| v["printers"][0]["state"] == "ready" && v["printers"][0]["fault"].is_null());
    app.stop();
}
