//! Finds the chosen settings of Bambu Studio and slices with them. The program is a small stand-in, or the
//! real one: BUDDY_REAL_BAMBU=/path/bambu-studio BUDDY_BAMBU_PROFILES=/path/resources/profiles
//! One test also needs Orca Slicer; see slicer.rs.
#![cfg(unix)]
use buddy_core::slicer::{choose, filaments, label, machines, profile, project_for, slice, usual, with_filament, Make, Slicer, Tune};
use serde_json::{json, Value};
use std::os::unix::fs::symlink;
use std::path::{Path, PathBuf};
use std::{env, fs};

fn put(p: PathBuf, v: Value) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, v.to_string()).unwrap();
}

/// What Bambu Studio 2.5 writes when it closes, as far as it matters here.
fn note(d: &Path, machine: &str, process: &str, filament: &str, plates: Value) {
    put(d.join("BambuStudio.conf"), json!({"app": {"curr_bed_type": "4", "preset_folder": ""}, "header": "BambuStudio 02.05.00.66",
        "models": [{"vendor": "BBL", "model": "Bambu Lab A1", "nozzle_diameter": "0.2;0.4"}, {"vendor": "BBL", "model": "Bambu Lab P1S", "nozzle_diameter": "0.4"}],
        "presets": {"machine": machine, "process": process, "filaments": [filament, "Another"]}, "user_bed_type_list": plates}));
}

fn small(d: &Path) -> Slicer {
    let bbl = d.join("system/BBL");
    // Another maker has settings of the same name.
    put(d.join("system/Anker/filament/Generic PLA.json"), json!({"name": "Generic PLA", "instantiation": "true", "filament_type": ["PLA"], "filament_density": ["9"]}));
    put(bbl.join("machine/common.json"), json!({"name": "common", "machine_start_gcode": "G28", "machine_end_gcode": "M84", "nozzle_diameter": ["0.4"]}));
    put(bbl.join("machine/A1 start.json"), json!({"name": "A1 start", "instantiation": "false", "machine_start_gcode": "G28 ; A1"}));
    for (model, process) in [("Bambu Lab A1", "Standard @A1"), ("Bambu Lab P1S", "Standard @P1S")] {
        put(bbl.join(format!("machine/{model}.json")), json!({"type": "machine_model", "name": model, "default_bed_type": "Textured PEI Plate"}));
        put(bbl.join(format!("machine/{model} 0.4 nozzle.json")), json!({"name": format!("{model} 0.4 nozzle"), "inherits": "common", "instantiation": "true", "printer_model": model,
            "default_print_profile": process, "default_filament_profile": ["Generic PLA"], "include": if model.ends_with("A1") { json!(["A1 start"]) } else { json!([]) }}));
        put(bbl.join(format!("process/{process}.json")), json!({"name": process, "layer_height": "0.2"}));
    }
    put(bbl.join("process/Strong @A1.json"), json!({"name": "Strong @A1", "inherits": "Standard @A1", "wall_loops": "6"}));
    put(bbl.join("filament/Generic PLA.json"), json!({"name": "Generic PLA", "instantiation": "true", "filament_type": ["PLA"], "filament_density": ["1.24"], "textured_plate_temp": ["55"], "supertack_plate_temp": ["40"]}));
    put(bbl.join("filament/Support For PLA-PETG @base.json"), json!({"name": "Support For PLA/PETG @base", "instantiation": "false", "filament_type": ["PLA-S"], "filament_density": ["1.3"]}));
    put(bbl.join("filament/Support For PLA-PETG @A1.json"), json!({"name": "Support For PLA/PETG @A1", "inherits": "Support For PLA/PETG @base", "instantiation": "true", "compatible_printers": ["Bambu Lab A1 0.4 nozzle"]}));
    Slicer { make: Make::Bambu, exe: "x".into(), data: d.into() }
}

