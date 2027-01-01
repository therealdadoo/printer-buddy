//! Follows prints made of the same messages that a real Centauri Carbon 2 sent (firmware 02.02.00.03):
//! the position starts again at zero for every layer, and the layer number can arrive a moment later.
use buddy_core::engine::{Engine, Fit, Link};
use buddy_core::ledger::{Ledger, When};
use buddy_recorder::gcode::{grams, GcodeInfo};
use chrono::{DateTime, Local, TimeZone};
use serde_json::{json, Value};
use std::path::PathBuf;

const T0: i64 = 1_790_000_000_000;

struct World {
    dir: tempfile::TempDir,
    en: Engine,
    t: i64,
    id: i64,
    history: Vec<Value>,
    asked: Vec<u32>,
}

/// Layers of different lengths; some are far under 100 mm, like those of small prints.
fn layers() -> Vec<f64> {
    (0..40).map(|n| [310.0, 42.0, 9.0, 77.0, 150.0][n % 5]).collect()
}

fn info() -> GcodeInfo {
    let l = layers();
    let mut sum = 60.0; // purge line before the first layer
    let start = l.iter().map(|x| { let s = sum; sum += x; s }).collect();
    GcodeInfo { density: Some(1.24), diameter: Some(1.75), total_mm: sum, slicer_g: Some((grams(sum, 1.24, 1.75) * 100.0).round() / 100.0), layer_start_mm: start, ..Default::default() }
}

fn total() -> f64 {
    info().grams().unwrap()
}

/// Real grams at the start of a layer.
fn upto(layer: usize) -> f64 {
    grams(info().layer_start_mm[layer - 1], 1.24, 1.75)
}

