//! Filament per day, recent prints and temperatures, from the messages of a printer.
use buddy_core::engine::{Engine, Link};
use buddy_core::ledger::Ledger;
use chrono::{Local, TimeZone};
use serde_json::{json, Value};

const H: i64 = 3_600_000;

fn noon() -> i64 {
    Local.with_ymd_and_hms(2026, 12, 20, 12, 0, 0).unwrap().timestamp_millis()
}

fn engine() -> Engine {
    let en = Engine::new(Ledger::in_memory().unwrap(), None).unwrap();
    en.led.db.execute("INSERT INTO printers(name,host,serial,model,needs_code,added) VALUES('CC2','h','s','m',0,?1)", [noon()]).unwrap();
    en
}

fn send(en: &mut Engine, t: i64, method: u32, result: Value) -> Vec<Value> {
    en.on_message(1, Local.timestamp_millis_opt(t).unwrap(), &json!({"method": method, "result": result})).unwrap().into_iter().map(|a| a.1).collect()
}

fn past(id: &str, file: &str, begin: i64, end: i64, status: i64) -> Value {
    json!({"task_id": id, "task_name": file, "begin_time": begin / 1000, "end_time": end / 1000, "task_status": status})
}

fn days(v: &Value) -> Vec<f64> {
    v["days"].as_array().unwrap().iter().map(|d| (d["g"].as_f64().unwrap() * 10.0).round() / 10.0).collect()
}

#[test]
fn prints_from_before_the_app_are_shown_but_never_counted() {
    let (mut en, t) = (engine(), noon());
    en.led.add_spool(t, "A", "PLA", "#000", 1000.0, Some(1000.0), None).unwrap();
    en.led.load(t, 1, Some(1), buddy_core::ledger::When::Now).unwrap();
    let midnight = t - 12 * H;
    let list = json!({"history_task_list": [
        past("old", "box.gcode", t - 40 * 24 * H, t - 40 * 24 * H + H, 1),
        past("quick", "box.gcode", t - 60 * H, t - 60 * H + H / 6, 1),  // another file of that name
        past("same", "box.gcode", t - 50 * H, t - 49 * H, 1),
        past("night", "vase.gcode", midnight - 3 * H, midnight + H, 1),
        past("stop", "box.gcode", t - 5 * H, t - 4 * H, 2),
        past("last", "box.gcode", t - 3 * H, t - 2 * H, 1),
        past("gone", "lost.gcode", t - 100 * H, t - 99 * H, 1),
    ]});
    // One file is asked for at a time, the newest first.
    let asked = send(&mut en, t, 1036, list.clone());
    assert_eq!(asked, [json!({"storage_media": "local", "filename": "box.gcode"})]);
    let asked = send(&mut en, t, 1046, json!({"filename": "box.gcode", "total_filament_used": 50.0, "print_time": 3500}));
    assert_eq!(asked[0]["filename"], "vase.gcode");
    let asked = send(&mut en, t, 1046, json!({"filename": "vase.gcode", "total_filament_used": 80.0, "print_time": 14000}));
    assert_eq!(asked[0]["filename"], "lost.gcode");
    // "quick" is still not known; the file it had is gone, so the printer is asked no more than three times.
    let asked = send(&mut en, t, 1046, json!({"error_code": 1003}));
    assert_eq!(asked[0]["filename"], "box.gcode");
    let mut n = 0;
    while !send(&mut en, t, 1046, json!({"error_code": 1003})).is_empty() { n += 1; assert!(n < 9); }
    assert!(send(&mut en, t, 1036, list).is_empty());

    let v = en.history(Some(1), t).unwrap();
    let d = days(&v);
    assert_eq!(d.len(), 14);
    assert_eq!(d[13], 70.0, "50 g today and a quarter of the 80 g from last night");
    assert_eq!(d[12], 60.0);
    assert_eq!(d[11], 50.0, "it took as long as the file does");
    assert_eq!(d.iter().sum::<f64>(), 180.0);
    assert_eq!(v["unknown"], 3, "quick, stop and gone");
    assert_eq!(v["first"], t - 40 * 24 * H);
    let p = v["prints"].as_array().unwrap();
    assert_eq!(p.len(), 7);
    assert_eq!((p[0]["file"].as_str(), p[0]["grams"].as_f64(), p[0]["secs"].as_i64()), (Some("box.gcode"), Some(50.0), Some(3600)));
    assert_eq!((p[1]["result"].as_str(), p[1]["grams"].is_null()), (Some("stopped"), true));
    assert_eq!(en.led.balance(1).unwrap().left, Some(1000.0), "the spool is not touched");
    assert_eq!(en.led.jobs_where("1", []).unwrap().len(), 0);
}

#[test]
fn a_running_print_counts_today_and_is_listed_when_it_ends() {
    let (mut en, t) = (engine(), noon());
    en.set_link(1, t, Link::Connected, "").unwrap();
    send(&mut en, t, 1002, json!({"machine_status": {"status": 1}, "print_status": {"filename": "", "uuid": "", "state": "standby"}, "gcode_move": {"extruder": 0.0}}));
    send(&mut en, t + 1000, 6000, json!({"machine_status": {"status": 2, "sub_status": 1405, "progress": 0}, "print_status": {"filename": "a.gcode", "uuid": "u", "current_layer": 0, "state": "printing"}, "gcode_move": {"extruder": 0.0}}));
    send(&mut en, t + 2000, 6000, json!({"machine_status": {"sub_status": 2075}, "print_status": {"current_layer": 1}, "gcode_move": {"extruder": 1000.0}}));
    send(&mut en, t + 9000, 6000, json!({"gcode_move": {"extruder": 1000.0}}));
    let v = en.history(Some(1), t + H).unwrap();
    assert_eq!((days(&v)[13], v["prints"].as_array().unwrap().len()), (3.0, 0));
    send(&mut en, t + H, 6000, json!({"machine_status": {"sub_status": 2077}, "print_status": {"state": "complete"}}));
    send(&mut en, t + H, 6000, json!({"machine_status": {"status": 1, "sub_status": 0}}));
    // The printer lists it too; it must not appear twice.
    send(&mut en, t + H, 1036, json!({"history_task_list": [past("u", "a.gcode", t, t + H, 1)]}));
    let v = en.history(Some(1), t + 2 * H).unwrap();
    assert_eq!((days(&v)[13], v["prints"].as_array().unwrap().len()), (3.0, 1));
}

#[test]
fn temperatures_of_the_last_hour() {
    let (mut en, t) = (engine(), noon());
    en.set_link(1, t, Link::Connected, "").unwrap();
    assert_eq!(en.temperatures(1, t), json!([]));
    for s in 0..2 * 3600 {
        send(&mut en, t + s * 1000, 6000, json!({"extruder": {"temperature": 200.0 + (s % 3) as f64, "target": 200}, "heater_bed": {"temperature": 60, "target": 60}}));
    }
    let end = t + 2 * H;
    let v = en.temperatures(1, end);
    let v = v.as_array().unwrap();
    assert!((355..=362).contains(&v.len()), "{}", v.len());
    assert!(v[0][0].as_i64().unwrap() >= end - H);
    assert_eq!(v.last().unwrap()[0], end);
    en.set_link(1, end, Link::Lost, "gone").unwrap();
    en.set_link(1, end + 1, Link::Lost, "gone").unwrap();
    let v = en.temperatures(1, end + 1000);
    assert_eq!(v.as_array().unwrap().last().unwrap(), &json!([end, null, 0.0, null]), "a gap, once");
}
