//! The whole core against a simulated printer, used the way the window uses it.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/mod.rs"]
mod sim;

use buddy_core::app::{App, Ports};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::sync::Arc;
use std::time::{Duration, Instant};

fn setup(code: &'static str) -> (sim::Sim, Ports, tempfile::TempDir) {
    let files = HashMap::from([("part.gcode".to_string(), sim::gcode(20))]);
    let s = sim::Sim::start("127.0.0.1", [0; 3], code, files);
    let ports = Ports { mqtt: s.mqtt, http: s.http, camera: s.camera, discovery: s.udp };
    (s, ports, tempfile::tempdir().unwrap())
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

/// The sliced file was fetched from the printer.
fn counted(dir: &tempfile::TempDir) -> bool {
    let db = rusqlite::Connection::open(dir.path().join("buddy.db")).unwrap();
    db.query_row("SELECT count(info) FROM jobs", [], |r| r.get::<_, i64>(0)).unwrap() == 1
}

fn left(v: &Value, spool: usize) -> f64 {
    v["spools"].as_array().unwrap().iter().find(|s| s["id"] == spool).unwrap()["balance"]["left"].as_f64().unwrap()
}

#[test]
fn from_the_first_start_to_a_runout_and_a_restart() {
    let (s, ports, dir) = setup("secretcode");
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    let add = |code: &str| app.call("add_printer", &json!({"address": "127.0.0.1", "code": code}));
    assert!(add("").unwrap_err().contains("access code"));
    assert!(app.call("add_printer", &json!({"address": "nonsense"})).is_err());
    let p = add("wrong").unwrap();
    wait(&app, "a refusal", |v| v["printers"][0]["state"] == "wrong access code");
    app.call("edit_printer", &json!({"printer": p, "code": "secretcode"})).unwrap();
    wait(&app, "a connection", |v| v["printers"][0]["state"] == "ready");
    assert!(add("secretcode").unwrap_err().contains("already"));

    let spool = |name: &str| app.call("add_spool", &json!({"name": name, "material": "PLA", "color": "#123456", "left": "new", "printer": if name == "Old" { p.clone() } else { Value::Null }})).unwrap();
    assert_eq!((spool("Old"), spool("New")), (json!(1), json!(2)));

    // 20 layers of 0.298 g each; runs out in layer 8.
    let s2 = s.clone();
    let printing = std::thread::spawn(move || s2.print("j1", "part.gcode", 20, Some(8), Duration::from_millis(60)));
    let v = wait(&app, "a question", |v| !v["questions"].as_array().unwrap().is_empty());
    assert_eq!(v["questions"][0]["kind"], "runout");
    app.call("answer", &json!({"question": v["questions"][0]["id"], "spool": 2})).unwrap();
    printing.join().unwrap();
    let g = 100.0 * 2.9826 / 1000.0;
    let v = wait(&app, "the end and the sliced file", |v| v["printers"][0]["job"].is_null() && (left(v, 2) - (1000.0 - 12.0 * g)).abs() < 0.4 && counted(&dir));
    assert_eq!(v["printers"][0]["last"]["result"], "completed");
    assert_eq!((left(&v, 1), v["spools"].as_array().unwrap().iter().find(|s| s["id"] == 1).unwrap()["finished"].is_null()), (0.0, false));

    // Nothing but reading was asked of the printer.
    assert!(s.methods().iter().all(|m| [1001, 1002, 1036, 1046].contains(m)));

    let before = left(&app.call("snapshot", &json!({})).unwrap(), 2);
    app.stop();
    drop(app);
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    let v = wait(&app, "a connection after the restart", |v| v["printers"][0]["state"] == "ready");
    assert_eq!(left(&v, 2), before);

    // The access code is not in the database or the logs.
    for f in [dir.path().to_path_buf(), dir.path().join("logs")] {
        for f in std::fs::read_dir(f).unwrap().flatten().filter(|f| f.path().is_file() && f.file_name() != "codes.json") {
            let b = std::fs::read(f.path()).unwrap();
            assert!(!b.windows(10).any(|w| w == b"secretcode"), "{:?}", f.path());
        }
    }
    app.call("remove_printer", &json!({"printer": p})).unwrap();
    assert!(app.call("snapshot", &json!({})).unwrap()["printers"].as_array().unwrap().is_empty());
}

/// Two copies of the app know the same printer, like two tests beside each other. Neither gets the other's code.
#[test]
fn a_code_stays_in_its_data_folder() {
    let (_one, ports, dir) = setup("secretcode");
    let first = App::start_in_folder(dir.path(), ports).unwrap();
    first.call("add_printer", &json!({"address": "127.0.0.1", "code": "secretcode"})).unwrap();
    wait(&first, "a connection with its own code", |v| v["printers"][0]["state"] == "ready");
    let (_two, ports, dir) = setup("123456");
    let second = App::start_in_folder(dir.path(), ports).unwrap();
    second.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
    wait(&second, "a connection with the usual code", |v| v["printers"][0]["state"] == "ready");
    second.stop();
    first.stop();
}

/// The printer keeps the name of a program that ended without a goodbye, as an update makes it end.
#[test]
fn a_restart_takes_no_second_place_at_the_printer() {
    let (s, ports, dir) = setup("123456");
    s.room_for(1);
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    app.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
    wait(&app, "a connection", |v| v["printers"][0]["state"] == "ready");
    app.stop();
    drop(app);
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    // Known from the last time, before the printer has said anything.
    assert_eq!(app.call("snapshot", &json!({})).unwrap()["printers"][0]["camera"], true);
    wait(&app, "a connection after the restart", |v| v["printers"][0]["state"] == "ready");
    let other = tempfile::tempdir().unwrap();
    let second = App::start_in_folder(other.path(), ports).unwrap();
    second.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
    let v = wait(&second, "the reason", |v| v["printers"][0]["note"].to_string().contains("too many connections"));
    assert!(v["events"].to_string().contains("not connected: the printer has too many connections"), "{v:#}");
    second.stop();
    app.stop();
}

/// The real printer answers "already registered" for about a minute, also after a goodbye.
#[test]
fn a_restart_does_not_wait_for_the_old_place() {
    for (answers, most) in [(true, 3), (false, 9)] {
        let (s, ports, dir) = setup("123456");
        s.hold_places(answers);
        let app = App::start_in_folder(dir.path(), ports).unwrap();
        app.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
        wait(&app, "a connection", |v| v["printers"][0]["state"] == "ready");
        app.stop();
        drop(app);
        let start = Instant::now();
        let app = App::start_in_folder(dir.path(), ports).unwrap();
        wait(&app, "a connection after the restart", |v| v["printers"][0]["state"] == "ready");
        assert!(start.elapsed() < Duration::from_secs(most), "{answers} {:?}", start.elapsed());
        app.stop();
    }
}

#[test]
fn folders_show_what_fits_on_the_loaded_spool() {
    let (_s, ports, dir) = setup("123456");
    let prints = tempfile::tempdir().unwrap();
    let write = |n: &str, layers: usize, extra: &str| std::fs::write(prints.path().join(n), sim::gcode(layers) + extra).unwrap();
    write("small.gcode", 100, "; filament_type = PLA\n; estimated printing time (normal mode) = 1h 2m\n");
    write("big.gcode", 3400, "; filament_type = PLA\n");
    write("other.gcode", 10, "; filament_type = ABS\n");
    std::fs::write(prints.path().join("gear.stl"), "x").unwrap();
    std::thread::sleep(Duration::from_millis(3100));
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    assert!(app.call("add_folder", &json!({"path": "relative"})).is_err());
    app.call("add_folder", &json!({"path": prints.path()})).unwrap();
    let p = app.call("add_printer", &json!({"address": "127.0.0.1", "name": "Mine"})).unwrap();
    app.call("add_spool", &json!({"name": "S", "material": "PLA", "color": "#000", "left": "new", "printer": p})).unwrap();
    let v = wait(&app, "the files", |v| v["folders"][0]["files"] == 4);
    assert_eq!(v["folders"][0]["files"], 4);
    let next = app.call("fitting", &json!({"printer": p})).unwrap();
    assert_eq!((&next["files"][0]["name"], &next["files"][0]["time"]), (&json!("small.gcode"), &json!(3720.0)));
    let f = app.call("files", &json!({"printer": p})).unwrap();
    let rows: Vec<_> = f["files"].as_array().unwrap().iter().map(|r| (r["name"].as_str().unwrap(), r["level"].as_str().unwrap(), r["label"].as_str().unwrap())).collect();
    assert_eq!(rows[0], ("small.gcode", "fits", "Fits"));
    assert_eq!((rows[1].0, rows[1].1), ("big.gcode", "change"));
    assert_eq!((rows[1].2, &f["files"][1]["out"]), ("Not enough filament", &json!(3353)));
    assert_eq!(rows[2], ("other.gcode", "none", "Sliced for ABS"));
    assert_eq!(rows[3], ("gear.stl", "none", "Needs slicing"));
    // Weighing low makes the same file too large.
    let w = app.call("weigh", &json!({"spool": 1, "gross": 232, "reel": 200})).unwrap();
    assert_eq!(w["left"], 32.0);
    let f = app.call("files", &json!({"printer": p})).unwrap();
    assert_eq!(f["files"][0]["level"], "tight");
    assert!(app.call("events", &json!({"find": "WEIGHED"})).unwrap()[0]["text"].as_str().unwrap().contains("32 g left"));
    let main = app.call("events", &json!({"kind": "main"})).unwrap();
    assert!(!main.as_array().unwrap().is_empty());
    for l in main.as_array().unwrap() {
        assert!(["print", "spool", "warn"].contains(&l["kind"].as_str().unwrap()) && !l["text"].as_str().unwrap().contains(": layer "), "{l}");
    }
    app.call("remove_folder", &json!({"folder": 1})).unwrap();
    assert!(prints.path().join("small.gcode").exists());
}

/// Sending and starting a print: only with the user's consent, only when the printer is free, and only the file that was shown.
#[cfg(unix)]
#[test]
fn new_changed_and_deleted_files_show_by_themselves() {
    let (_s, ports, dir) = setup("");
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    let prints = dir.path().join("prints");
    std::fs::create_dir_all(&prints).unwrap();
    app.call("add_folder", &json!({"path": prints.to_string_lossy()})).unwrap();
    wait(&app, "the first look", |v| v["folders"][0]["checked"].is_i64());
    std::thread::sleep(Duration::from_millis(600));
    let quick = |what: &str, n: usize, before: Value| {
        let t = Instant::now();
        let v = wait(&app, what, |v| v["folders"][0]["files"] == n && v["files_state"] != before);
        assert!(t.elapsed() < Duration::from_secs(5), "{what} took {:?}", t.elapsed());
        v["files_state"].clone()
    };
    let state = app.call("snapshot", &json!({})).unwrap()["files_state"].clone();
    // In a folder that is new as well, written in pieces.
    std::fs::create_dir(prints.join("new set")).unwrap();
    let file = prints.join("new set/part.gcode");
    let body = sim::gcode(20);
    std::fs::write(&file, &body[..body.len() / 2]).unwrap();
    std::thread::sleep(Duration::from_millis(700));
    std::fs::write(&file, &body).unwrap();
    let state = quick("a new file", 1, state);
    // It was read only once it was complete.
    let v = app.call("files", &json!({})).unwrap();
    assert!((v["files"][0]["need"].as_f64().unwrap() - 5.96).abs() < 0.1, "{v:#}");
    // Moved in as a whole, with an old date.
    std::fs::write(dir.path().join("b.gcode"), &body).unwrap();
    std::fs::File::options().write(true).open(dir.path().join("b.gcode")).unwrap().set_modified(std::time::SystemTime::now() - Duration::from_secs(9999)).unwrap();
    std::fs::rename(dir.path().join("b.gcode"), prints.join("b.gcode")).unwrap();
    let state = quick("a moved file", 2, state);
    std::fs::remove_file(&file).unwrap();
    quick("a deleted file", 1, state);
    // Nothing changes any more, also not because the app itself reads the files.
    std::thread::sleep(Duration::from_millis(1500));
    let look = || { let v = app.call("snapshot", &json!({})).unwrap(); (v["files_state"].clone(), v["folders"][0]["checked"].clone()) };
    let before = look();
    std::thread::sleep(Duration::from_millis(2500));
    assert_eq!(look(), before);
    let t = Instant::now();
    app.stop();
    assert!(t.elapsed() < Duration::from_secs(3));
}

#[cfg(unix)]
#[test]
fn a_file_is_set_up_sliced_sent_and_started() {
    use std::os::unix::fs::PermissionsExt;
    let (s, ports, dir) = setup("secretcode");
    let prints = tempfile::tempdir().unwrap();
    let tail = |model: &str| format!("; filament_type = PLA\n; estimated printing time (normal mode) = 1h 2m\n; printer_model = {model}\n; nozzle_temperature = 210\n");
    let gcode = |n: &str, layers, model: &str| std::fs::write(prints.path().join(n), sim::gcode(layers) + &tail(model)).unwrap();
    gcode("done.gcode", 20, "Elegoo Centauri Carbon 2");
    gcode("other.gcode", 20, "Another Printer");
    gcode("big.gcode", 3400, "Elegoo Centauri Carbon 2");
    std::fs::write(prints.path().join("box.stl"), buddy_core::model::cube(20.0)).unwrap();
    // The slicer's stand-in writes the walls it was told into the amount of filament.
    let sl = dir.path().join("slicer");
    for (kind, name, body) in [("machine", "CC2 0.4", json!({"name": "CC2 0.4", "printer_model": "Elegoo Centauri Carbon 2"})), ("process", "Standard", json!({"name": "Standard", "wall_loops": "2"})), ("filament", "PLA", json!({"name": "PLA", "instantiation": "true", "filament_type": ["PLA"], "nozzle_temperature": ["210"]})), ("filament", "Tough PETG @CC2", json!({"name": "Tough PETG @CC2", "filament_density": ["1.27"], "instantiation": "true", "filament_type": ["PETG"], "nozzle_temperature": ["250"], "compatible_printers": ["CC2 0.4"]}))] {
        std::fs::create_dir_all(sl.join("system/Elegoo").join(kind)).unwrap();
        std::fs::write(sl.join("system/Elegoo").join(kind).join(format!("{name}.json")), body.to_string()).unwrap();
    }
    std::fs::write(sl.join("ElegooSlicer.conf"), json!({"presets": {"machine": "CC2 0.4"}, "elegoo_presets": [{"machine": "CC2 0.4", "process": "Standard", "filament": "PLA"}]}).to_string()).unwrap();
    let exe = sl.join("elegoo-slicer.exe");
    std::fs::write(dir.path().join("body"), sim::gcode(20) + &tail("Elegoo Centauri Carbon 2")).unwrap();
    std::fs::write(&exe, format!("#!/bin/sh\n(cat '{}'; grep -o '\"wall_loops\":\"[0-9]*\"' process.json) > out/plate_1.gcode\n", dir.path().join("body").display())).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PRINTER_BUDDY_SLICER_DATA", &sl);
    std::thread::sleep(Duration::from_millis(3100));

    let app = App::start_in_folder(dir.path().join("data").as_path(), ports).unwrap();
    app.call("set_slicer", &json!({"path": exe})).unwrap();
    app.call("add_folder", &json!({"path": prints.path()})).unwrap();
    let p = app.call("add_printer", &json!({"address": "127.0.0.1", "code": "secretcode"})).unwrap();
    app.call("add_spool", &json!({"name": "S", "material": "PLA", "color": "#000", "left": "new", "printer": p})).unwrap();
    wait(&app, "the printer and the files", |v| v["printers"][0]["state"] == "ready" && v["folders"][0]["files"] == 4);
    let path = |n: &str| json!(prints.path().join(n));
    let check = |n: &str| app.call("print_check", &json!({"printer": p, "path": path(n)}));
    let print = |n: &str, c: &Value, more: Value| {
        let mut a = json!({"printer": p, "path": path(n), "ticket": c["ticket"], "clear": true, "level": false});
        a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
        app.call("print", &a)
    };
    let row = |n: &str| app.call("files", &json!({"printer": p})).unwrap()["files"].as_array().unwrap().iter().find(|r| r["name"] == n).unwrap().clone();
    let until = |what: &str, f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed().as_secs() < 20, "still waiting for {what}"); std::thread::sleep(Duration::from_millis(30)); } };
    let starts = || s.sent(|_, st, _, _| st.clone());

    // Without consent, for another printer, or with too little filament nothing is sent.
    let c = check("done.gcode").unwrap();
    assert_eq!((&c["problems"], &c["warnings"], &c["label"]["nozzle"], &c["name"]), (&json!([]), &json!([]), &json!(210), &json!("done.gcode")));
    assert!(print("done.gcode", &c, json!({"clear": false})).unwrap_err().contains("bed"));
    assert!(print("done.gcode", &c, json!({"ticket": "old"})).unwrap_err().contains("changed"));
    let o = check("other.gcode").unwrap();
    assert!(print("other.gcode", &o, json!({})).unwrap_err().contains("Another Printer"));
    let b = check("big.gcode").unwrap();
    assert!(b["short"] == true && print("big.gcode", &b, json!({})).unwrap_err().contains("not last"));
    assert!(check("box.stl").unwrap_err().contains("Slice"));
    assert_eq!((row("done.gcode")["ready"].clone(), row("box.stl")["ready"].clone()), (json!(true), json!(false)));
    s.push(json!({"extruder": {"filament_detected": 0}}));
    until("the sensor", &|| check("done.gcode").unwrap()["problems"].to_string().contains("no filament"));
    s.push(json!({"extruder": {"filament_detected": 1}}));
    s.push(json!({"machine_status": {"status": 10}}));
    until("a busy printer", &|| check("done.gcode").unwrap()["problems"].to_string().contains("homing"));
    assert!(print("done.gcode", &c, json!({})).is_err());
    s.push(json!({"machine_status": {"status": 1}}));
    until("a free printer", &|| check("done.gcode").unwrap()["problems"] == json!([]));
    assert!(starts().is_empty() && s.sent(|f, _, _, _| f.is_empty()));

    // Own settings for one file, sliced and kept for printing.
    let t = app.call("tune", &json!({"path": path("box.stl")})).unwrap();
    assert_eq!((&t["usual"]["tune"]["walls"], &t["set"]["walls"]), (&json!(2), &Value::Null));
    assert!(app.call("set_tune", &json!({"path": path("box.stl"), "tune": {"nozzle": 900}})).is_err());
    app.call("set_tune", &json!({"path": path("box.stl"), "tune": {"walls": 4, "nozzle": 210}})).unwrap();
    until("the slicer", &|| row("box.stl")["ready"] == true);
    assert_eq!((row("box.stl")["sliced"].clone(), row("box.stl")["tuned"].clone()), (json!("yes"), json!(true)));
    let c = check("box.stl").unwrap();
    assert_eq!((&c["name"], &c["problems"]), (&json!("box_PLA_1h2m.gcode"), &json!([])));
    print("box.stl", &c, json!({"timelapse": true, "smooth": true})).unwrap();
    until("the start", &|| starts().len() == 1);
    wait(&app, "the end of sending", |v| v["printers"][0]["sending"].is_null());
    assert_eq!(starts()[0], json!({"storage_media": "local", "filename": "box_PLA_1h2m.gcode", "config": {"delay_video": true, "printer_check": false, "print_layout": "B", "bedlevel_force": false, "slot_map": []}}));
    s.sent(|f, _, _, _| assert!(String::from_utf8_lossy(&f["box_PLA_1h2m.gcode"]).ends_with("\"wall_loops\":\"4\"\n")));
    // Its layers are known from the first moment.
    let s2 = s.clone();
    let printing = std::thread::spawn(move || s2.print("j1", "box_PLA_1h2m.gcode", 20, None, Duration::from_millis(60)));
    wait(&app, "the running print", |v| v["printers"][0]["job"]["exact"] == true);
    assert!(print("done.gcode", &check("done.gcode").unwrap(), json!({})).unwrap_err().contains("printing"));
    printing.join().unwrap();
    wait(&app, "the end", |v| v["printers"][0]["state"] == "ready");

    // Taking the settings back makes the sliced file old.
    app.call("set_tune", &json!({"path": path("box.stl"), "tune": {}})).unwrap();
    until("the second slicing", &|| row("box.stl")["slicing"] == "" && row("box.stl")["ready"] == true && row("box.stl")["tuned"] == false);
    assert!(print("box.stl", &c, json!({})).unwrap_err().contains("changed"));

    // Another filament: its temperatures come with it, and those for the old one go.
    app.call("set_tune", &json!({"path": path("box.stl"), "tune": {"walls": 3, "nozzle": 215}})).unwrap();
    assert_eq!(app.call("filaments", &json!({})).unwrap(), json!([{"name": "PLA", "short": "PLA", "material": "PLA", "own": false, "density": null, "nozzle": 210.0, "bed": null}, {"name": "Tough PETG @CC2", "short": "Tough PETG", "material": "PETG", "own": false, "density": 1.27, "nozzle": 250.0, "bed": null}]));
    let t = app.call("tune", &json!({"path": path("box.stl"), "filament": "Tough PETG @CC2"})).unwrap();
    assert_eq!((&t["usual"]["tune"]["nozzle"], &t["set"]["nozzle"], &t["set"]["walls"], &t["filament"]), (&json!(250), &Value::Null, &json!(3), &json!("PLA")));
    app.call("set_tune", &json!({"path": path("box.stl"), "tune": {"walls": 3, "filament": "Tough PETG @CC2", "nozzle": 250}})).unwrap();
    let set = || app.call("tune", &json!({"path": path("box.stl")})).unwrap()["set"].clone();
    assert_eq!((&set()["filament"], &set()["nozzle"]), (&json!("Tough PETG @CC2"), &Value::Null));
    until("slicing for PETG", &|| row("box.stl")["slicing"] == "" && row("box.stl")["ready"] == true && row("box.stl")["sliced"] == "yes");
    assert!(app.call("set_tune", &json!({"path": path("box.stl"), "tune": {"filament": "Gone"}})).is_err());
    // The one that is used anyway is not a change.
    app.call("set_tune", &json!({"path": path("box.stl"), "tune": {"filament": "PLA"}})).unwrap();
    assert_eq!(set()["filament"], Value::Null);
    until("the slicing for PLA", &|| row("box.stl")["slicing"] == "" && row("box.stl")["ready"] == true && row("box.stl")["tuned"] == false);
    // One filament for all files.
    assert!(app.call("set_filament", &json!({"name": "Gone"})).is_err());
    app.call("set_filament", &json!({"name": "Tough PETG @CC2"})).unwrap();
    until("the new filament", &|| app.call("tune", &json!({"path": path("box.stl")})).unwrap()["filament"] == "Tough PETG @CC2" && row("box.stl")["sliced"] != "yes");
    app.call("set_filament", &json!({"name": ""})).unwrap();
    until("the slicer's filament", &|| app.call("tune", &json!({"path": path("box.stl")})).unwrap()["filament"] == "PLA");

    // Faults are told, and nothing starts.
    let sending = || app.call("snapshot", &json!({})).unwrap()["printers"][0]["sending"].clone();
    let c = check("big.gcode").unwrap();
    for (e, i, why) in [(9004, 0, "not arrive complete"), (1026, 1, "bed has not been measured")] {
        s.sent(|_, _, errors, _| errors[i] = e);
        print("big.gcode", &c, json!({"short": true})).unwrap();
        until(why, &|| sending()["problem"].to_string().contains(why));
        s.sent(|_, _, errors, _| *errors = [0, 0]);
        app.call("print_cancel", &json!({"printer": p})).unwrap();
        assert!(sending().is_null());
    }
    s.sent(|_, _, _, slow| *slow = Duration::from_millis(700));
    print("big.gcode", &c, json!({"short": true})).unwrap();
    assert!(print("big.gcode", &c, json!({"short": true})).unwrap_err().contains("already"));
    app.call("print_cancel", &json!({"printer": p})).unwrap();
    until("the cancelling", &|| sending().is_null());
    assert_eq!(starts().len(), 1);
    // Only the one order was a control message; the refused one is the second.
    assert_eq!(s.methods().iter().filter(|m| **m == 1020).count(), 2);
    assert!(s.methods().iter().all(|m| [1001, 1002, 1036, 1046, 1020].contains(m)));
    app.stop();
}