impl World {
    fn new() -> Self {
        let dir = tempfile::tempdir().unwrap();
        let en = open(&dir);
        en.led.db.execute("INSERT INTO printers(name,host,serial,model,needs_code,added) VALUES('CC2','h','s','m',0,?1)", [T0]).unwrap();
        let mut w = World { dir, en, t: T0, id: 1, history: vec![], asked: vec![] };
        for n in ["A", "B"] {
            w.en.led.add_spool(T0, n, "PLA", "#000", 1000.0, Some(1000.0), None).unwrap();
        }
        w.en.led.load(T0, 1, Some(1), When::Now).unwrap();
        w.connect(idle());
        w
    }
    fn time(&self) -> DateTime<Local> {
        Local.timestamp_millis_opt(self.t).unwrap()
    }
    fn send(&mut self, method: u32, result: Value) {
        self.t += 1000;
        let time = self.time();
        for (m, _) in self.en.on_message(self.id, time, &json!({"method": method, "result": result})).unwrap() {
            self.asked.push(m);
        }
    }
    fn push(&mut self, v: Value) {
        self.send(6000, v)
    }
    fn connect(&mut self, status: Value) {
        self.en.set_link(1, self.t, Link::Connected, "").unwrap();
        self.send(1002, status);
        self.tell_history();
    }
    fn tell_history(&mut self) {
        let h = json!({"history_task_list": self.history});
        self.send(1036, h);
    }
    fn restart(&mut self) {
        self.en = open(&self.dir);
    }
    fn detail(&mut self, file: &str) {
        self.send(1046, json!({"filename": file, "layer": layers().len(), "print_time": 7200, "size": 1000, "total_filament_used": info().slicer_g, "color_map": [{"color": "#111111", "name": "PLA", "t": 0}]}));
    }
    fn begin(&mut self, uuid: &str, file: &str) {
        self.push(json!({"machine_status": {"status": 2, "sub_status": 1405, "progress": 0},
            "print_status": {"filename": file, "uuid": uuid, "current_layer": 0, "state": "printing", "total_duration": 0}, "gcode_move": {"extruder": 0.0}}));
        self.push(json!({"machine_status": {"sub_status": 2075}, "gcode_move": {"extruder": 60.0}}));
    }
    /// Prints whole layers, `from` included and `to` not.
    fn layers(&mut self, from: usize, to: usize) {
        for n in from..to {
            let len = layers()[n - 1];
            if n % 2 == 0 {
                // The position restarts just before the layer number arrives.
                self.push(json!({"gcode_move": {"extruder": 0.5}}));
                self.push(json!({"print_status": {"current_layer": n}}));
            } else {
                self.push(json!({"print_status": {"current_layer": n}}));
                self.push(json!({"gcode_move": {"extruder": 0.5}}));
            }
            self.push(json!({"gcode_move": {"extruder": len / 2.0}, "machine_status": {"progress": n * 100 / 40}}));
            self.push(json!({"gcode_move": {"extruder": len / 2.0 - 0.8}}));
            self.push(json!({"gcode_move": {"extruder": len}}));
        }
    }
    /// The position is stored every five seconds.
    fn settle(&mut self) {
        self.t += 5000;
        self.push(json!({"heater_bed": {"temperature": 55}}));
    }
    fn full_status(&self, uuid: &str, file: &str, layer: usize) -> Value {
        json!({"machine_status": {"status": 2, "sub_status": 2075, "progress": layer * 100 / 40, "exception_status": []},
            "print_status": {"filename": file, "uuid": uuid, "current_layer": layer, "state": "printing", "total_duration": 600, "remaining_time_sec": 3600},
            "gcode_move": {"extruder": layers()[layer - 1]}, "extruder": {"filament_detected": 1}})
    }
    fn past(&mut self, uuid: &str, file: &str, status: i64) {
        let end = self.t / 1000;
        self.history.push(json!({"task_id": uuid, "task_name": file, "begin_time": end - 60, "end_time": end, "task_status": status}));
    }
    fn end(&mut self, uuid: &str, file: &str, stopped: bool) {
        self.past(uuid, file, if stopped { 2 } else { 1 });
        self.push(json!({"machine_status": {"sub_status": if stopped { 2504 } else { 2077 }}, "print_status": {"state": if stopped { "cancelled" } else { "complete" }}, "gcode_move": {"extruder": -1.5}}));
        self.push(json!({"machine_status": {"status": 1, "sub_status": 0}, "gcode_move": {"extruder": 0.0}}));
        self.tell_history();
        self.detail(file);
    }
    fn download(&mut self) -> bool {
        self.download_as(info())
    }
    fn download_as(&mut self, file: GcodeInfo) -> bool {
        self.t += 3_600_000;
        let t = self.t;
        match self.en.wanted_file(1, t).unwrap() {
            Some((job, _)) => {
                self.en.on_file(job, t, Ok(file)).unwrap();
                true
            }
            None => false,
        }
    }
    fn used(&self, spool: i64) -> f64 {
        1000.0 - self.en.led.balance(spool).unwrap().left.unwrap()
    }
    fn entries(&self) -> i64 {
        self.en.led.db.query_row("SELECT count(*) FROM ledger", [], |r| r.get(0)).unwrap()
    }
    fn log(&self) -> String {
        let mut q = self.en.led.db.prepare("SELECT kind || ' ' || text FROM events ORDER BY id").unwrap();
        let v: Vec<String> = q.query_map([], |r| r.get(0)).unwrap().map(Result::unwrap).collect();
        v.join("\n")
    }
}

fn open(dir: &tempfile::TempDir) -> Engine {
    Engine::new(Ledger::open(&dir.path().join("buddy.db")).unwrap(), Some(dir.path().join("logs"))).unwrap()
}

fn idle() -> Value {
    json!({"machine_status": {"status": 1, "sub_status": 0, "exception_status": [], "progress": 0}, "print_status": {"filename": "", "uuid": "", "current_layer": 0, "state": "standby"},
        "gcode_move": {"extruder": 0.0}, "extruder": {"filament_detected": 1}})
}

#[track_caller]
fn near(a: f64, b: f64) {
    assert!((a - b).abs() < 0.12, "{a:.3} is not {b:.3}");
}