#[test]
fn what_is_chosen_in_bambu_studio_is_used() {
    let d = tempfile::tempdir().unwrap();
    let s = small(d.path());
    assert_eq!(profile(&s, &[]).unwrap_err(), "Open Bambu Studio once and choose your printer, so that its settings exist.");
    note(d.path(), "Bambu Lab A1 0.4 nozzle", "Strong @A1", "Generic PLA", json!({}));
    let p = profile(&s, &[]).unwrap();
    assert_eq!(p.names(), ["Bambu Lab A1 0.4 nozzle", "Strong @A1", "Generic PLA"]);
    assert_eq!((&p.process["wall_loops"], &p.filament["filament_density"][0]), (&json!("6"), &json!("1.24")), "the settings of the printer's maker");
    assert_eq!((&p.machine["machine_start_gcode"], &p.machine["machine_end_gcode"]), (&json!("G28 ; A1"), &json!("M84")), "the start code is in a file of its own");
    assert!(p.machine.get("include").is_none() && p.machine["name"] == "Bambu Lab A1 0.4 nozzle");
    assert_eq!(p.process["curr_bed_type"], "Textured PEI Plate", "the one that the printer comes with");
    note(d.path(), "Bambu Lab A1 0.4 nozzle", "Strong @A1", "Generic PLA", json!({"Bambu Lab A1 0.4 nozzle": "Supertack Plate"}));
    let p = profile(&s, &[]).unwrap();
    assert_eq!(usual(&s, &p, Path::new("a.stl"), None).unwrap().tune.bed, Some(40));
    // Print and filament are only noted for the printer that is chosen now.
    let (p, sure) = choose(&s, &["P1S".into()], None).unwrap();
    assert_eq!((p.names(), sure, &p.process["curr_bed_type"]), (["Bambu Lab P1S 0.4 nozzle".into(), "Standard @P1S".into(), "Generic PLA".into()], true, &json!("Textured PEI Plate")));
    assert_eq!(machines(&s), ["Bambu Lab A1 0.4 nozzle", "Bambu Lab P1S 0.4 nozzle"]);
    // A part that is missing: no print without the start code.
    fs::remove_file(d.path().join("system/BBL/machine/A1 start.json")).unwrap();
    assert_eq!(profile(&s, &[]).unwrap_err(), "The settings \"A1 start\" of Bambu Studio cannot be found.");
}

#[test]
fn a_name_with_a_stroke_is_found() {
    let d = tempfile::tempdir().unwrap();
    let s = small(d.path());
    let name = "Support For PLA/PETG @A1";
    note(d.path(), "Bambu Lab A1 0.4 nozzle", "Strong @A1", name, json!({}));
    let p = profile(&s, &[]).unwrap();
    assert_eq!((p.names()[2].as_str(), &p.filament["filament_density"][0]), (name, &json!("1.3")));
    let all = filaments(&s, &p);
    assert_eq!(all.iter().map(|f| (f.name.as_str(), f.density)).collect::<Vec<_>>(), [("Generic PLA", Some(1.24)), (name, Some(1.3))]);
    assert!(with_filament(&s, profile(&s, &[]).unwrap(), name).is_ok());
    for bad in ["../../x", "/etc/passwd", "a/b"] {
        assert!(with_filament(&s, profile(&s, &[]).unwrap(), bad).is_err(), "{bad}");
    }
}

fn real(d: &Path) -> Option<Slicer> {
    symlink(env::var_os("BUDDY_BAMBU_PROFILES")?, d.join("system")).unwrap();
    Some(Slicer { make: Make::Bambu, exe: env::var_os("BUDDY_REAL_BAMBU")?.into(), data: d.into() })
}

/// Every printer of Bambu Lab, with the settings that it comes with.
#[test]
fn a_real_bambu_studio_slices_for_every_printer() {
    let d = tempfile::tempdir().unwrap();
    let Some(s) = real(d.path()) else { return };
    let cube = d.path().join("cube.stl");
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    let mut all: Vec<String> = fs::read_dir(d.path().join("system/BBL/machine")).unwrap().flatten().map(|x| x.file_name().to_string_lossy().trim_end_matches(".json").to_string()).filter(|n| n.ends_with(" nozzle")).collect();
    all.sort();
    note(d.path(), &all[0], "", "", json!({}));
    let next = std::sync::atomic::AtomicUsize::new(0);
    let bad = std::sync::Mutex::new(Vec::new());
    std::thread::scope(|x| for k in 0..4 {
        let (all, next, bad, s, d, cube) = (&all, &next, &bad, &s, d.path(), &cube);
        x.spawn(move || while let Some(n) = all.get(next.fetch_add(1, std::sync::atomic::Ordering::Relaxed)) {
            let keep = d.join(format!("kept{k}.gcode"));
            let one = || -> Result<String, String> {
                let p = choose(s, &[], Some(n))?.0;
                let r = slice(s, &p, cube, &Tune::default(), &d.join(format!("work{k}")), Some(&keep), &|| false)?;
                let t = fs::read_to_string(&keep).unwrap();
                let start = p.machine["machine_start_gcode"].as_str().unwrap_or("");
                // A line of the start code without anything to fill in.
                let line = start.lines().find(|l| l.len() > 3 && !l.contains(['{', '[', ';'])).ok_or("no start code")?;
                if !t.contains(line) { return Err(format!("no {line}")) }
                let l = label(&keep).unwrap();
                if l.printer.as_deref() != p.machine["printer_model"].as_str() || l.plate.as_deref() != p.process["curr_bed_type"].as_str() || l.bed.is_none_or(|b| b == 0) { return Err(format!("{l:?}")) }
                Ok(format!("{:?} g, {:?} s, {:?} in {:.1} s", r.info.grams(), r.info.time_s, l, r.took_s))
            };
            match one() { Ok(t) => println!("{n}: {t}"), Err(why) => bad.lock().unwrap().push(format!("{n}: {why}")) }
        });
    });
    let bad = bad.into_inner().unwrap();
    assert!(bad.is_empty(), "{} of {}:\n{}", bad.len(), all.len(), bad.join("\n"));
}

