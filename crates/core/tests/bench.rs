//! The settings that a slicer offers, presets, and the layers of a sliced file, through the commands of the interface.
#![cfg(unix)]
use buddy_core::app::App;
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::time::{Duration, Instant};

const LINES: &str = "SET_PRINT_STATS_INFO CURRENT_LAYER=1\n;TYPE:Outer wall\nG1 X10 Y10 Z0.2 F9000\nG1 X50 Y10 E1\nSET_PRINT_STATS_INFO CURRENT_LAYER=2\nG1 Z0.4\n;TYPE:Sparse infill\nG1 X50 Y40 E1\n";

#[test]
fn settings_presets_and_layers() {
    let dir = tempfile::tempdir().unwrap();
    let (prints, sl) = (dir.path().join("prints"), dir.path().join("slicer"));
    std::fs::create_dir_all(&prints).unwrap();
    for n in ["one.stl", "two.stl"] {
        std::fs::write(prints.join(n), buddy_core::model::cube(20.0)).unwrap();
    }
    for (kind, name, body) in [("machine", "CC2 0.4", json!({"name": "CC2 0.4", "printer_model": "Elegoo Centauri Carbon 2"})), ("process", "Standard", json!({"name": "Standard", "wall_loops": "2", "initial_layer_speed": "50"})), ("filament", "PLA", json!({"name": "PLA", "instantiation": "true", "filament_type": ["PLA"], "nozzle_temperature": ["210"]}))] {
        std::fs::create_dir_all(sl.join("system/Elegoo").join(kind)).unwrap();
        std::fs::write(sl.join("system/Elegoo").join(kind).join(format!("{name}.json")), body.to_string()).unwrap();
    }
    std::fs::write(sl.join("ElegooSlicer.conf"), json!({"presets": {"machine": "CC2 0.4"}, "elegoo_presets": [{"machine": "CC2 0.4", "process": "Standard", "filament": "PLA"}]}).to_string()).unwrap();
    // The stand-in lists three settings, counts how often it is asked, and writes the speed that it was given into the file.
    let exe = sl.join("elegoo-slicer.exe");
    let listed = json!({"sparse_infill_pattern": "grid", "top_shell_layers": "4", "initial_layer_speed": "10", "fan_max_speed": ["90"], "not_in_the_table": "1"});
    std::fs::write(sl.join("all"), listed.to_string()).unwrap();
    std::fs::write(sl.join("lines"), format!("; filament_density: 1.24\nM83\n{LINES}G1 X1 Y1 E1000\n; filament used [g] = 3.00\n")).unwrap();
    let at = sl.display();
    std::fs::write(&exe, format!("#!/bin/sh\ncase \"$*\" in *--export-settings*) echo x >> '{at}/asked'; [ -e '{at}/mute' ] && exit 3; for x; do [ \"$l\" = --export-settings ] && cp '{at}/all' \"$x\"; l=$x; done; exit;; esac\n(cat '{at}/lines'; grep -o '\"initial_layer_speed\":\"[0-9]*\"' process.json) > out/plate_1.gcode\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PRINTER_BUDDY_SLICER_DATA", &sl);
    std::thread::sleep(Duration::from_millis(3100));

    let app = App::start_in_folder(dir.path().join("data").as_path(), Default::default()).unwrap();
    app.call("set_slicer", &json!({"path": exe})).unwrap();
    app.call("add_folder", &json!({"path": prints})).unwrap();
    let path = |n: &str| json!(prints.join(n));
    let row = |n: &str| app.call("files", &json!({})).unwrap()["files"].as_array().unwrap().iter().find(|r| r["name"] == n).cloned().unwrap_or_default();
    let until = |what: &str, f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed().as_secs() < 20, "still waiting for {what}"); std::thread::sleep(Duration::from_millis(30)); } };
    until("the files", &|| row("one.stl")["path"].is_string() && row("two.stl")["path"].is_string());

    // The profile comes before what the slicer holds by itself. What has no name in the table is left out.
    let ask = |n: &str| app.call("options", &json!({"path": path(n)})).unwrap();
    let o = ask("one.stl");
    let value = |o: &Value, k: &str| o["list"].as_array().unwrap().iter().find(|x| x["key"] == k).map(|x| x["value"].clone());
    assert_eq!((value(&o, "initial_layer_speed"), value(&o, "sparse_infill_pattern"), value(&o, "fan_max_speed"), value(&o, "not_in_the_table")), (Some(json!("50")), Some(json!("grid")), Some(json!("90")), None));
    assert_eq!((&o["whole"], &o["idle"]), (&json!(true), &json!(0)));
    ask("two.stl");
    let asked = || std::fs::read_to_string(sl.join("asked")).unwrap().lines().count();
    assert_eq!(asked(), 1, "the slicer is asked once");

    // Wrong values are refused, unchanged ones are left out, and those of another slicer wait.
    let set = |n: &str, more: Value| app.call("set_tune", &json!({"path": path(n), "tune": {"more": more}}));
    assert!(app.call("save_preset", &json!({"path": path("one.stl"), "name": "Slow"})).unwrap_err().contains("no settings"));
    assert!(set("one.stl", json!({"initial_layer_speed": "fast"})).is_err());
    assert!(set("one.stl", json!({"sparse_infill_pattern": "none of these"})).is_err());
    assert!(set("one.stl", json!({"initial_layer_speed": "30\nG28"})).is_err());
    assert!(app.call("layers", &json!({"path": path("one.stl"), "plate": ""})).unwrap_err().contains("sliced first"));
    set("one.stl", json!({"initial_layer_speed": "30", "top_shell_layers": "4", "nobody_knows_this": "1"})).unwrap();
    until("the slicer", &|| row("one.stl")["ready"] == true);
    let saved = |n: &str| app.call("tune", &json!({"path": path(n)})).unwrap()["set"]["more"].clone();
    assert_eq!(saved("one.stl"), json!({"initial_layer_speed": "30"}));

    // A preset for another file. The name is there once, however it is written.
    let call = |c: &str, name: &str| app.call(c, &json!({"path": path("one.stl"), "name": name}));
    call("save_preset", "Slow").unwrap();
    call("save_preset", "slow").unwrap();
    assert!(call("save_preset", &"x".repeat(61)).is_err());
    let all = app.call("presets", &json!({})).unwrap();
    assert_eq!((all.as_array().unwrap().len(), &all[0]["name"], &all[0]["tune"]["more"]), (1, &json!("slow"), &json!({"initial_layer_speed": "30"})));
    call("remove_preset", "slow").unwrap();
    assert_eq!(app.call("presets", &json!({})).unwrap(), json!([]));

    // The layers of the file, until they are closed.
    let l = app.call("layers", &json!({"path": path("one.stl"), "plate": ""})).unwrap();
    assert_eq!((&l["heights"], &l["reach"]), (&json!([0.2, 0.4]), &json!([[1.0, 50.0], [1.0, 40.0]])));
    let first = app.call("layer", &json!({"n": 0})).unwrap();
    assert_eq!(first["lines"], json!([["outer", [1000, 1000, 5000, 1000]]]));
    app.call("layers_close", &json!({})).unwrap();
    assert!(app.call("layer", &json!({"n": 0})).unwrap_err().contains("not open"));

    // A slicer that lists nothing: the settings of its profile are there still.
    std::fs::write(sl.join("mute"), "").unwrap();
    std::fs::File::options().append(true).open(&exe).unwrap().set_modified(std::time::SystemTime::now()).unwrap();
    let o = ask("two.stl");
    assert_eq!((&o["whole"], value(&o, "initial_layer_speed"), value(&o, "fan_max_speed"), asked()), (&json!(false), Some(json!("50")), None, 2));
}
