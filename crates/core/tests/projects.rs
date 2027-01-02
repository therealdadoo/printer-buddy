//! Projects, and what fits on the spool of files that are sliced or not.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/mod.rs"]
mod sim;

use buddy_core::app::{App, Ports};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::time::{Duration, Instant};

/// As ELEGOO Slicer names a plate with several copies of "part".
const FOUR: &str = "ECC2_0.4_part_Elegoo PLA _0.2_1h0m.gcode";

#[test]
fn a_project_says_what_to_print_and_counts_what_was_printed() {
    let s = sim::Sim::start("127.0.0.1", [0; 3], "123456", HashMap::from([("part.gcode".to_string(), sim::gcode(20)), (FOUR.to_string(), sim::gcode(80)), ("Two_Things_PLA_1h2m.gcode".to_string(), sim::gcode(30))]));
    let dir = tempfile::tempdir().unwrap();
    let prints = dir.path().join("prints");
    std::fs::create_dir_all(&prints).unwrap();
    let at = |n: &str| prints.join(n).to_string_lossy().into_owned();
    let line = "; filament_type = PLA\n; estimated printing time (normal mode) = 1h 0m\n";
    std::fs::write(at("part.gcode"), sim::gcode(20) + line).unwrap();
    std::fs::write(at("plinth.gcode"), sim::gcode(400) + line).unwrap();
    std::fs::write(at("hood.gcode"), sim::gcode(300) + &line.replace("PLA", "ABS")).unwrap();
    std::fs::write(at("cube.stl"), buddy_core::model::cube(40.0)).unwrap();
    std::fs::write(at("giant.stl"), buddy_core::model::cube(200.0)).unwrap();
    let app = App::start_in_folder(&dir.path().join("data"), Ports { mqtt: s.mqtt, http: s.http, camera: s.camera, discovery: s.udp }).unwrap();
    let call = |n: &str, a: Value| app.call(n, &a);
    let until = |what: &str, f: &dyn Fn() -> bool| {
        let t = Instant::now();
        while !f() {
            assert!(t.elapsed() < Duration::from_secs(25), "still waiting for {what}: {:#}", call("fitting", json!({"printer": 1})).unwrap());
            std::thread::sleep(Duration::from_millis(50));
        }
    };
    let p = call("add_printer", json!({"address": "127.0.0.1", "code": "123456", "name": "Mine"})).unwrap();
    call("add_folder", json!({"path": prints})).unwrap();
    let fitting = || call("fitting", json!({"printer": p})).unwrap();
    let names = |v: &Value| v["files"].as_array().unwrap().iter().map(|r| r["name"].as_str().unwrap().to_string()).collect::<Vec<_>>();
    until("the shapes", &|| fitting()["all"] == 5 && fitting()["reading"] == 0);
    // Without a spool nothing can fit.
    assert!(names(&fitting()).is_empty() && fitting()["free"].is_null());
    let spool = call("add_spool", json!({"name": "S", "material": "PLA", "color": "#000", "left": "new", "printer": p})).unwrap();
    // The largest first, sliced or not. What is for another material is left out, and what is too much is named.
    let v = fitting();
    assert_eq!(names(&v), ["plinth.gcode", "cube.stl", "part.gcode"], "{v:#}");
    assert_eq!((&v["files"][0]["about"], &v["files"][1]["about"], &v["least"]["name"]), (&json!(false), &json!(true), &json!("giant.stl")));

    // Names are given once, and files are those of the folders.
    let all = json!([{"path": at("part.gcode"), "count": 3}, {"path": at("cube.stl")}, {"path": at("hood.gcode")}]);
    let id = call("project_add", json!({"name": " Lamp ", "files": all})).unwrap();
    assert!(call("project_add", json!({"name": "lamp"})).unwrap_err().contains("already") && call("project_add", json!({"name": " "})).is_err());
    assert!(call("project_files", json!({"project": id, "files": [{"path": "/etc/passwd"}]})).is_err());
    assert_eq!(call("project_files", json!({"project": id, "files": [{"path": at("cube.stl")}, {"path": at("plinth.gcode"), "count": 2}]})).unwrap(), 1);
    call("project_name", json!({"project": id, "name": "Lamp"})).unwrap();
    let project = || call("files", json!({"printer": p})).unwrap()["projects"][0].clone();
    let v = project();
    // The menu of a file asks which projects there are, and which of them have it.
    let has = |n: &str, plate: &str| call("project_list", json!({"path": at(n), "plate": plate})).unwrap();
    assert_eq!(has("part.gcode", ""), json!([{"id": id, "name": "Lamp", "has": true}]));
    assert_eq!((&has("giant.stl", "")[0]["has"], &has("part.gcode", "2")[0]["has"]), (&json!(false), &json!(false)));
    let part = |v: &Value, n: usize| (v["files"][n]["name"].as_str().unwrap().to_string(), v["files"][n]["count"].as_u64().unwrap(), v["files"][n]["done"].as_u64().unwrap());
    assert_eq!((v["name"].as_str(), v["count"].as_u64(), v["done"].as_u64()), (Some("Lamp"), Some(7), Some(0)));
    assert_eq!(part(&v, 0), ("part.gcode".into(), 3, 0));

    // On a spool with little left, the best use is one plinth and what goes beside it, and never more than there is.
    let grams = |n: &str| fitting()["files"].as_array().unwrap().iter().find(|r| r["name"] == n).unwrap()["need"].as_f64().unwrap();
    let (big, small) = (grams("plinth.gcode"), grams("part.gcode"));
    let left = big * 1.03 + small * 2.2 + 6.0 + 5.0;
    call("weigh", json!({"spool": spool, "gross": 200.0 + left, "reel": 200})).unwrap();
    let v = project();
    let taken: f64 = v["set"].as_array().unwrap().iter().map(|x| x["copies"].as_f64().unwrap() * [small, grams("cube.stl"), 0.0, big][x["file"].as_u64().unwrap() as usize]).sum();
    assert!(taken >= big && taken * 1.03 + 5.0 <= left, "{v:#} {left}");
    assert!((v["after"].as_f64().unwrap() - (left - taken)).abs() < 0.01);

    // A finished print counts by itself, a stopped one does not, and nothing counts twice.
    let done = || part(&project(), 0).2;
    s.print("j1", "part.gcode", 20, None, Duration::from_millis(10));
    until("the count", &|| done() == 1);
    call("weigh", json!({"spool": spool, "gross": 1100, "reel": 200})).unwrap();
    assert_eq!(done(), 1);
    let log = call("events", json!({"kind": "print", "find": "counts for"})).unwrap();
    assert!(log[0]["text"].as_str().unwrap().ends_with("part.gcode counts for the project Lamp: 1 of 3 printed"), "{log}");
    call("project_set", json!({"project": id, "path": at("part.gcode"), "done": 3})).unwrap();
    assert!(call("project_set", json!({"project": id, "path": at("part.gcode"), "count": 1000})).is_err());
    assert_eq!(part(&project(), 0), ("part.gcode".into(), 3, 3));

    // Four copies in one print, named by ELEGOO Slicer: seen while it prints, and then counted together.
    call("project_set", json!({"project": id, "path": at("part.gcode"), "done": 1, "count": 9})).unwrap();
    let log_of = || call("events", json!({"kind": "print", "find": "as 4 copies"})).unwrap();
    std::thread::scope(|x| {
        x.spawn(|| s.print("j2", FOUR, 80, None, Duration::from_millis(25)));
        until("the print to be seen", &|| project()["files"][0]["now"] == 4);
        assert_eq!(done(), 1);
    });
    until("four copies", &|| done() == 5);
    assert!(log_of()[0]["text"].as_str().unwrap().ends_with("counts for the project Lamp as 4 copies: 5 of 9 printed") && project()["files"][0]["now"] == 0);
    // Everything on a plate of this app counts, each for itself.
    let one = json!({"path": at("cube.stl"), "scale": 40, "turn": 0, "at": [0, 0]});
    let look = call("plate_look", json!({"items": [one, one, one], "arrange": true})).unwrap();
    call("plate_save", json!({"name": "Two Things", "items": look["items"]})).unwrap();
    call("project_set", json!({"project": id, "path": at("cube.stl"), "count": 5})).unwrap();
    s.print("j3", "Two_Things_PLA_1h2m.gcode", 30, None, Duration::from_millis(10));
    assert_eq!(part(&project(), 1).2, 0);
    s.print("j4", "Two Things_PLA_1h2m.gcode", 30, None, Duration::from_millis(10));
    until("the plate", &|| part(&project(), 1).2 == 3);
    call("project_set", json!({"project": id, "path": at("cube.stl"), "count": 1, "done": 0})).unwrap();
    call("project_set", json!({"project": id, "path": at("part.gcode"), "count": 3, "done": 3})).unwrap();

    // One that is moved away stays in the project, and says so. Prints that are done leave the Dashboard.
    std::fs::remove_file(at("plinth.gcode")).unwrap();
    call("rescan", json!({})).unwrap();
    until("the missing file", &|| project()["files"][3]["there"] == false);
    assert_eq!((project()["unknown"].as_u64(), &fitting()["projects"][0]["files"][3]["row"]), (Some(2), &Value::Null));
    call("project_drop", json!({"project": id, "path": at("plinth.gcode")})).unwrap();
    for n in ["cube.stl", "hood.gcode"] {
        call("project_set", json!({"project": id, "path": at(n), "done": 1})).unwrap();
    }
    assert!(fitting()["projects"].as_array().unwrap().is_empty() && project()["done"] == 5);

    // What is printed for a project is no longer offered among all files either.
    assert!(!names(&fitting()).contains(&"part.gcode".to_string()) && !names(&fitting()).contains(&"cube.stl".to_string()));

    // Files that belong together are counted together.
    call("project_needs", json!({"project": id, "path": at("cube.stl"), "needs": [{"path": at("part.gcode"), "each": 4}]})).unwrap();
    assert!(call("project_needs", json!({"project": id, "path": at("part.gcode"), "needs": [{"path": at("cube.stl"), "each": 1}]})).unwrap_err().contains("circle"));
    assert!(call("project_needs", json!({"project": id, "path": at("cube.stl"), "needs": [{"path": at("cube.stl"), "each": 1}]})).is_err());
    assert_eq!(project()["files"][1]["needs"], json!([{"file": 0, "each": 4}]));
    assert_eq!(call("project_set", json!({"project": id, "path": at("cube.stl"), "count": 2})).unwrap(), json!([{"file": 0, "from": 3, "to": 7}]));
    assert_eq!((part(&project(), 0).1, part(&project(), 1).1), (7, 2));
    call("project_set", json!({"project": id, "path": at("cube.stl"), "count": 1})).unwrap();
    assert_eq!(part(&project(), 0), ("part.gcode".into(), 3, 3));

    // It is all there after a restart, and what was counted stays counted.
    app.stop();
    let app = App::start_in_folder(&dir.path().join("data"), Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap();
    let v = app.call("files", &json!({"printer": p})).unwrap()["projects"][0].clone();
    assert_eq!((v["name"].as_str(), part(&v, 0).2), (Some("Lamp"), 3));
    let text = app.call("report", &json!({})).unwrap()["text"].as_str().unwrap().to_string();
    assert!(text.contains("      1  projects") && !text.contains("Lamp"), "{text}");
    app.call("project_remove", &json!({"project": id})).unwrap();
    assert!(app.call("files", &json!({"printer": p})).unwrap()["projects"].as_array().unwrap().is_empty());
    app.stop();
}
