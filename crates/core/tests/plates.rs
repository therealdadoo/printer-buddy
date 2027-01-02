//! Several models on one plate, through the commands of the interface.
#![cfg(unix)]
use buddy_core::app::App;
use buddy_core::model::{self, Fill};
use serde_json::{json, Value};
use std::os::unix::fs::PermissionsExt;
use std::path::Path;
use std::time::{Duration, Instant};

#[test]
fn a_plate_is_put_together_sliced_and_made_again() {
    let dir = tempfile::tempdir().unwrap();
    let (prints, sl, data) = (dir.path().join("prints"), dir.path().join("slicer"), dir.path().join("data"));
    std::fs::create_dir_all(&prints).unwrap();
    std::fs::write(prints.join("a.stl"), model::cube(20.0)).unwrap();
    std::fs::write(prints.join("b.stl"), model::cube(60.0)).unwrap();
    std::fs::write(prints.join("c.step"), "x").unwrap();
    std::fs::write(prints.join("d.gcode"), "; filament_density: 1.24\nM83\n;LAYER_CHANGE\nG1 X1 Y1 E1000\n").unwrap();
    for (kind, name, body) in [("machine", "CC2 0.4", json!({"name": "CC2 0.4", "printer_model": "Elegoo Centauri Carbon 2", "printable_area": ["0x0", "200x0", "200x180", "0x180"], "printable_height": "100"})), ("process", "Standard", json!({"name": "Standard", "support_type": "normal(auto)", "brim_width": "0"})), ("filament", "PLA", json!({"name": "PLA", "filament_type": ["PLA"], "nozzle_temperature": ["210"]}))] {
        std::fs::create_dir_all(sl.join("system/Elegoo").join(kind)).unwrap();
        std::fs::write(sl.join("system/Elegoo").join(kind).join(format!("{name}.json")), body.to_string()).unwrap();
    }
    std::fs::write(sl.join("ElegooSlicer.conf"), json!({"presets": {"machine": "CC2 0.4"}, "elegoo_presets": [{"machine": "CC2 0.4", "process": "Standard", "filament": "PLA"}]}).to_string()).unwrap();
    // The stand-in notes how it was called and keeps the file that it got.
    let (exe, at) = (sl.join("elegoo-slicer.exe"), sl.display());
    std::fs::write(&exe, format!("#!/bin/sh\necho \"$*\" > '{at}/said'; for x; do l=$x; done; cp \"$l\" '{at}/got.3mf'\nprintf '; filament_density: 1.24\\nM83\\n;LAYER_CHANGE\\nG1 X1 Y1 E1000\\n; filament used [g] = 3.00\\n' > out/plate_1.gcode\n")).unwrap();
    std::fs::set_permissions(&exe, std::fs::Permissions::from_mode(0o755)).unwrap();
    std::env::set_var("PRINTER_BUDDY_SLICER_DATA", &sl);
    std::thread::sleep(Duration::from_millis(1600));

    let app = App::start_in_folder(&data, Default::default()).unwrap();
    app.call("set_slicer", &json!({"path": exe})).unwrap();
    app.call("add_folder", &json!({"path": prints})).unwrap();
    let list = || app.call("files", &json!({})).unwrap()["files"].as_array().unwrap().clone();
    let row = |n: &str| list().into_iter().find(|r| r["name"] == n).unwrap_or_default();
    let until = |what: &str, f: &dyn Fn() -> bool| { let t = Instant::now(); while !f() { assert!(t.elapsed().as_secs() < 20, "still waiting for {what}"); std::thread::sleep(Duration::from_millis(30)); } };
    until("the files", &|| !row("a.stl")["box"].is_null() && !row("b.stl")["box"].is_null() && row("c.step")["problem"].is_string());

    let part = |n: &str| json!({"path": prints.join(n), "scale": 100.0, "turn": 0.0, "at": [0.0, 0.0]});
    let look = |items: &Value, more: Value| { let mut a = json!({"items": items}); a.as_object_mut().unwrap().extend(more.as_object().unwrap().clone()); app.call("plate_look", &a) };
    // All at the same place, then arranged. What cannot be a part says why, and does not stop the others.
    let all = json!([part("a.stl"), part("a.stl"), part("b.stl"), part("c.step"), part("d.gcode"), part("gone.stl")]);
    let l = look(&all, json!({})).unwrap();
    assert_eq!((&l["touch"], &l["out"], l["shapes"].as_array().unwrap().len(), &l["items"][1]["shape"]), (&json!([0, 1, 2]), &json!([]), 2, &json!(0)));
    let why = |n: usize| l["items"][n]["problem"].as_str().unwrap().to_string();
    assert!(why(3).contains("STEP") && why(4).contains("Only a model") && why(5).contains("no longer"), "{} {} {}", why(3), why(4), why(5));
    let l = look(&all, json!({"arrange": true, "gap": 5})).unwrap();
    assert_eq!((&l["touch"], &l["out"], &l["left"]), (&json!([]), &json!([]), &json!([])));
    assert_eq!(l["items"][4], look(&all, json!({})).unwrap()["items"][4]);
    // Larger than the plate, and not a place anywhere.
    let mut big = json!([part("a.stl"), part("b.stl")]);
    big[1]["scale"] = json!(400.0);
    // The distance follows the print settings until the user chooses one.
    assert_eq!((&l["gap"], &l["need"], &l["close"]), (&json!(5.0), &json!({"gap": 5.0, "why": null}), &Value::Null));
    let l = look(&json!([]), json!({})).unwrap();
    assert_eq!((&l["gap"], &l["close"]), (&json!(5.0), &Value::Null));
    let l = look(&big, json!({"arrange": true})).unwrap();
    assert_eq!((&l["left"], &l["out"], &l["tall"]), (&json!([1]), &json!([1]), &json!([1])));
    big[1]["scale"] = json!(0.0);
    assert!(look(&big, json!({})).unwrap_err().contains("percent"));
    assert!(look(&json!(vec![part("a.stl"); 201]), json!({})).unwrap_err().contains("200"));
    assert_eq!(app.call("plate_sides", &json!({"path": prints.join("a.stl")})).unwrap().as_array().unwrap().len(), 6);

    let save = |items: &Value, path: Option<&str>, name: &str| app.call("plate_save", &json!({"items": items, "path": path, "name": name, "gap": 5}));
    let good = look(&json!([part("a.stl"), part("a.stl"), part("b.stl")]), json!({"arrange": true})).unwrap()["items"].clone();
    assert!(save(&json!([]), None, "Empty").is_err());
    assert!(save(&all, None, "Mixed").unwrap_err().contains("c.step"));
    assert!(save(&good, None, "../out").is_err());
    assert!(save(&good, Some(prints.join("a.stl").to_str().unwrap()), "").is_err(), "only a plate can be written over");
    let path = save(&good, None, "Set of three").unwrap().as_str().unwrap().to_string();
    // It is in the list at once, and only there: the user's folder is as it was.
    let r = row("Set of three.3mf");
    assert_eq!((&r["folder"], &r["slices"], &r["set"]), (&json!(-1), &json!(true), &json!({"parts": 3, "wrong": null})));
    assert_eq!(std::fs::read_dir(&prints).unwrap().count(), 4);
    assert!(save(&good, None, "set of THREE").unwrap_err().contains("already"));
    assert!(save(&json!([{"path": path, "scale": 100.0, "turn": 0.0, "at": [0.0, 0.0]}]), None, "Plate in a plate").unwrap_err().contains("Only a model"));
    // Sliced like any other file, and nothing is moved.
    app.call("slice", &json!({"path": path})).unwrap();
    until("the slicer", &|| row("Set of three.3mf")["ready"] == true);
    let said = std::fs::read_to_string(sl.join("said")).unwrap();
    assert!(said.contains("--arrange 0") && said.contains("--load-settings"), "{said}");
    // The sizes that there are, and how many parts.
    let sizes = |p: &Path| { let m = model::load(p, "", Fill::default()).unwrap(); let mut s: Vec<_> = model::facts(&m).parts.iter().map(|s| s[0].round()).collect(); s.sort_by(f64::total_cmp); (s, m.parts.len()) };
    assert_eq!(sizes(&sl.join("got.3mf")), (vec![20.0, 60.0], 3));

    // A model changes: the plate is made again, and says that it has to be sliced again.
    std::fs::write(prints.join("a.stl"), model::cube(30.0)).unwrap();
    app.call("rescan", &json!({})).unwrap();
    until("the new plate", &|| row("Set of three.3mf")["sliced"] == "file");
    assert_eq!(sizes(Path::new(&path)), (vec![30.0, 60.0], 3));
    let open = app.call("plate_open", &json!({"path": path})).unwrap();
    assert_eq!((open["items"][2]["at"].clone(), &open["gap"]), (good[2]["at"].clone(), &json!(5.0)));
    // Supports and wide brims need more room, unless the user has chosen a distance.
    for (tune, gap, why) in [(json!({"supports": true}), 12.0, "supports"), (json!({"supports": true, "more": {"support_type": "tree(auto)"}}), 24.0, "supports"), (json!({"brim": "outer_only", "more": {"brim_width": "8"}}), 17.0, "brim")] {
        app.call("set_tune", &json!({"path": path, "tune": tune})).unwrap();
        let l = look(&open["items"], json!({"path": path})).unwrap();
        assert_eq!((&l["gap"], &l["need"]), (&json!(gap), &json!({"gap": gap, "why": why})));
        assert_eq!(look(&open["items"], json!({"path": path, "gap": 3})).unwrap()["gap"], json!(3.0));
    }
    app.call("set_tune", &json!({"path": path, "tune": {}})).unwrap();
    // Moved on top of each other, or off the plate.
    let mut bad = open["items"].clone();
    bad[0]["at"] = bad[1]["at"].clone();
    save(&bad, Some(&path), "").unwrap();
    assert_eq!(row("Set of three.3mf")["set"]["wrong"], "Parts touch each other");

    // All of it is there after a start, also when someone has emptied the folder.
    app.stop();
    drop(app);
    std::fs::remove_file(&path).unwrap();
    let app = App::start_in_folder(&data, Default::default()).unwrap();
    let there = || app.call("files", &json!({})).unwrap()["files"].as_array().unwrap().iter().any(|r| r["path"] == path);
    until("the plate after the start", &|| Path::new(&path).is_file() && there());
    app.call("plate_remove", &json!({"path": path})).unwrap();
    assert!(!there() && !Path::new(&path).exists() && prints.join("a.stl").is_file());
    assert!(app.call("plate_remove", &json!({"path": prints.join("a.stl")})).is_err() && prints.join("a.stl").is_file());
    app.stop();
}