#[test]
fn a_whole_print_is_right_during_and_after_it() {
    let mut w = World::new();
    w.begin("u1", "vase.gcode");
    assert!(w.asked.contains(&1046));
    w.detail("vase.gcode");
    for n in 1..=40 {
        w.layers(n, n + 1);
        // Without the sliced file: the running sum.
        w.settle();
        if n > 1 { near(w.used(1), upto(n) + grams(layers()[n - 1], 1.24, 1.75)); }
    }
    w.end("u1", "vase.gcode", false);
    near(w.used(1), total());
    assert!(w.download());
    near(w.used(1), total());
    assert!(!w.download());
    let n = w.entries();
    w.tell_history();
    w.restart();
    w.connect(idle());
    w.detail("vase.gcode");
    assert_eq!(w.entries(), n, "nothing is counted again");
    assert!(w.log().contains("vase.gcode finished"));
}

#[test]
fn a_stopped_print_with_the_file_read_afterwards() {
    let mut w = World::new();
    w.begin("u1", "vase.gcode");
    w.detail("vase.gcode");
    w.layers(1, 24);
    w.end("u1", "vase.gcode", true);
    near(w.used(1), upto(24));
    w.download();
    near(w.used(1), upto(24));
    assert!(w.log().contains("stopped at layer 23"));
}

#[test]
fn closing_the_app_at_any_layer_changes_nothing_in_the_end() {
    for stop in [2, 9, 17, 39] {
        for back in [stop, stop + 1, 40] {
            let mut w = World::new();
            w.begin("u1", "vase.gcode");
            w.detail("vase.gcode");
            w.layers(1, stop + 1);
            w.restart();
            let s = w.full_status("u1", "vase.gcode", back);
            w.connect(s);
            w.layers(back + 1, 41);
            w.end("u1", "vase.gcode", false);
            w.download();
            near(w.used(1), total());
            let jobs: i64 = w.en.led.db.query_row("SELECT count(*) FROM jobs", [], |r| r.get(0)).unwrap();
            assert_eq!(jobs, 1);
        }
    }
}

#[test]
fn closed_for_part_of_a_print_that_is_then_stopped() {
    let mut w = World::new();
    w.begin("u1", "vase.gcode");
    w.detail("vase.gcode");
    w.layers(1, 6);
    w.restart();
    let s = w.full_status("u1", "vase.gcode", 20);
    w.connect(s);
    w.layers(21, 31);
    w.end("u1", "vase.gcode", true);
    w.download();
    near(w.used(1), upto(31));
}

#[test]
fn joining_a_running_print_counts_its_beginning_too() {
    let mut w = World::new();
    let s = w.full_status("u1", "vase.gcode", 20);
    w.send(1002, s);
    w.detail("vase.gcode");
    w.layers(21, 31);
    w.end("u1", "vase.gcode", true);
    w.download();
    near(w.used(1), upto(31));
}

#[test]
fn closed_while_the_print_ended() {
    for (status, low, high) in [(1, total(), total()), (2, upto(11), total())] {
        let mut w = World::new();
        w.begin("u1", "vase.gcode");
        w.detail("vase.gcode");
        w.layers(1, 11);
        w.t += 3_600_000;
        w.past("u1", "vase.gcode", status);
        w.restart();
        w.connect(idle());
        w.download();
        let used = w.used(1);
        assert!(used > low - 0.2 && used < high + 0.2, "{used}");
        let b = w.en.led.balance(1).unwrap();
        assert!(b.err > if status == 2 { (high - low) / 2.0 } else { 0.0 }, "a stop nobody saw stays uncertain");
        assert!(w.en.led.jobs_where("live=1", []).unwrap().is_empty());
    }
}

#[test]
fn prints_made_while_the_app_was_closed_are_added_once() {
    let mut w = World::new();
    w.t += 3_600_000;
    w.past("m1", "vase.gcode", 1);
    w.t += 3_600_000;
    w.past("m2", "vase.gcode", 1);
    w.restart();
    w.connect(idle());
    w.detail("vase.gcode");
    w.detail("vase.gcode");
    near(w.used(1), 2.0 * total());
    w.tell_history();
    w.detail("vase.gcode");
    near(w.used(1), 2.0 * total());
}

