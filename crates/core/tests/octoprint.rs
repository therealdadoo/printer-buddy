//! The whole core against a simulated OctoPrint, used the way the window uses it.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/octoprint.rs"]
mod octoprint;

use buddy_core::app::{App, Ports};
use octoprint::{clock, sliced, Octoprint, KEY};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::{Duration, Instant};

const STEP: Duration = Duration::from_millis(1100);
/// Grams of 100 mm.
const G: f64 = 0.298_257;

fn setup() -> (Octoprint, Arc<App>, tempfile::TempDir) {
    let o = Octoprint::start("127.0.0.1");
    let dir = tempfile::tempdir().unwrap();
    (o, open(dir.path()), dir)
}

fn open(dir: &std::path::Path) -> Arc<App> {
    // No Centauri Carbon 2 is there.
    App::start_in_folder(dir, Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap()
}

fn add(app: &Arc<App>, o: &Octoprint) -> Value {
    let p = app.call("add_printer", &json!({"address": o.address(), "code": KEY})).unwrap();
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

fn events(app: &Arc<App>, find: &str) -> usize {
    app.call("events", &json!({"find": find})).unwrap().as_array().unwrap().len()
}

#[test]
fn the_place_in_the_file_is_what_leaves_the_spool() {
    let (o, app, dir) = setup();
    // A clock that nobody has set must not make one print into two.
    o.clock_ahead(-40_000);
    o.store("sub/part.gcode", sliced(8).into());
    add(&app, &o);
    let one = app.call("snapshot", &json!({})).unwrap()["printers"][0].clone();
    assert_eq!((&one["kind"], &one["name"], &one["firmware"], &one["fans"], &one["bed"]), (&json!("octoprint"), &json!("Ender"), &json!("1.10.2"), &json!([null, null, null]), &json!([21.0, 0.0])));
    let o2 = o.clone();
    let printing = std::thread::spawn(move || o2.print("sub/part.gcode", 5, STEP));
    let v = wait(&app, "layer 3", |v| v["printers"][0]["job"]["layer"].as_i64() >= Some(3));
    let job = &v["printers"][0]["job"];
    assert_eq!((&job["file"], &job["layers"], &job["material"]), (&json!("sub/part.gcode"), &json!(8), &json!(null)));
    assert!((1000.0 - left(&v) - job["layer"].as_f64().unwrap() * G).abs() < 0.02, "{} at {}", left(&v), job["layer"]);
    printing.join().unwrap();
    // Stopped after five layers. OctoPrint forgets where it was, the app does not.
    o.end("sub/part.gcode", false);
    let v = wait(&app, "the end", |v| v["printers"][0]["job"].is_null());
    assert!((1000.0 - left(&v) - 5.0 * G).abs() < 0.01, "{}", left(&v));
    // The history arrives a little later, and changes nothing.
    std::thread::sleep(Duration::from_secs(5));
    let v = app.call("snapshot", &json!({})).unwrap();
    assert!((1000.0 - left(&v) - 5.0 * G).abs() < 0.01, "{}", left(&v));
    // The same file again while the app is closed: that is another print.
    app.stop();
    drop(app);
    std::thread::sleep(Duration::from_secs(3));
    o.past("sub/part.gcode", clock(), 2.0, true);
    let app = open(dir.path());
    let v = wait(&app, "the missed print", |v| left(v) < 997.0);
    assert!((1000.0 - left(&v) - 13.0 * G).abs() < 0.01, "{}", left(&v));
    assert_eq!(events(&app, "finished while the app was closed"), 1);
    app.stop();
}

#[test]
fn access_is_asked_for_and_faults_are_told() {
    let (o, app, _dir) = setup();
    let at = json!({"address": o.address()});
    assert!(app.call("add_printer", &json!({"address": o.address(), "code": ""})).unwrap_err().contains("Ask OctoPrint for access"));
    assert!(app.call("add_printer", &json!({"address": o.address(), "code": "wrong"})).unwrap_err().contains("refused this API key"));
    let q = app.call("ask_access", &at).unwrap();
    assert_eq!((&q["address"], app.call("access", &q).unwrap()), (&json!(o.address()), Value::Null));
    o.allow(false);
    assert!(app.call("access", &q).unwrap_err().contains("refused in OctoPrint"));
    o.allow(true);
    assert_eq!(app.call("access", &q).unwrap(), KEY);
    add(&app, &o);
    o.doing(&[]);
    let v = wait(&app, "the fault", |v| !v["printers"][0]["fault"].is_null());
    assert!(v["printers"][0]["fault"].as_str().unwrap().contains("not connected to the printer"));
    o.doing(&["ready"]);
    wait(&app, "ready again", |v| v["printers"][0]["state"] == "ready");
    app.stop();
}

#[test]
fn a_file_is_sent_and_started_and_orders_stay_within_limits() {
    let (o, app, dir) = setup();
    let folder = dir.path().join("prints");
    std::fs::create_dir(&folder).unwrap();
    std::fs::write(folder.join("Würfel.gcode"), sliced(4)).unwrap();
    app.call("add_folder", &json!({"path": folder})).unwrap();
    let p = add(&app, &o);
    let list = || app.call("files", &json!({"printer": p})).unwrap()["files"].clone();
    let start = Instant::now();
    while list()[0]["path"].is_null() {
        assert!(start.elapsed() < Duration::from_secs(10));
        std::thread::sleep(Duration::from_millis(50));
    }
    let path = list()[0]["path"].clone();
    let check = app.call("print_check", &json!({"printer": p, "path": path, "plate": ""})).unwrap();
    assert_eq!(check["problems"], json!([]));
    assert!(check["warnings"].to_string().contains("sliced for Ender 3"), "{check}");
    app.call("print", &json!({"printer": p, "path": path, "plate": "", "ticket": check["ticket"], "clear": true})).unwrap();
    wait(&app, "the start", |v| v["printers"][0]["state"] == "printing" && v["printers"][0]["sending"].is_null());
    let name = check["name"].as_str().unwrap();
    assert_eq!(o.file(name).unwrap(), sliced(4).into_bytes());
    assert_eq!(o.orders(), [format!("/api/files/local/{name} {}", json!({"command": "select", "print": true}))]);
    o.end(name, true);
    wait(&app, "the end", |v| v["printers"][0]["state"] == "ready");
    let order = |v: Value| app.call("order", &v);
    order(json!({"printer": p, "order": "fan", "fan": "fan", "part": 50})).unwrap();
    order(json!({"printer": p, "order": "heat", "nozzle": 200, "bed": 60})).unwrap();
    assert!(order(json!({"printer": p, "order": "heat", "nozzle": 280})).unwrap_err().contains("up to 260 °C"));
    order(json!({"printer": p, "order": "home"})).unwrap();
    assert!(order(json!({"printer": p, "order": "move", "axis": "z", "by": 10})).is_err(), "it does not tell its position");
    let given = o.orders()[1..].join("\n");
    assert_eq!(given, "/api/printer/command {\"command\":\"M106 S128\"}\n/api/printer/tool {\"command\":\"target\",\"targets\":{\"tool0\":200.0}}\n/api/printer/bed {\"command\":\"target\",\"target\":60.0}\n/api/printer/printhead {\"axes\":[\"x\",\"y\",\"z\"],\"command\":\"home\"}");
    app.stop();
}