/// The settings for one file, and the project for the window of Bambu Studio.
#[test]
fn a_real_bambu_studio_takes_the_settings_of_a_file() {
    let d = tempfile::tempdir().unwrap();
    let Some(s) = real(d.path()) else { return };
    let cube = d.path().join("cube.stl");
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    put(d.path().join("user/default/process/Mine.json"), json!({"name": "Mine", "from": "User", "inherits": "0.20mm Standard @BBL A1", "wall_loops": "4", "version": "2.5.0.0"}));
    note(d.path(), "Bambu Lab A1 0.4 nozzle", "Mine", "Generic PETG @BBL A1", json!({"Bambu Lab A1 0.4 nozzle": "High Temp Plate"}));
    let p = profile(&s, &[]).unwrap();
    let (work, keep) = (d.path().join("work"), d.path().join("kept.gcode"));
    let has = |k: &str, v: &str| { let t = fs::read_to_string(&keep).unwrap(); let l = t.lines().find(|l| l.starts_with(&format!("; {k} = "))).unwrap_or("none").to_string(); assert!(l.split(" = ").nth(1).is_some_and(|x| x.split(',').next() == Some(v)), "{k}: {l}, not {v}") };
    slice(&s, &p, &cube, &Tune::default(), &work, Some(&keep), &|| false).unwrap();
    for (k, v) in [("wall_loops", "4"), ("curr_bed_type", "High Temp Plate"), ("filament_type", "PETG")] { has(k, v) }
    let t = Tune { nozzle: Some(245), bed: Some(75), walls: Some(3), infill: Some(100), supports: Some(true), brim: Some("no_brim".into()), layer: Some(0.16), ..Tune::default() };
    slice(&s, &p, &cube, &t, &work, Some(&keep), &|| false).unwrap();
    for (k, v) in [("wall_loops", "3"), ("nozzle_temperature", "245"), ("hot_plate_temp", "75"), ("sparse_infill_density", "100%"), ("enable_support", "1"), ("brim_type", "no_brim"), ("layer_height", "0.16")] { has(k, v) }
    // The project that it opens is sliced in the same way.
    let to = d.path().join("cube.3mf");
    project_for(&s, &p, &cube, &t, &work, &to, &|| false).unwrap();
    let r = slice(&s, &p, &to, &Tune::default(), &work, Some(&keep), &|| false).unwrap();
    assert!(r.own, "its own printer");
    for (k, v) in [("wall_loops", "3"), ("nozzle_temperature", "245"), ("hot_plate_temp", "75")] { has(k, v) }
    // And another change on top.
    slice(&s, &p, &to, &Tune { walls: Some(2), filament: Some("Bambu PLA Basic @BBL A1".into()), ..Tune::default() }, &work, Some(&keep), &|| false).unwrap();
    for (k, v) in [("wall_loops", "2"), ("filament_type", "PLA")] { has(k, v) }
}

/// Orca Slicer has other words for some choices. Bambu Studio would take its usual one for them in silence.
#[test]
fn a_project_of_orca_slicer_keeps_its_choices() {
    let (Some(exe), Some(profiles)) = (env::var_os("BUDDY_REAL_SLICER"), env::var_os("BUDDY_REAL_PROFILES")) else { return };
    let (o, d) = (tempfile::tempdir().unwrap(), tempfile::tempdir().unwrap());
    let Some(s) = real(d.path()) else { return };
    symlink(profiles, o.path().join("system")).unwrap();
    let m = "Elegoo Centauri Carbon 2 0.4 nozzle";
    put(o.path().join("OrcaSlicer.conf"), json!({"presets": {"machine": m}, "orca_presets": [{"machine": m, "process": "0.20mm Standard @Elegoo CC2 0.4 nozzle", "filament": "Elegoo PLA @ECC2"}]}));
    let orca = Slicer { make: Make::Orca, exe: exe.into(), data: o.path().into() };
    let (cube, to) = (o.path().join("cube.stl"), o.path().join("cube.3mf"));
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    let t = Tune { walls: Some(5), more: [("sparse_infill_pattern".to_string(), "rectilinear".to_string())].into(), ..Tune::default() };
    project_for(&orca, &profile(&orca, &[]).unwrap(), &cube, &t, &o.path().join("work"), &to, &|| false).unwrap();
    note(d.path(), "Bambu Lab A1 0.4 nozzle", "0.20mm Standard @BBL A1", "Generic PLA @BBL A1", json!({}));
    let began = std::time::Instant::now();
    let p = profile(&s, &[]).unwrap();
    println!("read the settings in {:?}", began.elapsed());
    let keep = d.path().join("kept.gcode");
    let r = slice(&s, &p, &to, &Tune::default(), &d.path().join("work"), Some(&keep), &|| false).unwrap();
    let g = fs::read_to_string(&keep).unwrap();
    assert!(r.mixed && g.contains("\n; wall_loops = 5\n") && g.contains("\n; sparse_infill_pattern = zig-zag\n"));
}