#[test]
fn prints_from_before_the_printer_was_added_are_ignored() {
    let mut w = World::new();
    w.t -= 7_200_000;
    w.past("old", "vase.gcode", 1);
    w.t += 7_200_000;
    w.tell_history();
    w.detail("vase.gcode");
    assert_eq!(w.used(1), 0.0);
}

#[test]
fn the_same_file_twice_is_two_prints() {
    let mut w = World::new();
    for u in ["u1", "u2"] {
        w.begin(u, "vase.gcode");
        w.detail("vase.gcode");
        w.layers(1, 41);
        w.end(u, "vase.gcode", false);
    }
    near(w.used(1), 2.0 * total());
}

fn runout(w: &mut World) {
    w.push(json!({"extruder": {"filament_detected": 0}}));
    w.push(json!({"machine_status": {"sub_status": 2502, "exception_status": [109]}, "print_status": {"state": "paused"}}));
    w.t += 600_000;
    w.push(json!({"machine_status": {"status": 3, "sub_status": 1133}}));
    w.push(json!({"extruder": {"filament_detected": 1}, "machine_status": {"sub_status": 1136, "exception_status": []}}));
    w.push(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"state": "printing"}}));
}

#[test]
fn a_runout_splits_the_print_whenever_it_is_answered() {
    for late in [false, true] {
        let mut w = World::new();
        w.begin("u1", "vase.gcode");
        w.detail("vase.gcode");
        w.layers(1, 16);
        runout(&mut w);
        let q = w.en.led.questions().unwrap();
        assert_eq!((q.len(), q[0].kind.as_str()), (1, "runout"));
        let text = w.en.question_text(&q[0]).unwrap();
        assert!(text.1.contains("layer 15"), "{text:?}");
        if !late { w.en.led.answer(q[0].id, Some(2)).unwrap(); }
        w.layers(16, 41);
        w.end("u1", "vase.gcode", false);
        if late {
            w.begin("u2", "vase.gcode");
            w.detail("vase.gcode");
            w.layers(1, 5);
            w.settle();
            w.en.led.answer(q[0].id, Some(2)).unwrap();
            near(w.used(2), total() - upto(16) + upto(5));
            w.layers(5, 41);
            w.end("u2", "vase.gcode", false);
        }
        w.download();
        near(w.used(2), total() - upto(16) + if late { total() } else { 0.0 });
        assert_eq!(w.en.led.balance(1).unwrap().left, Some(0.0));
        let old: f64 = w.en.led.db.query_row("SELECT sum(grams) FROM ledger WHERE spool=1 AND kind='use'", [], |r| r.get(0)).unwrap();
        near(old, upto(16));
        assert!(w.en.led.questions().unwrap().is_empty());
    }
}

#[test]
fn answering_before_the_new_filament_is_in_asks_only_once() {
    let mut w = World::new();
    w.begin("u1", "vase.gcode");
    w.layers(1, 16);
    w.push(json!({"extruder": {"filament_detected": 0}}));
    let q = w.en.led.questions().unwrap()[0].id;
    w.en.led.answer(q, Some(2)).unwrap();
    w.push(json!({"extruder": {"filament_detected": 1}, "machine_status": {"sub_status": 1136}}));
    assert!(w.en.led.questions().unwrap().is_empty());
}

#[test]
fn a_change_between_prints_is_asked_about() {
    let mut w = World::new();
    w.push(json!({"extruder": {"filament_detected": 0}}));
    assert!(w.en.led.questions().unwrap().is_empty());
    w.push(json!({"extruder": {"filament_detected": 1}}));
    let q = w.en.led.questions().unwrap()[0].id;
    w.begin("u1", "vase.gcode");
    w.detail("vase.gcode");
    w.layers(1, 41);
    w.end("u1", "vase.gcode", false);
    w.en.led.answer(q, Some(2)).unwrap();
    near(w.used(2), total());
    assert_eq!(w.used(1), 0.0);
}

