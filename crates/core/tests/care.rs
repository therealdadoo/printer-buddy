//! Maintenance, firmware and orders for diagnosis, against a simulated printer.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/mod.rs"]
mod sim;

use buddy_core::app::{now, App, Ports};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

const HOUR: i64 = 3_600_000;

fn setup() -> (sim::Sim, Arc<App>, tempfile::TempDir) {
    let s = sim::Sim::start("127.0.0.1", [0; 3], "123456", HashMap::new());
    // 30 hours of printing, from 50 to 20 hours ago.
    let t = now() / 1000;
    s.add_past("old", "old.gcode", t - 50 * 3600, t - 20 * 3600, 1);
    let dir = tempfile::tempdir().unwrap();
    let app = App::start_in_folder(dir.path(), Ports { mqtt: s.mqtt, http: s.http, camera: s.camera, discovery: s.udp }).unwrap();
    app.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
    wait(&app, |v| v["first"].is_number() && v["blocked"].is_null() && v["disk"].is_array());
    (s, app, dir)
}

#[track_caller]
fn wait(app: &Arc<App>, f: impl Fn(&Value) -> bool) -> Value {
    let start = Instant::now();
    loop {
        let v = app.call("care", &json!({"printer": 1})).unwrap();
        if f(&v) {
            return v;
        }
        assert!(start.elapsed() < Duration::from_secs(20), "{v:#}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

#[test]
fn tasks_become_due_by_printing_hours_or_days_and_warn_once() {
    let (_s, app, _dir) = setup();
    let care = || app.call("care", &json!({"printer": 1})).unwrap();
    let v = care();
    assert_eq!(v["tasks"].as_array().unwrap().len(), 9);
    // Nobody knows yet when these were done, so nothing is claimed.
    assert!(v["tasks"].as_array().unwrap().iter().all(|x| x["level"] == "unknown"));
    let day = |ago: i64| json!({"task": 1, "t": now() - ago * HOUR});
    app.call("care_done", &day(60)).unwrap();
    let x = care()["tasks"][0].clone();
    assert!((x["ran"].as_f64().unwrap() - 30.0).abs() < 0.01 && x["level"] == "ok", "{x}");
    app.call("care_done", &day(30)).unwrap();
    assert!((care()["tasks"][0]["ran"].as_f64().unwrap() - 10.0).abs() < 0.01);
    assert!(app.call("care_done", &day(-5)).unwrap_err().contains("future"));

    let own = |a: Value| app.call("care_save", &a);
    assert!(own(json!({"printer": 1, "name": "Oil"})).unwrap_err().contains("both"));
    assert!(own(json!({"printer": 1, "name": " ", "days": 3})).is_err() && own(json!({"printer": 1, "name": "Oil", "days": 0})).is_err());
    own(json!({"printer": 1, "name": "Oil the hinge", "days": 2})).unwrap();
    let id = care()["tasks"][9]["id"].clone();
    app.call("care_done", &json!({"task": id, "t": now() - 49 * HOUR})).unwrap();
    own(json!({"task": 1, "name": "Clean the build plate", "hours": 10.5})).unwrap();
    assert_eq!(care()["tasks"][0]["level"], "soon");
    let news = app.engine().check_care(now()).unwrap();
    assert_eq!(news, ["Workshop: maintenance is due: Oil the hinge"]);
    assert!(app.engine().check_care(now()).unwrap().is_empty());
    assert_eq!(app.call("snapshot", &json!({})).unwrap()["printers"][0]["care"], 1);
    app.call("care_done", &json!({"task": id})).unwrap();
    assert_eq!(care()["tasks"][9]["level"], "ok");
    app.call("care_remove", &json!({"task": id})).unwrap();
    assert_eq!(care()["tasks"].as_array().unwrap().len(), 9);
    app.stop();
}

#[test]
fn new_firmware_is_told_once_and_a_change_is_logged() {
    let (s, app, _dir) = setup();
    let v = wait(&app, |v| v["firmware"]["have"] == "02.01.01.13");
    assert_eq!((&v["firmware"]["latest"], &v["firmware"]["newer"]), (&Value::Null, &json!(false)));
    assert!(app.call("firmware_files", &json!({"names": ["x"]})).is_err());
    app.call("firmware_files", &json!({"names": ["cc2-02.02.00.03-a-release-abroad.zip.sig", "cc2-02.01.01.13-b-release-abroad.zip.sig"]})).unwrap();
    let v = app.call("care", &json!({"printer": 1})).unwrap();
    assert_eq!((v["firmware"]["latest"].as_str(), &v["firmware"]["newer"]), (Some("02.02.00.03"), &json!(true)));
    assert_eq!(app.engine().check_care(now()).unwrap(), ["Workshop: new firmware is out: 02.02.00.03"]);
    assert!(app.engine().check_care(now()).unwrap().is_empty());
    app.engine().on_message(1, chrono::Local::now(), &json!({"id": 1, "method": 1001, "result": {"software_version": {"ota_version": "02.02.00.03"}}})).unwrap();
    let v = app.call("events", &json!({"kind": "care"})).unwrap();
    assert!(v[0]["text"].as_str().unwrap().contains("firmware changed from 02.01.01.13 to 02.02.00.03"), "{v}");
    assert_eq!(app.call("care", &json!({"printer": 1})).unwrap()["firmware"]["newer"], false);
    // The printer's own checks are remembered.
    s.push(json!({"machine_status": {"status": 8}}));
    let v = wait(&app, |v| v["own"][3]["now"] == true);
    assert!(v["own"][3]["t"].is_number() && v["own"][0]["t"].is_null() && v["blocked"].to_string().contains("self-check"));
    app.stop();
}

#[test]
fn the_printers_own_hours_are_shown_and_a_total_counts_on() {
    let (s, app, _dir) = setup();
    let v = wait(&app, |v| v["printed"]["record"].is_object());
    assert_eq!(v["printed"], json!({"record": {"secs": 108_000.0, "prints": 1, "whole": false, "full": false, "from": v["first"]}, "known": 30.0, "total": null}));
    let set = |h: Value| app.call("care_hours", &json!({"printer": 1, "hours": h}));
    assert!(set(json!(-1)).is_err() && set(json!("x")).is_err() && app.call("care_hours", &json!({"printer": 9, "hours": 1})).is_err());
    set(json!(412.5)).unwrap();
    let total = &wait(&app, |v| v["printed"]["total"].is_object())["printed"]["total"];
    assert_eq!((&total["hours"], &total["read"]), (&json!(412.5), &json!(412.5)), "what was printed before is in the number");
    // Read two days ago: the 30 hours since then come on top.
    app.engine().led.set("hours 1", &json!([400.0, now() - 50 * HOUR]).to_string()).unwrap();
    let h = wait(&app, |v| v["printed"]["total"]["read"] == 400.0)["printed"]["total"]["hours"].as_f64().unwrap();
    assert!((h - 430.0).abs() < 0.01, "{h}");
    set(Value::Null).unwrap();
    wait(&app, |v| v["printed"]["total"].is_null());
    // A full list has lost older prints.
    let e = app.engine();
    let list: Vec<Value> = (1..=50).map(|n| json!({"begin_time": n * 10_000, "end_time": n * 10_000 + 3600})).collect();
    e.keep_record(1, &json!({"history_task_list": list})).unwrap();
    // An empty answer does not wipe the record.
    e.keep_record(1, &json!({"history_task_list": []})).unwrap();
    drop(e);
    let v = wait(&app, |v| v["printed"]["record"]["prints"] == 50);
    assert_eq!(v["printed"]["record"], json!({"secs": 180_000.0, "prints": 50, "whole": false, "full": true, "from": 10_000_000}));
    app.stop();
    drop(s);
}

#[test]
fn orders_are_checked_and_heat_does_not_stay_on() {
    let (s, app, _dir) = setup();
    let order = |mut a: Value| { a["printer"] = json!(1); app.call("order", &a) };
    let mv = |axis: &str, by: f64| order(json!({"order": "move", "axis": axis, "by": by}));
    assert!(mv("x", 10.0).unwrap_err().contains("Home the axes first"));
    order(json!({"order": "home"})).unwrap();
    wait(&app, |v| v["homed"] == "xyz");
    mv("z", 10.0).unwrap();
    wait(&app, |v| v["at"][2] == 20.0);
    assert!(mv("z", -20.0).unwrap_err().contains("may go from 5"));
    mv("z", -15.0).unwrap();
    wait(&app, |v| v["at"][2] == 5.0);
    mv("x", 50.0).unwrap();
    mv("x", 50.0).unwrap();
    wait(&app, |v| v["at"][0] == 228.0);
    assert!(mv("x", 50.0).unwrap_err().contains("228 mm"));
    assert!(mv("e", 5.0).is_err() && mv("x", 80.0).is_err() && mv("xy", f64::NAN).is_err());
    s.push(json!({"gcode_move": {"z": 0.3}}));
    wait(&app, |v| v["at"][2] == 0.3);
    assert!(mv("y", 5.0).unwrap_err().contains("close to the plate"));
    mv("z", 5.0).unwrap();

    assert!(order(json!({"order": "heat", "nozzle": 320})).is_err() && order(json!({"order": "heat"})).is_err() && order(json!({"order": "fan", "fan": "heater_fan", "part": 0})).is_err());
    order(json!({"order": "fan", "fan": "box_fan", "part": 100})).unwrap();
    order(json!({"order": "heat", "nozzle": 60, "bed": 40})).unwrap();
    wait(&app, |v| v["heat"].is_number());
    app.engine().hot.get_mut(&1).unwrap().0 = now() - 1;
    s.orders(1009);
    assert!(order(json!({"order": "fan", "fan": "fan", "part": 50})).unwrap_err().contains("busy"));

    // Nothing is sent during a print, and a print keeps its heat.
    let n = s.orders(0).len();
    s.push(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"filename": "a.gcode", "uuid": "u", "state": "printing", "current_layer": 1}}));
    wait(&app, |v| v["blocked"].to_string().contains("printing"));
    assert!(order(json!({"order": "home"})).is_err() && order(json!({"order": "heat", "nozzle": 0})).is_err());
    assert_eq!(s.orders(0).len(), n);
    s.push(json!({"machine_status": {"status": 1, "sub_status": 0}, "print_status": {"filename": "", "uuid": "", "state": "", "current_layer": 0}}));
    wait(&app, |v| v["blocked"].is_null());
    order(json!({"order": "heat", "nozzle": 0, "bed": 45})).unwrap();
    wait(&app, |v| v["heat"].is_number());
    std::thread::sleep(Duration::from_millis(500));
    // The app leaves no heat behind.
    app.stop();
    let start = Instant::now();
    while s.orders(0).last().unwrap() != &(1028, json!({"heater_bed": 0})) {
        assert!(start.elapsed() < Duration::from_secs(3), "{:?}", s.orders(0));
        std::thread::sleep(Duration::from_millis(30));
    }
    assert!(s.orders(0).contains(&(1030, json!({"box_fan": 255}))) && s.orders(0).contains(&(1026, json!({"homed_axes": "xyz"}))));
}