#[test]
fn the_camera_is_on_only_while_someone_looks() {
    let (s, ports, dir) = setup("123456");
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    let p = app.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
    wait(&app, "a camera", |v| v["printers"][0]["state"] == "ready" && v["printers"][0]["camera"] == true);
    let look = |seen: u64| {
        let b = app.film(p.as_i64().unwrap(), seen).unwrap();
        let text = String::from_utf8_lossy(&b[5..]).into_owned();
        json!({"n": u32::from_le_bytes(b[..4].try_into().unwrap()), "picture": b[4] == 1 && b[5..].starts_with(&[0xff, 0xd8]), "problem": if b[4] == 2 { json!(text) } else { Value::Null }})
    };
    let until = |what: &str, f: &dyn Fn(&Value) -> bool| {
        let start = Instant::now();
        loop {
            let v = look(0);
            if f(&v) {
                return v;
            }
            assert!(start.elapsed() < Duration::from_secs(20), "still waiting for {what}: {}", v["problem"]);
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let quiet = |what: &str, f: &dyn Fn() -> bool| {
        let start = Instant::now();
        while !f() {
            assert!(start.elapsed() < Duration::from_secs(20), "still waiting for {what}: {:?}", s.camera_use(None));
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    assert_eq!(s.camera_use(None), (vec![], 0), "nobody has looked yet");
    let v = until("a picture", &|v| v["picture"] == true);
    until("the next picture", &|x| x["n"].as_u64() > v["n"].as_u64());
    // Asked one after the other, all of about 30 pictures a second arrive.
    let (start, mut seen, mut got) = (Instant::now(), 0, 0);
    while start.elapsed() < Duration::from_secs(2) {
        let v = look(seen);
        seen = v["n"].as_u64().unwrap();
        got += u32::from(v["picture"] == true);
    }
    assert!(got > 40, "only {got} pictures in 2 seconds");
    // Leaving for a moment changes nothing; staying away turns the camera off.
    std::thread::sleep(Duration::from_secs(1));
    look(0);
    let (orders, watching) = s.camera_use(None);
    assert!(orders.iter().all(|on| *on) && watching == 1, "{orders:?} {watching}");
    quiet("the camera to go off", &|| s.camera_use(None).0.last() == Some(&false));
    assert_eq!(s.camera_use(None), ([orders, vec![false]].concat(), 0));

    // Another program has the only place.
    s.camera_use(Some(true));
    let v = until("a reason", &|v| v["problem"].is_string());
    assert!(v["problem"].as_str().unwrap().contains("Another program") && v["picture"] == false, "{v}");
    s.camera_use(Some(false));
    until("a picture again", &|v| v["picture"] == true && v["problem"].is_null());
    // It comes back to watch later, and is not cut off.
    quiet("the app to leave", &|| s.camera_use(None).1 == 0);
    s.camera_use(Some(true));
    std::thread::sleep(Duration::from_secs(9));
    assert_eq!(s.camera_use(None).0.last(), Some(&true));
    s.camera_use(Some(false));

    // Closing the app while the picture shows turns the camera off too, and quickly.
    until("a picture before the end", &|v| v["picture"] == true);
    let start = Instant::now();
    app.stop();
    assert!(start.elapsed() < Duration::from_secs(4), "{:?}", start.elapsed());
    assert_eq!(s.camera_use(None).0.last(), Some(&false));
    assert!(app.film(p.as_i64().unwrap(), 0).is_err());
    assert!(s.methods().iter().all(|m| [1001, 1002, 1036, 1046, 1042].contains(m)));
}

#[test]
fn the_light_is_switched_and_the_printer_has_the_last_word() {
    let (s, ports, dir) = setup("123456");
    let app = App::start_in_folder(dir.path(), ports).unwrap();
    let p = app.call("add_printer", &json!({"address": "127.0.0.1"})).unwrap();
    wait(&app, "a dark printer", |v| v["printers"][0]["state"] == "ready" && v["printers"][0]["light"] == false);
    let light = |on: bool| app.call("light", &json!({"printer": p, "on": on}));
    let state = || app.call("snapshot", &json!({})).unwrap()["printers"][0]["light"].clone();
    light(true).unwrap();
    assert_eq!(state(), true);
    light(false).unwrap();
    assert_eq!(state(), false);
    s.refuse_light(1009);
    let why = light(true).unwrap_err();
    assert!(why.contains("it is busy"), "{why}");
    assert_eq!(state(), false);
    // Switched somewhere else, for example on the printer's own screen.
    s.push(json!({"led": {"status": 1}}));
    wait(&app, "the light", |v| v["printers"][0]["light"] == true);
    app.call("edit_printer", &json!({"printer": p, "link": false})).unwrap();
    wait(&app, "no connection", |v| v["printers"][0]["on"] == false);
    assert!(light(false).unwrap_err().contains("not connected"));
    app.stop();
}

#[test]
fn the_shelf_warns_once_and_outside_the_window() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::start_in_folder(dir.path(), Ports { discovery: 1, ..Default::default() }).unwrap();
    let told = std::sync::Arc::new(std::sync::Mutex::new(Vec::<String>::new()));
    let t = told.clone();
    let _ = app.tell.set(Box::new(move |x| t.lock().unwrap().push(x.into())));
    let call = |n: &str, a: Value| app.call(n, &a).unwrap();
    let add = |more: Value| { let mut a = json!({"name": "PLA Silk Red", "material": "PLA", "variant": "PLA Silk", "density": 1.3, "color": "#d2372f", "left": "new"}); a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); call("add_spool", a) };
    assert_eq!(add(json!({"count": 3})), 1);
    assert!(app.call("add_spool", &json!({"name": "X", "material": "PLA", "color": "#000", "left": "new", "count": 99})).is_err());
    let v = call("snapshot", json!({}));
    assert_eq!((&v["spools"][2]["name"], &v["spools"][2]["density"], &v["stock"][0]["there"], &v["stock"][0]["left"]), (&json!("PLA Silk Red 3"), &json!(1.3), &json!(3), &json!(3000.0)));
    // One line for all of them, also for one that comes later.
    call("set_low", json!({"spool": 2, "low": 2500}));
    call("finish_spool", json!({"spool": 1}));
    assert_eq!(*told.lock().unwrap(), ["PLA Silk Red is low: 2000 g left on 2 spools together"]);
    assert_eq!(add(json!({})), 4);
    let v = call("snapshot", json!({}));
    assert_eq!((&v["stock"][0]["level"], &v["stock"][0]["low"], &v["spools"][3]["id"]), (&json!(""), &json!(2500.0), &json!(1)), "used up at the end");
    call("set", json!({"key": "notify", "value": "off"}));
    call("finish_spool", json!({"spool": 2}));
    assert_eq!(told.lock().unwrap().len(), 1, "only in the log");
    let e = call("events", json!({"kind": "warn"}));
    assert_eq!(e.as_array().unwrap().len(), 2);
    assert!(app.call("set", &json!({"key": "low", "value": "many"})).is_err());
    // A weigh-in that fails leaves no half-made kind of reel behind.
    let n = v["reels"].as_array().unwrap().len();
    let bad = json!({"spool": 3, "gross": 9000, "reel_new": {"name": "Mine", "gross": 1160}});
    assert!(app.call("weigh", &bad).is_err());
    assert_eq!(call("snapshot", json!({}))["reels"].as_array().unwrap().len(), n);
    app.stop();
}

#[test]
fn six_spools_share_what_is_on_their_label() {
    let dir = tempfile::tempdir().unwrap();
    let app = App::start_in_folder(dir.path(), Ports { discovery: 1, ..Default::default() }).unwrap();
    let grey = |more: Value| { let mut a = json!({"name": "ELEGOO PLA Grey", "material": "PLA", "color": "#8b9097", "left": "new", "brand": " ELEGOO ", "maker": "Shenzhen", "batch": "B1", "nozzle": "190 – 230 °C", "bed": "60", "diameter": 1.75, "count": 6}); a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); app.call("add_spool", &a) };
    for bad in [json!({"nozzle": "hot"}), json!({"nozzle": "230-190"}), json!({"bed": "900"}), json!({"diameter": 17.5}), json!({"count": 0})] {
        assert!(grey(bad.clone()).is_err(), "{bad}");
    }
    grey(json!({})).unwrap();
    let see = || app.call("snapshot", &json!({})).unwrap();
    let v = see();
    assert_eq!((v["spools"].as_array().unwrap().len(), &v["stock"][0]["name"], &v["stock"][0]["there"]), (6, &json!("ELEGOO PLA Grey"), &json!(6)), "a refused form adds nothing");
    for s in v["spools"].as_array().unwrap() {
        assert_eq!((&s["brand"], &s["maker"], &s["batch"], &s["nozzle"], &s["bed"]), (&json!("ELEGOO"), &json!("Shenzhen"), &json!("B1"), &json!("190-230"), &json!("60")));
    }
    // One corrected label, for all of them.
    app.call("edit_spool", &json!({"spool": 2, "name": "Second", "material": "PLA", "color": "#8b9097", "brand": "Other", "batch": "B2", "bed": "", "all": true})).unwrap();
    let v = see();
    let of = |k: &str| v["spools"].as_array().unwrap().iter().map(|s| s[k].as_str().unwrap().to_string()).collect::<Vec<_>>();
    assert!(of("brand").iter().all(|b| b == "Other") && of("bed").iter().all(String::is_empty) && of("nozzle").iter().all(|b| b == "190-230"));
    assert_eq!((of("batch").iter().filter(|b| *b == "B2").count(), of("name").iter().filter(|b| *b == "Second").count()), (1, 1));
    // Another brand is another filament. Thick filament is shorter.
    grey(json!({"count": 1, "diameter": 2.85})).unwrap();
    let v = see();
    assert_eq!(v["stock"].as_array().unwrap().len(), 2);
    let m = |id: i64| v["spools"].as_array().unwrap().iter().find(|s| s["id"] == id).unwrap()["metres"].as_f64().unwrap();
    assert!((m(1) / m(7) - (2.85f64 / 1.75).powi(2)).abs() < 1e-6);
    app.stop();
}