#[test]
fn a_print_file_in_a_folder_gives_layers_during_the_print_and_a_forecast() {
    let mut w = World::new();
    w.en.files.push(buddy_core::files::PrintFile { folder: 1, path: PathBuf::from("/x/vase.gcode").to_string_lossy().into(), plate: String::new(), size: 1000, mtime: 0, added: None, info: Some(info()), problem: None });
    w.en.led.weigh(w.t, 1, 200.0 + upto(21), Some(200.0)).unwrap();
    w.begin("u1", "vase.gcode");
    w.detail("vase.gcode");
    w.layers(1, 5);
    let j = w.en.led.jobs_where("live=1", []).unwrap().pop().unwrap();
    assert!(j.info.is_some());
    let f = w.en.forecast(&j, w.t).unwrap().unwrap();
    assert_eq!(f.fit, Fit::Change);
    // The spool holds enough to reach layer 21; the warning uses the lowest likely amount.
    let l = f.layer.unwrap();
    assert!((14..=21).contains(&l), "layer {l}");
    assert_eq!(w.log().matches("the spool may run out").count(), 1);
}

#[test]
fn logs_are_plain_text_files_without_the_ledger_changing() {
    let mut w = World::new();
    w.begin("u1", "vase.gcode");
    let f: Vec<_> = std::fs::read_dir(w.dir.path().join("logs")).unwrap().collect();
    let text = std::fs::read_to_string(f[0].as_ref().unwrap().path()).unwrap();
    assert!(text.contains("CC2: print started: vase.gcode\r\n"), "{text}");
}

#[test]
fn a_print_whose_name_comes_later_is_logged_once_with_its_name() {
    let mut w = World::new();
    w.begin("u1", "");
    assert!(!w.log().contains("print started"), "{}", w.log());
    w.begin("u1", "vase.gcode");
    w.layers(1, 3);
    assert_eq!(w.log().matches("print started: vase.gcode").count(), 1, "{}", w.log());
    assert_eq!(w.log().matches("print started").count(), 1, "{}", w.log());
}

#[test]
fn a_file_that_was_replaced_on_the_printer_is_not_used() {
    let mut w = World::new();
    w.begin("u1", "vase.gcode");
    w.detail("vase.gcode");
    w.layers(1, 41);
    w.end("u1", "vase.gcode", false);
    let other = GcodeInfo { slicer_g: Some(400.0), total_mm: 134_000.0, ..info() };
    assert!(w.download_as(other));
    near(w.used(1), total());
}

/// The owner's own recording. It holds private file names, so it is not in the repository.
#[test]
fn the_real_recording() {
    let Some(path) = std::env::var_os("BUDDY_RECORDING") else { return };
    let rows: Vec<Value> = std::fs::read_to_string(path).unwrap().lines().map(|l| serde_json::from_str(l).unwrap()).collect();
    let first = DateTime::parse_from_rfc3339(rows[0]["t"].as_str().unwrap()).unwrap().timestamp_millis();
    let file: GcodeInfo = serde_json::from_value(rows.iter().find(|r| r["kind"] == "gcode").unwrap()["data"]["info"].clone()).unwrap();
    let truth = file.grams().unwrap();
    for cuts in [vec![], vec![5000], vec![1000, 9000, 9001, 24000], vec![24301], vec![24303]] {
        let mut w = World::new();
        w.en.led.db.execute("UPDATE printers SET added=?1", [first]).unwrap();
        for (n, r) in rows.iter().enumerate() {
            if cuts.contains(&n) {
                w.restart();
                w.en.set_link(1, first, Link::Connected, "").unwrap();
            }
            if r["kind"] == "msg" {
                let t = DateTime::parse_from_rfc3339(r["t"].as_str().unwrap()).unwrap().with_timezone(&Local);
                w.t = t.timestamp_millis();
                w.en.on_message(1, t, &r["data"]).unwrap();
            }
        }
        near(w.used(1), 668.75);
        assert!(w.download_as(file.clone()));
        println!("cuts {cuts:?}: {:.2} g, file {truth:.2} g, {} ledger lines", w.used(1), w.entries());
        near(w.used(1), truth);
    }
}
