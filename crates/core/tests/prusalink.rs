//! The whole core against a simulated Prusa printer, used the way the window uses it.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/prusalink.rs"]
mod prusalink;

use buddy_core::app::{App, Ports};
use prusalink::{sliced, Prusa, KEY};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

/// Grams of 10 mm.
const G: f64 = 0.029_825_7;

fn setup() -> (Prusa, Arc<App>, tempfile::TempDir) {
    let dir = tempfile::tempdir().unwrap();
    (Prusa::start("127.0.0.1"), open(dir.path()), dir)
}

fn open(dir: &std::path::Path) -> Arc<App> {
    App::start_in_folder(dir, Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap()
}

fn add(app: &Arc<App>, p: &Prusa) -> Value {
    let id = app.call("add_printer", &json!({"address": p.address(), "code": KEY})).unwrap();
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

fn used(v: &Value) -> f64 {
    1000.0 - v["spools"][0]["balance"]["left"].as_f64().unwrap()
}

#[test]
fn whole_percent_become_grams_also_after_a_restart_of_the_app() {
    let (p, app, dir) = setup();
    let at = json!({"address": p.address(), "code": ""});
    assert!(app.call("add_printer", &at).unwrap_err().contains("asks for its password"));
    assert!(app.call("add_printer", &json!({"address": p.address(), "code": "wrong"})).unwrap_err().contains("refused this password"));
    add(&app, &p);
    let one = app.call("snapshot", &json!({})).unwrap()["printers"][0].clone();
    assert_eq!((&one["kind"], &one["name"], &one["firmware"], &one["nozzle"], &one["fans"]), (&json!("prusa"), &json!("prusa-mk4"), &json!("6.4.0+11974"), &json!([0.4, 0.0]), &json!([null, null, null])));
    p.store("a long name.bgcode", buddy_recorder::bgcode::sample("filament used [mm]=1000\nfilament used [g]=2.98\nfilament_density=1.24\nfilament_type=PLA\n", &sliced(10.0)));
    p.begin("a long name.bgcode");
    p.print(0, 40, Duration::from_millis(100), 10.0);
    let v = wait(&app, "percent 40", |v| v["printers"][0]["job"]["progress"] == 40.0 && used(v) > 39.0 * G);
    let job = &v["printers"][0]["job"];
    assert_eq!((&job["file"], &job["layers"], &job["material"], &job["left_s"]), (&json!("a long name.bgcode"), &json!(100), &json!("PLA"), &json!(600.0)));
    // Within one percent, the time counts.
    p.at(40.0, 409.0);
    let v = wait(&app, "the end of percent 40", |v| used(v) > 40.7 * G);
    assert!(used(&v) < 41.01 * G, "{}", used(&v) / G);
    p.doing("ATTENTION");
    let v = wait(&app, "the question", |v| v["printers"][0]["state"] == "paused");
    assert!(v["printers"][0]["fault"].as_str().unwrap().contains("screen"));
    app.stop();
    drop(app);
    p.doing("PRINTING");
    p.at(70.0, 700.0);
    let app = open(dir.path());
    let v = wait(&app, "percent 70", |v| used(v) > 60.0 * G);
    assert!((used(&v) / G - 70.5).abs() < 0.6, "{}", used(&v) / G);
    assert_eq!(app.call("history", &json!({})).map_or(0, |h| h["jobs"].as_array().map_or(0, Vec::len)), 0);
    p.at(80.0, 800.0);
    wait(&app, "percent 80", |v| used(v) > 79.0 * G);
    p.doing("STOPPED");
    let v = wait(&app, "the stop", |v| v["printers"][0]["job"].is_null());
    assert!((used(&v) / G - 80.5).abs() < 0.6, "{}", used(&v) / G);
    p.begin("a long name.bgcode");
    p.print(0, 99, Duration::from_millis(30), 10.0);
    p.doing("FINISHED");
    let v = wait(&app, "the second end", |v| used(v) > 179.0 * G);
    assert!((used(&v) / G - 180.3).abs() < 1.0 && v["printers"][0]["state"] == "ready", "{}", used(&v) / G);
    app.stop();
}

#[test]
fn a_binary_file_is_sent_and_started_and_no_order_goes_out() {
    let (p, app, dir) = setup();
    let folder = dir.path().join("prints");
    std::fs::create_dir(&folder).unwrap();
    let file = buddy_recorder::bgcode::sample("filament_type=PLA\nfilament_density=1.24\nprinter_model=MK4S\nnozzle_diameter=0.6\n", &sliced(10.0).split("; filament used").next().unwrap().to_string());
    std::fs::write(folder.join("Würfel 1.bgcode"), &file).unwrap();
    app.call("add_folder", &json!({"path": folder})).unwrap();
    let id = add(&app, &p);
    let list = || app.call("files", &json!({"printer": id})).unwrap()["files"].clone();
    let start = Instant::now();
    while list()[0]["path"].is_null() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
    }
    let path = list()[0]["path"].clone();
    let q = json!({"printer": id, "path": path, "plate": ""});
    let check = app.call("print_check", &q).unwrap();
    assert!(check["problems"].to_string().contains("0.6 mm nozzle") && check["warnings"].to_string().contains("sliced for MK4S"), "{check}");
    let file = buddy_recorder::bgcode::sample("filament_type=PLA\nfilament_density=1.24\nprinter_model=MK4S\nnozzle_diameter=0.4\n", &sliced(10.0));
    std::fs::write(folder.join("Würfel 1.bgcode"), &file).unwrap();
    let start = Instant::now();
    let check = loop {
        match app.call("print_check", &q) {
            Ok(c) if c["problems"] == json!([]) => break c,
            r => assert!(start.elapsed() < Duration::from_secs(20), "{r:?}"),
        }
        std::thread::sleep(Duration::from_millis(100));
    };
    app.call("print", &json!({"printer": id, "path": path, "plate": "", "ticket": check["ticket"], "clear": true})).unwrap();
    wait(&app, "the start", |v| v["printers"][0]["state"] == "printing" && v["printers"][0]["sending"].is_null());
    assert_eq!(check["name"], "W_rfel 1.bgcode");
    assert_eq!(p.file("W_rfel 1.bgcode").unwrap(), file);
    assert_eq!(p.orders(), ["PUT /api/v1/files/usb/W_rfel%201.bgcode Overwrite=?1 Print-After-Upload=?0", "POST /api/v1/files/usb/W_rfel%201.bgcode"]);
    p.doing("FINISHED");
    wait(&app, "the end", |v| v["printers"][0]["state"] == "ready");
    assert!(app.call("order", &json!({"printer": id, "order": "home"})).unwrap_err().contains("PrusaLink lets no other program"));
    assert_eq!(p.orders().len(), 2);
    app.stop();
}
