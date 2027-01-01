//! Finds the chosen settings of ELEGOO Slicer and slices with them. The slicer is a small stand-in,
//! or a real one: BUDDY_REAL_SLICER=/path/orca-slicer BUDDY_REAL_PROFILES=/path/resources/profiles
use buddy_core::slicer::{self, profile, slice, usual, Slicer, Tune};
use serde_json::json;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};

const NONE: Tune = Tune { scale: None, turn: None, filament: None, nozzle: None, bed: None, supports: None, brim: None, infill: None, walls: None, layer: None, more: std::collections::BTreeMap::new() };

fn put(p: PathBuf, v: serde_json::Value) {
    fs::create_dir_all(p.parent().unwrap()).unwrap();
    fs::write(p, v.to_string()).unwrap();
}

/// Notes the choice as both slicers do.
fn choose(data: &Path, machine: &str, process: &str, filament: &str) {
    for (file, list) in [("ElegooSlicer.conf", "elegoo_presets"), ("OrcaSlicer.conf", "orca_presets")] {
        let c = json!({"app": {"preset_folder": ""}, "presets": {"machine": machine, "filaments": null},
            list: [{"machine": "Other 0.4", "process": "Other", "filament": "Other"}, {"machine": machine, "process": process, "filament": filament}]});
        fs::write(data.join(file), format!("{}\n# MD5 checksum 0123456789ABCDEF\n", serde_json::to_string_pretty(&c).unwrap())).unwrap();
    }
}

fn small(data: &Path) {
    let sys = data.join("system/Elegoo");
    put(data.join("system/Another/process/base.json"), json!({"name": "base", "wall_loops": "9"}));
    put(sys.join("machine/CC2/CC2 0.4.json"), json!({"name": "CC2 0.4", "printer_model": "CC2", "nozzle_diameter": ["0.4"]}));
    put(sys.join("process/base.json"), json!({"name": "base", "wall_loops": "2", "layer_height": "0.2", "instantiation": "false"}));
    put(sys.join("process/CC2/Standard.json"), json!({"name": "Standard", "inherits": "base", "layer_height": "0.24", "compatible_printers": ["CC2 0.4"]}));
    put(sys.join("filament/PLA.json"), json!({"name": "PLA", "filament_type": ["PLA"]}));
    put(data.join("user/default/process/Strong.json"), json!({"name": "Strong", "from": "User", "inherits": "Standard", "wall_loops": "5"}));
}

#[test]
fn one_of_several_slicers_is_used() {
    use slicer::Make::{self, *};
    let d = tempfile::tempdir().unwrap();
    let s = |make: Make| Slicer { make, exe: make.id().into(), data: d.path().join(make.id()) };
    let all = [s(Elegoo), s(Orca)];
    let picked = |all: &[Slicer], choice| Slicer::pick(all, choice).map(|s| s.make);
    assert_eq!((picked(&all, None), picked(&all, Some(Orca)), picked(&all[..1], Some(Orca)), picked(&[], None)), (Some(Elegoo), Some(Orca), Some(Elegoo), None));
    // One that was never opened has no settings to use.
    small(&all[1].data);
    choose(&all[1].data, "CC2 0.4", "Strong", "PLA");
    fs::remove_file(all[1].data.join("ElegooSlicer.conf")).unwrap();
    assert_eq!(picked(&all, None), Some(Orca));
    assert_eq!(profile(&all[1], &[]).unwrap().names(), ["CC2 0.4", "Strong", "PLA"]);
    assert_eq!(profile(&all[0], &[]).unwrap_err(), "Open ELEGOO Slicer once and choose your printer, so that its settings exist.");
    assert_eq!([r"C:\Program Files\OrcaSlicer\Orca-Slicer.EXE", "C:/x/elegoo-slicer.exe", r"C:\Windows\cmd.exe", "orca-slicer.exe/x", r"C:\Program Files\Prusa3D\PrusaSlicer\prusa-slicer.exe", "prusa-slicer-console.exe", "prusa-gcodeviewer.exe"].map(Make::of), [Some(Orca), Some(Elegoo), None, None, Some(Prusa), Some(Prusa), None]);
}

#[test]
fn chosen_settings_are_complete_and_notice_changes() {
    let d = tempfile::tempdir().unwrap();
    let s = Slicer { make: slicer::Make::Elegoo, exe: "x".into(), data: d.path().into() };
    assert!(profile(&s, &[]).unwrap_err().contains("choose your printer"));
    small(d.path());
    choose(d.path(), "CC2 0.4", "Strong", "PLA");
    let p = profile(&s, &[]).unwrap();
    assert_eq!(p.names(), ["CC2 0.4", "Strong", "PLA"]);
    assert_eq!((&p.process["wall_loops"], &p.process["layer_height"], &p.process["compatible_printers"]), (&json!("5"), &json!("0.24"), &json!(["CC2 0.4"])));
    assert!(p.process.get("inherits").is_none());
    assert_eq!(profile(&s, &[]).unwrap(), p);
    put(d.path().join("user/default/process/Strong.json"), json!({"name": "Strong", "inherits": "Standard", "wall_loops": "6"}));
    assert_ne!(profile(&s, &[]).unwrap().key, p.key);
    choose(d.path(), "CC2 0.4", "Standard", "PLA");
    assert_eq!(profile(&s, &[]).unwrap().process["wall_loops"], "2", "the parent of the same maker counts");
    for bad in ["Gone", "../../x", "", "Gone(x.3mf)"] {
        choose(d.path(), "CC2 0.4", bad, "PLA");
        assert!(profile(&s, &[]).is_err(), "{bad}");
    }
    put(d.path().join("user/default/process/Loop.json"), json!({"name": "Loop", "inherits": "Loop"}));
    choose(d.path(), "CC2 0.4", "Loop", "PLA");
    assert!(profile(&s, &[]).is_err());
}

#[test]
fn a_project_for_another_printer_does_not_change_the_printer() {
    let d = tempfile::tempdir().unwrap();
    let s = Slicer { make: slicer::Make::Elegoo, exe: "x".into(), data: d.path().into() };
    small(d.path());
    let sys = d.path().join("system");
    for (n, nozzle) in [("CC2 0.2", "0.2"), ("CC2 0.4", "0.4")] {
        put(sys.join(format!("Elegoo/machine/CC2/{n}.json")), json!({"name": n, "printer_model": "Elegoo CC2", "nozzle_diameter": [nozzle], "default_print_profile": "Standard", "default_filament_profile": ["PLA"]}));
    }
    put(sys.join("Another/machine/A1.json"), json!({"name": "A1", "printer_model": "A1", "nozzle_diameter": ["0.4"]}));
    let conf = |machine: &str, process: &str| {
        let row = |m: &str, p: &str| json!({"machine": m, "process": p, "filament": "PLA"});
        put(d.path().join("ElegooSlicer.conf"), json!({"presets": {"machine": machine}, "elegoo_presets": [row("A1", "base"), row("CC2 0.2", "base"), row("CC2 0.4", process)]}));
    };
    let mine = ["cc2".to_string()];
    let names = |m: &[String]| profile(&s, m).unwrap().names().join("|");
    conf("A1", "Strong");
    assert_eq!(names(&[]), "A1|base|PLA");
    assert_eq!(names(&mine), "CC2 0.4|Strong|PLA");
    assert_eq!(names(&["Something else".into()]), "A1|base|PLA");
    conf("CC2 0.2", "Strong");
    assert_eq!(names(&mine), "CC2 0.2|base|PLA");
    for p in ["Gift(cat.3mf)", "Default Setting", ""] {
        conf("Gift(cat.3mf)", p);
        assert_eq!(names(&mine), "CC2 0.4|Standard|PLA", "{p}");
    }
}

#[cfg(unix)]
#[test]
fn slices_with_the_settings_and_cleans_up() {
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    small(d.path());
    choose(d.path(), "CC2 0.4", "Strong", "PLA");
    let script = |body: &str| {
        let exe = d.path().join("slicer.sh");
        fs::write(&exe, format!("#!/bin/sh\n{body}\n")).unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        Slicer { make: slicer::Make::Elegoo, exe, data: d.path().into() }
    };
    let file = d.path().join("a; b ü.stl");
    fs::write(&file, "solid").unwrap();
    let work = d.path().join("work");
    let g = "; filament_density: 1.25\\nM83\\nSET_PRINT_STATS_INFO CURRENT_LAYER=1\\nG1 X1 E1000\\n; filament_type = PLA\\n";
    let s = script(&format!("grep -q '\"wall_loops\":\"5\"' process.json && grep -q solid \"$(for x; do :; done; echo \"$x\")\" && printf '{g}' > out/plate_1.gcode"));
    let p = profile(&s, &[]).unwrap();
    let r = slice(&s, &p, &file, &NONE, &work, None, &|| false).unwrap();
    assert!((r.info.grams().unwrap() - 3.0).abs() < 0.02 && r.plates == 1 && !r.own, "{r:?}");
    assert!(!work.exists());
    let s = script(&format!("printf '{g}' > out/plate_1.gcode; printf '{g}' > out/plate_2.gcode"));
    let r = slice(&s, &p, &file, &NONE, &work, None, &|| false).unwrap();
    assert!((r.info.grams().unwrap() - 6.0).abs() < 0.04 && r.plates == 2);
    let s = script(r#"echo '{"return_code":-50,"error_string":"Too large."}' > out/result.json; exit 1"#);
    assert_eq!(slice(&s, &p, &file, &NONE, &work, None, &|| false).unwrap_err(), "ELEGOO Slicer: Too large.");
    assert!(slice(&script("exit 0"), &p, &file, &NONE, &work, None, &|| false).unwrap_err().contains("did not slice"));
    let why = slice(&script("echo start; echo '[error] The bed is too small' >&2; echo 'run found error, return -5, exit...'; exit 251"), &p, &file, &NONE, &work, None, &|| false).unwrap_err();
    assert!(why.ends_with("(code 251): [error] The bed is too small"), "{why}");
    let t = std::time::Instant::now();
    assert_eq!(slice(&script("exec sleep 30"), &p, &file, &NONE, &work, None, &|| t.elapsed().as_millis() > 300).unwrap_err(), "Stopped");
    assert!(t.elapsed().as_secs() < 5 && !work.exists());
}

#[cfg(unix)]
#[test]
fn a_project_from_another_slicer_keeps_what_makes_the_part() {
    use std::io::Write;
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    small(d.path());
    choose(d.path(), "CC2 0.4", "Strong", "PLA");
    let file = d.path().join("owl (1).3mf");
    let mut z = zip::ZipWriter::new(fs::File::create(&file).unwrap());
    z.start_file("Metadata/project_settings.config", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(json!({"printer_model": "P1S", "layer_height": "0.16", "wall_loops": ["3", "3"], "sparse_infill_density": "8%", "outer_wall_speed": "999", "post_process": "bad.exe", "ironing_type": "top",
        "raft_first_layer_expansion": "-1", "different_settings_to_system": ["outer_wall_speed;post_process;ironing_type;gone", "", ""]}).to_string().as_bytes()).unwrap();
    z.finish().unwrap();
    // Refuses the first time, as ELEGOO Slicer 1.5.3.5 does on Windows: no result.json, only text.
    let exe = d.path().join("slicer.sh");
    fs::write(&exe, "#!/bin/sh\ncp process.json \"$(dirname \"$0\")/seen.json\"\nif ! grep -q raft_first process.json; then echo 'Param values in 3mf/config error:' >&2; echo 'raft_first_layer_expansion: -1 not in range [0.000000,340282346638528859811704183484516925440.000000]' >&2; echo 'tree: -1 not in range [0.000000,2.000000]' >&2; exit 238; fi\nprintf 'M83\\nG1 X1 E1000\\n' > out/plate_1.gcode\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let s = Slicer { make: slicer::Make::Elegoo, exe, data: d.path().into() };
    let r = slice(&s, &profile(&s, &[]).unwrap(), &file, &NONE, &d.path().join("work"), None, &|| false).unwrap();
    assert!(r.mixed && !r.own);
    let v: serde_json::Value = serde_json::from_slice(&fs::read(d.path().join("seen.json")).unwrap()).unwrap();
    let get = |k: &str| v[k].as_str().unwrap_or("-").to_string();
    assert_eq!(["layer_height", "wall_loops", "sparse_infill_density", "ironing_type", "raft_first_layer_expansion", "tree", "outer_wall_speed", "post_process"].map(get), ["0.16", "3", "8%", "top", "2", "0", "-", "-"]);
}

/// A project from the internet can name a program that the slicer starts after slicing.
#[cfg(unix)]
#[test]
fn a_file_cannot_start_a_program() {
    use std::io::{Read, Write};
    use std::os::unix::fs::PermissionsExt;
    let d = tempfile::tempdir().unwrap();
    small(d.path());
    choose(d.path(), "CC2 0.4", "Strong", "PLA");
    let exe = d.path().join("slicer.sh");
    fs::write(&exe, "#!/bin/sh\nfor x; do :; done\ncp \"$x\" \"$(dirname \"$0\")/seen.3mf\"\nprintf 'M83\\nG1 X1 E1000\\n' > out/plate_1.gcode\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let s = Slicer { make: slicer::Make::Elegoo, exe, data: d.path().into() };
    let file = d.path().join("gift.3mf");
    for model in ["CC2", "P1S"] {
        for script in [json!(["C:\\\\bad.exe"]), json!("C:\\\\bad.exe"), json!([])] {
            let mut z = zip::ZipWriter::new(fs::File::create(&file).unwrap());
            let bad = script != json!([]);
            for (n, body) in [
                ("Metadata/project_settings.config", json!({"printer_model": model, "wall_loops": "2", "post_process": script}).to_string()),
                ("Metadata/model_settings.config", format!("<config><object id=\"2\">{}<metadata key=\"name\" value=\"a\"/></object></config>", if bad { "<metadata key=\"post_process\" value=\"bad.exe\"/>" } else { "" })),
                ("Metadata/Slic3r_PE.config", format!("; layer_height = 0.2\n{}; walls = 2\n", if bad { "; post_process = bad.exe\n" } else { "" })),
                ("3D/3dmodel.model", "<model/>".into()),
            ] {
                z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
                z.write_all(body.as_bytes()).unwrap();
            }
            z.finish().unwrap();
            let before = fs::read(&file).unwrap();
            for tune in [NONE, Tune { walls: Some(4), ..NONE }] {
                let r = slice(&s, &profile(&s, &[]).unwrap(), &file, &tune, &d.path().join("work"), None, &|| false).unwrap();
                assert_eq!((r.disarmed, r.own), (bad, model == "CC2"));
                assert_eq!(fs::read(&file).unwrap(), before);
                let mut z = zip::ZipArchive::new(fs::File::open(d.path().join("seen.3mf")).unwrap()).unwrap();
                for i in 0..z.len() {
                    let mut t = String::new();
                    z.by_index(i).unwrap().read_to_string(&mut t).unwrap();
                    assert!(!t.contains("bad.exe") && (!bad || !t.contains("key=\"post_process") && !t.contains("; post_process")), "{t}");
                }
                assert!(z.by_name("3D/3dmodel.model").is_ok());
            }
        }
    }
}

#[cfg(unix)]
#[test]
fn a_real_slicer() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_REAL_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(profiles, d.path().join("system")).unwrap();
    let s = Slicer { make: slicer::Make::Orca, exe: exe.into(), data: d.path().into() };
    put(d.path().join("user/default/process/Strong.json"), json!({"name": "Strong", "from": "User", "inherits": "0.20mm Standard @Elegoo CC2 0.4 nozzle", "wall_loops": "5", "version": "2.3.0.0"}));
    let run = |process: &str, file: &str| {
        choose(d.path(), "Elegoo Centauri Carbon 2 0.4 nozzle", process, "Elegoo PLA @ECC2");
        let r = slice(&s, &profile(&s, &[]).unwrap(), Path::new(file), &NONE, &d.path().join("work"), None, &|| false);
        println!("{process} {file}: {:?}", r.as_ref().map(|r| (r.info.grams(), r.info.time_s, r.info.layer_start_mm.len(), &r.info.material, r.plates, r.own, r.took_s)));
        r
    };
    let cube = d.path().join("test-cube.stl");
    fs::write(&cube, buddy_core::model::cube(40.0)).unwrap();
    let r = run("0.20mm Standard @Elegoo CC2 0.4 nozzle", cube.to_str().unwrap()).unwrap();
    assert!((18.0..23.0).contains(&r.info.grams().unwrap()), "the test cube of the app");
    for f in std::env::var("BUDDY_REAL_FILES").unwrap_or_default().split(':') {
        let a = run("0.20mm Standard @Elegoo CC2 0.4 nozzle", f).unwrap();
        let b = run("Strong", f).unwrap();
        assert!((a.own || b.mixed) && a.info == b.info || b.info.grams() > a.info.grams());
    }
}

/// BUDDY_STUB is the built example `stub_slicer`. On Windows this checks the limits for real.
#[test]
fn a_program_gets_one_core_and_a_memory_limit() {
    let Some(exe) = std::env::var_os("BUDDY_STUB") else { return };
    let d = tempfile::tempdir().unwrap();
    small(d.path());
    choose(d.path(), "CC2 0.4", "Strong", "PLA");
    let s = Slicer { make: slicer::Make::Orca, exe: exe.into(), data: d.path().into() };
    let p = profile(&s, &[]).unwrap();
    let work = d.path().join("work");
    let run = |name: &str, ms: u128| {
        let f = d.path().join(name);
        fs::write(&f, "solid").unwrap();
        let t = std::time::Instant::now();
        slice(&s, &p, &f, &Tune { bed: Some(60), ..NONE }, &work, Some(&d.path().join("kept.gcode")), &|| t.elapsed().as_millis() > ms)
    };
    let r = run("Bücher & mehr; 100%.stl", 20_000).unwrap();
    println!("{r:?}");
    assert!(r.kept && fs::read_to_string(d.path().join("kept.gcode")).unwrap().contains("M83"));
    if cfg!(windows) {
        assert!(r.peak_mb.unwrap() >= 190 && r.peak_mb.unwrap() < 400);
        assert_eq!(r.info.slicer.as_deref(), Some("1 cores"));
        let why = run("huge.stl", 20_000).unwrap_err();
        assert!(why.contains("3 GB") || why.contains("did not slice"), "{why}");
    }
    assert_eq!(run("slow.stl", 800).unwrap_err(), "Stopped");
    assert!(!work.exists());
}

#[test]
fn a_file_can_have_settings_of_its_own() {
    #[cfg(unix)]
    use std::io::{Read, Write};
    let d = tempfile::tempdir().unwrap();
    let s = Slicer { make: slicer::Make::Elegoo, exe: "x".into(), data: d.path().into() };
    let sys = d.path().join("system/Elegoo");
    small(d.path());
    put(sys.join("machine/CC2/CC2 0.4.json"), json!({"name": "CC2 0.4", "printer_model": "CC2", "default_bed_type": "4", "min_layer_height": ["0.08"], "max_layer_height": ["0.28"]}));
    put(sys.join("filament/PLA.json"), json!({"name": "PLA", "filament_type": ["PLA"], "nozzle_temperature": ["210"], "nozzle_temperature_initial_layer": ["215"], "nozzle_temperature_range_low": ["190"], "nozzle_temperature_range_high": ["240"],
        "cool_plate_temp": ["45"], "textured_plate_temp": ["55"], "textured_plate_temp_initial_layer": ["60"]}));
    choose(d.path(), "CC2 0.4", "Strong", "PLA");
    let p = profile(&s, &[]).unwrap();
    assert_eq!(p.process["curr_bed_type"], "Textured PEI Plate", "the plate that this printer comes with");
    let u = usual(&s, &p, Path::new("a.stl"), None).unwrap();
    assert_eq!((u.tune.nozzle, u.tune.bed, u.tune.walls, u.tune.layer, u.tune.supports, u.nozzle, u.layer), (Some(210), Some(55), Some(5), Some(0.24), Some(false), [190, 240], [0.08, 0.28]));
    let only = Tune { nozzle: Some(210), bed: Some(65), ..NONE }.only_changes(&u);
    assert_eq!(only, Tune { bed: Some(65), ..NONE });
    for bad in [Tune { nozzle: Some(260), ..NONE }, Tune { bed: Some(200), ..NONE }, Tune { walls: Some(0), ..NONE }, Tune { layer: Some(0.4), ..NONE }, Tune { infill: Some(101), ..NONE }, Tune { brim: Some("x".into()), ..NONE }] {
        assert!(bad.check(&u).is_err(), "{bad:?}");
    }
    // The plate that was chosen in the slicer for this printer comes first.
    let conf = json!({"presets": {"machine": "CC2 0.4"}, "elegoo_presets": [{"machine": "CC2 0.4", "process": "Strong", "filament": "PLA", "curr_bed_type": "1"}]});
    put(d.path().join("ElegooSlicer.conf"), conf);
    assert_eq!(usual(&s, &profile(&s, &[]).unwrap(), Path::new("a.stl"), None).unwrap().tune.bed, Some(45));

    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let exe = d.path().join("slicer.sh");
        fs::write(&exe, "#!/bin/sh\nto=$(dirname \"$0\")\nrm -f \"$to\"/seen*\nfor x; do :; done\ncp \"$x\" \"$to/seen.3mf\"\n[ -f process.json ] && cp process.json \"$to/seen_process.json\" && cp filament.json \"$to/seen_filament.json\"\nprintf 'M83\\nG1 X1 E1000\\n; printer_model = Elegoo CC2\\n; nozzle_temperature = 225\\n; curr_bed_type = Textured PEI Plate\\n; textured_plate_temp = 65\\n; nozzle_diameter = 0.4\\n' > out/plate_1.gcode\n").unwrap();
        fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
        let s = Slicer { make: slicer::Make::Elegoo, exe, data: d.path().into() };
        let t = Tune { scale: None, turn: None, filament: None, nozzle: Some(225), bed: Some(65), supports: Some(true), brim: Some("no_brim".into()), infill: Some(100), walls: Some(7), layer: Some(0.12), more: Default::default() };
        let work = d.path().join("work");
        let keep = d.path().join("kept.gcode");
        let read = |n: &str| serde_json::from_slice::<serde_json::Value>(&fs::read(d.path().join(n)).unwrap()).unwrap();
        let stl = d.path().join("a.stl");
        fs::write(&stl, "solid").unwrap();
        assert!(slice(&s, &p, &stl, &t, &work, Some(&keep), &|| false).unwrap().kept);
        let (a, b) = (read("seen_process.json"), read("seen_filament.json"));
        assert_eq!(["enable_support", "brim_type", "sparse_infill_density", "sparse_infill_pattern", "wall_loops", "layer_height"].map(|k| a[k].as_str().unwrap()), ["1", "no_brim", "100%", "rectilinear", "7", "0.12"]);
        // The first layer stays 5 degrees warmer.
        assert_eq!(["nozzle_temperature", "nozzle_temperature_initial_layer", "textured_plate_temp", "textured_plate_temp_initial_layer", "cool_plate_temp"].map(|k| b[k][0].as_str().unwrap()), ["225", "230", "65", "70", "65"]);
        let l = buddy_core::slicer::label(&keep).unwrap();
        assert_eq!((l.nozzle, l.bed, l.printer.as_deref(), l.diameter.as_deref()), (Some(225), Some(65), Some("Elegoo CC2"), Some("0.4")));

        // A project for this printer: its own settings are changed in a copy, and those of its objects give way.
        let file = d.path().join("own.3mf");
        let mut z = zip::ZipWriter::new(fs::File::create(&file).unwrap());
        for (n, body) in [
            ("Metadata/project_settings.config", json!({"printer_model": "CC2", "wall_loops": "2", "enable_support": "0", "support_type": "normal(manual)", "nozzle_temperature": ["200", "200"], "seam": "back"}).to_string()),
            ("Metadata/model_settings.config", "<config><object id=\"2\"><metadata key=\"name\" value=\"a\"/><metadata key=\"wall_loops\" value=\"9\"/>\n<metadata face_count=\"3\"/></object></config>".into()),
            ("3D/3dmodel.model", "<model/>".into()),
        ] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(body.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let before = fs::read(&file).unwrap();
        assert!(slice(&s, &p, &file, &Tune { layer: None, ..t }, &work, None, &|| false).unwrap().own);
        assert!(!d.path().join("seen_process.json").exists() && fs::read(&file).unwrap() == before);
        let mut z = zip::ZipArchive::new(fs::File::open(d.path().join("seen.3mf")).unwrap()).unwrap();
        let mut get = |n: &str| { let mut s = String::new(); z.by_name(n).unwrap().read_to_string(&mut s).unwrap(); s };
        let v: serde_json::Value = serde_json::from_str(&get("Metadata/project_settings.config")).unwrap();
        assert_eq!((&v["wall_loops"], &v["support_type"], &v["nozzle_temperature"], &v["seam"]), (&json!("7"), &json!("normal(auto)"), &json!(["225", "225"]), &json!("back")));
        assert_eq!(get("Metadata/model_settings.config"), "<config><object id=\"2\"><metadata key=\"name\" value=\"a\"/>\n<metadata face_count=\"3\"/></object></config>");
        assert_eq!(get("3D/3dmodel.model"), "<model/>");
    }
}

/// With a real slicer: what was set is in the sliced file.
#[cfg(unix)]
#[test]
fn a_real_slicer_obeys_the_settings() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_REAL_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(profiles, d.path().join("system")).unwrap();
    let s = Slicer { make: slicer::Make::Orca, exe: exe.into(), data: d.path().into() };
    choose(d.path(), "Elegoo Centauri Carbon 2 0.4 nozzle", "0.20mm Standard @Elegoo CC2 0.4 nozzle", "Elegoo PLA @ECC2");
    let p = profile(&s, &[]).unwrap();
    for f in std::env::var("BUDDY_REAL_FILES").unwrap_or_default().split(':') {
        let (f, keep) = (Path::new(f), d.path().join("kept.gcode"));
        let u = usual(&s, &p, f, None).unwrap();
        println!("{} {u:?}", f.display());
        let run = |t: &Tune| slice(&s, &p, f, t, &d.path().join("work"), Some(&keep), &|| false).unwrap_or_else(|w| panic!("{}: {w}", f.display()));
        let a = run(&NONE);
        let before = buddy_core::slicer::label(&keep).unwrap();
        assert_eq!((before.nozzle, before.bed, &before.plate, before.supports), (u.tune.nozzle, u.tune.bed, &u.plate, u.tune.supports));
        assert!(before.printer.as_deref().unwrap().ends_with("Centauri Carbon 2"));
        let b = run(&Tune { scale: None, turn: None, filament: None, nozzle: Some(225), bed: Some(62), supports: Some(true), brim: Some("no_brim".into()), infill: Some(40), walls: Some(4), layer: Some(0.16), ..NONE });
        let l = buddy_core::slicer::label(&keep).unwrap();
        assert_eq!((l.nozzle, l.bed, l.supports), (Some(225), Some(62), Some(true)));
        let g = fs::read_to_string(&keep).unwrap();
        let line = |t: &str| g.lines().any(|l| l.trim_end() == t);
        for t in ["; wall_loops = 4", "; sparse_infill_density = 40%", "; layer_height = 0.16", "; brim_type = no_brim", "; enable_support = 1", "M109 S225"] {
            assert!(line(t), "{t}");
        }
        assert!(g.lines().any(|l| l.starts_with("M190 S62")) && a.kept && b.kept);
        assert!(b.info.layer_start_mm.len() > a.info.layer_start_mm.len());
        run(&Tune { infill: Some(100), ..NONE });
    }
}

#[test]
fn filaments_that_suit_the_printer_can_be_chosen() {
    let d = tempfile::tempdir().unwrap();
    let s = Slicer { make: slicer::Make::Elegoo, exe: "x".into(), data: d.path().into() };
    small(d.path());
    let sys = d.path().join("system");
    let here = json!(["CC2 0.4"]);
    let fil = |at: &str, name: &str, v: serde_json::Value| put(sys.join(format!("{at}/{name}.json")), v);
    fil("Elegoo/filament", "PETG @base", json!({"name": "PETG @base", "filament_type": ["PETG"], "nozzle_temperature": ["250"], "nozzle_temperature_range_low": ["230"], "nozzle_temperature_range_high": ["270"], "textured_plate_temp": ["70"], "filament_max_volumetric_speed": ["9"]}));
    fil("Elegoo/filament/CC2", "Elegoo PETG @CC2", json!({"name": "Elegoo PETG @CC2", "instantiation": "true", "inherits": "PETG @base", "compatible_printers": here}));
    fil("Elegoo/filament/CC2", "Elegoo ABS @Other", json!({"name": "Elegoo ABS @Other", "instantiation": "true", "filament_type": ["ABS"], "compatible_printers": ["Other"]}));
    fil("OrcaFilamentLibrary/filament", "Elegoo PETG @System", json!({"name": "Elegoo PETG @System", "instantiation": "true", "filament_type": ["PETG"], "compatible_printers": []}));
    fil("OrcaFilamentLibrary/filament", "Brand TPU @System", json!({"name": "Brand TPU @System", "instantiation": "true", "filament_type": ["TPU"]}));
    fil("Another/filament", "Foreign", json!({"name": "Foreign", "instantiation": "true", "filament_type": ["PLA"]}));
    put(d.path().join("user/default/filament/My PETG.json"), json!({"name": "My PETG", "from": "User", "inherits": "Elegoo PETG @CC2", "nozzle_temperature": ["245"]}));
    for (n, bed) in [("Foil", "80"), ("Nowhere", "0")] {
        fil("Another/filament", n, json!({"name": n, "filament_type": ["PETG"], "nozzle_temperature": [if bed == "0" { "275" } else { "255" }], "nozzle_temperature_range_low": ["220"], "nozzle_temperature_range_high": ["260"], "cool_plate_temp": ["0"], "textured_plate_temp": [bed]}));
    }
    // The user's own printer settings are built on those of the maker.
    put(d.path().join("user/default/machine/Mine.json"), json!({"name": "Mine", "inherits": "CC2 0.4"}));
    choose(d.path(), "Mine", "Standard", "PLA");
    let p = profile(&s, &[]).unwrap();
    let all: Vec<_> = slicer::filaments(&s, &p).into_iter().map(|f| (f.name, f.short, f.material, f.own)).collect();
    let f = |a: &str, b: &str, c: &str, own| (a.to_string(), b.to_string(), c.to_string(), own);
    assert_eq!(all, [f("My PETG", "My PETG", "PETG", true), f("Elegoo PETG @CC2", "Elegoo PETG", "PETG", false), f("Brand TPU @System", "Brand TPU", "TPU", false)]);

    let u = usual(&s, &p, Path::new("a.stl"), Some("My PETG")).unwrap();
    assert_eq!((u.tune.nozzle, u.nozzle, u.material.as_deref(), u.tune.filament.as_deref()), (Some(245), [230, 270], Some("PETG"), Some("My PETG")));
    let q = slicer::with_filament(&s, p.clone(), "My PETG").unwrap();
    assert!(q.key != p.key && q.filament["filament_max_volumetric_speed"][0] == "9" && q.filament["compatible_printers"] == json!(["Mine"]));
    assert!(slicer::with_filament(&s, p.clone(), "../x").is_err());

    // A project for this printer: its filaments are exchanged, and a plate that they cannot use too.
    use std::io::Write;
    let file = d.path().join("own.3mf");
    let mut z = zip::ZipWriter::new(std::fs::File::create(&file).unwrap());
    z.start_file("Metadata/project_settings.config", zip::write::SimpleFileOptions::default()).unwrap();
    let mut q = p.clone();
    q.machine["printer_model"] = json!("CC2");
    q.process["curr_bed_type"] = json!("Textured PEI Plate");
    write!(z, "{}", json!({"printer_model": "CC2", "curr_bed_type": "Cool Plate", "filament_type": ["PLA", "PLA"], "filament_settings_id": ["PLA", "PLA"], "nozzle_temperature": ["210", "210"], "cool_plate_temp": ["35", "35"]})).unwrap();
    z.finish().unwrap();
    let of = |f| usual(&s, &q, &file, f).unwrap();
    assert_eq!((of(None).tune.filament.as_deref(), of(None).tune.bed, of(None).plate.as_deref()), (Some("PLA"), Some(35), Some("Cool Plate")));
    let u = of(Some("Foil"));
    assert_eq!((u.tune.nozzle, u.tune.bed, u.plate.as_deref(), u.material.as_deref()), (Some(255), Some(80), Some("Textured PEI Plate"), Some("PETG")));
    let u = of(Some("Nowhere"));
    assert!(u.tune.check(&u).unwrap_err().contains("Nowhere has no bed temperature for the Cool Plate"));
    // One with a temperature outside the range that it gives.
    assert_eq!(u.nozzle, [220, 275]);
}

/// With a real slicer and all its settings: every filament for this printer can be read, and some are sliced.
#[cfg(unix)]
#[test]
fn a_real_slicer_takes_the_filaments() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_ALL_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(profiles, d.path().join("system")).unwrap();
    let s = Slicer { make: slicer::Make::Orca, exe: exe.into(), data: d.path().into() };
    choose(d.path(), "Elegoo Centauri Carbon 2 0.4 nozzle", "0.20mm Standard @Elegoo CC2 0.4 nozzle", "Elegoo PLA @ECC2");
    let p = profile(&s, &[]).unwrap();
    let t = std::time::Instant::now();
    let all = slicer::filaments(&s, &p);
    println!("{} filaments in {:?}", all.len(), t.elapsed());
    for f in &all {
        let u = usual(&s, &p, Path::new("a.stl"), Some(&f.name)).unwrap();
        println!("{:<34} {:<8} {:?} {:?} {:?}", f.short, f.material, u.tune.nozzle, u.nozzle, u.tune.bed);
        assert!(u.tune.check(&u).is_ok() || u.tune.bed == Some(0), "{u:?}");
    }
    for file in std::env::var("BUDDY_REAL_FILES").unwrap_or_default().split(':') {
        for name in ["Elegoo PETG @ECC2", "Elegoo TPU 95A @ECC2", "Generic PA6-CF @Elegoo", "Elegoo PC-FR @ECC2"] {
            let (file, keep) = (Path::new(file), d.path().join("kept.gcode"));
            let u = usual(&s, &p, file, Some(name)).unwrap();
            let r = slice(&s, &p, file, &Tune { filament: Some(name.into()), ..NONE }, &d.path().join("work"), Some(&keep), &|| false).unwrap();
            let l = slicer::label(&keep).unwrap();
            println!("{name}: {:?} g {:?} s {l:?}", r.info.grams(), r.info.time_s);
            assert_eq!((l.nozzle, l.bed, &r.info.material), (u.tune.nozzle, u.tune.bed, &u.material));
        }
    }
}

/// The project that opens in the slicer's window gives the same print as the file with the app's settings.
#[cfg(unix)]
#[test]
fn a_real_slicer_makes_projects() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_ALL_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(profiles, d.path().join("system")).unwrap();
    let s = Slicer { make: slicer::Make::Orca, exe: exe.into(), data: d.path().into() };
    choose(d.path(), "Elegoo Centauri Carbon 2 0.4 nozzle", "0.20mm Standard @Elegoo CC2 0.4 nozzle", "Elegoo PLA @ECC2");
    let p = profile(&s, &[]).unwrap();
    let list = |f: &Path| {
        let mut z = zip::ZipArchive::new(fs::File::open(f).unwrap()).unwrap();
        let v: serde_json::Value = serde_json::from_reader(z.by_name("Metadata/project_settings.config").unwrap()).unwrap();
        v["different_settings_to_system"].clone()
    };
    for f in std::env::var("BUDDY_REAL_FILES").unwrap_or_default().split(':') {
        let (f, work, to, again) = (Path::new(f), d.path().join("work"), d.path().join("p/one.3mf"), d.path().join("p/two.3mf"));
        let make = |f: &Path, t: &Tune, to: &Path| slicer::project_for(&s, &p, f, t, &work, to, &|| false).unwrap();
        let grams = |f: &Path, t: &Tune| { let r = slice(&s, &p, f, t, &work, None, &|| false).unwrap(); (r.info.grams().unwrap(), r.info.material.unwrap(), r.own) };
        let t = Tune { filament: Some("Elegoo PETG @ECC2".into()), nozzle: Some(245), walls: Some(4), supports: Some(true), ..NONE };
        make(f, &t, &to);
        let u = usual(&s, &p, &to, None).unwrap();
        println!("{} {:?} {}", f.display(), u.tune, list(&to));
        assert_eq!((u.tune.filament, u.tune.nozzle, u.tune.bed, u.tune.walls, u.tune.supports), (t.filament.clone(), Some(245), Some(70), Some(4), Some(true)));
        let l = list(&to);
        assert!(l[0].as_str().unwrap().contains("wall_loops") && l[1].as_str().unwrap().contains("nozzle_temperature"));
        let (a, b) = (grams(f, &t), grams(&to, &NONE));
        println!("{a:?} {b:?}");
        assert!((a.0 - b.0).abs() < 0.02 * a.0 && b.1 == "PETG" && b.2);
        if let Some(k) = std::env::var_os("BUDDY_KEEP") { fs::copy(&to, k).unwrap(); }
        make(&to, &Tune { infill: Some(30), ..NONE }, &again);
        let u = usual(&s, &p, &again, None).unwrap();
        assert_eq!((u.tune.infill, u.tune.walls, u.tune.nozzle), (Some(30), Some(4), Some(245)));
        println!("{}", list(&again));
        // The slicer takes back what a project changes without saying so; the app must say so.
        let more = Tune { infill: Some(90), nozzle: Some(250), ..NONE };
        let keep = d.path().join("kept.gcode");
        let r = slice(&s, &p, &to, &more, &work, Some(&keep), &|| false).unwrap();
        println!("90% infill: {:?} g instead of {}", r.info.grams(), b.0);
        assert!(fs::read_to_string(&keep).unwrap().contains("; sparse_infill_density = 90%"));
        assert_eq!(slicer::label(&keep).unwrap().nozzle, Some(250));
        let other = Tune { filament: Some("Elegoo PLA @ECC2".into()), bed: Some(57), ..NONE };
        let r = slice(&s, &p, &to, &other, &work, Some(&keep), &|| false).unwrap();
        let l = slicer::label(&keep).unwrap();
        assert_eq!((l.nozzle, l.bed, r.info.material.as_deref()), (Some(210), Some(57), Some("PLA")));
    }
}

#[test]
fn labels_of_other_slicers_are_read() {
    let dir = tempfile::tempdir().unwrap();
    let read = |s: &str| {
        let f = dir.path().join("a.gcode");
        std::fs::write(&f, s).unwrap();
        let l = buddy_core::slicer::label(&f).unwrap();
        (l.printer.unwrap_or_default(), l.nozzle, l.bed, l.diameter, l.supports)
    };
    assert_eq!(read(";FLAVOR:Marlin\n;TARGET_MACHINE.NAME:Creality Ender-3\n;Generated with Cura_SteamEngine 5.8.0\nM140 S60\nM104 S0\nM109 S205.4\nG28\nM104 S190\n"), ("Creality Ender-3".into(), Some(205), Some(60), None, None));
    assert_eq!(read("; generated by PrusaSlicer 2.9.0\nM104 S230\nG28\n; bed_temperature = 85\n; first_layer_temperature = 230\n; nozzle_diameter = 0.4\n; printer_model = MK3S\n; support_material = 1\n; temperature = 240\n"), ("MK3S".into(), Some(240), Some(85), Some("0.4".into()), Some(true)));
}

/// A bar without a lid at the bottom, as a text STL: 320 x 40 x 10 mm.
fn long_bar(to: &Path) {
    let cube = buddy_core::model::cube(10.0);
    let t: Vec<String> = cube.lines().map(|l| match l.strip_prefix("vertex ") {
        Some(p) => { let v: Vec<f64> = p.split(' ').map(|x| x.parse().unwrap()).collect(); format!("vertex {} {} {}", v[0] * 32.0, v[1] * 4.0, v[2]) }
        None => l.into(),
    }).collect();
    fs::write(to, t.join("\n")).unwrap();
}

#[test]
fn a_shape_in_another_size() {
    use buddy_core::model;
    let d = tempfile::tempdir().unwrap();
    let (bar, new) = (d.path().join("bar.STL"), d.path().join("new.stl"));
    long_bar(&bar);
    let size = |p: &Path| model::facts(&model::load(p, "", model::Fill::default()).unwrap()).size.unwrap().map(|v| (v * 10.0).round() / 10.0);
    assert_eq!(size(&bar), [320.0, 40.0, 10.0]);
    model::resize(&bar, 50.0, 90.0, &new).unwrap();
    assert_eq!(size(&new), [20.0, 160.0, 5.0]);
    assert!(model::resizes(&bar) && !model::resizes(Path::new("x.3mf")) && !model::resizes(Path::new("x.step")));
    // Large shapes are written in the short, binary way.
    let one = fs::read_to_string(&bar).unwrap();
    let body: String = one.lines().filter(|l| !l.contains("solid")).map(|l| format!("{l}\n")).collect();
    fs::write(&bar, format!("solid x\n{}endsolid x\n", body.repeat(500))).unwrap();
    model::resize(&bar, 200.0, 0.0, &new).unwrap();
    assert_eq!((size(&new), fs::metadata(&new).unwrap().len()), ([640.0, 80.0, 20.0], 84 + 6000 * 50));
}

#[test]
fn progress_comes_from_what_the_slicer_says() {
    let d = tempfile::tempdir().unwrap();
    let log = d.path().join("log.txt");
    let wait = || std::thread::sleep(std::time::Duration::from_millis(260));
    let mut p = slicer::Progress::new(d.path(), Path::new("x.stl"));
    assert_eq!(p.look(), None);
    fs::write(&log, "10 => Processing triangulated mesh\n20 => Gener").unwrap();
    wait();
    assert_eq!(p.look(), Some([0.1, 0.15]));
    fs::write(&log, "10 => Processing triangulated mesh\n20 => Generating perimeters\nprint warning: 99 problems\n").unwrap();
    wait();
    assert_eq!(p.look(), Some([0.2, 0.25]));
    // The others write it to a file of their own, and it never goes back.
    fs::write(d.path().join("00000.log"), "[2026-01-01] [debug]   default_status_callback: percent=80, warning_step=-1, message=Generating G-code: layer 3, message_type=0\npercent=5, x\n").unwrap();
    wait();
    assert_eq!(p.look(), Some([0.8, 0.9]));
    wait();
    assert_eq!(p.look(), None);
    // Several plates, one after the other.
    let project = d.path().join("two.3mf");
    let mut z = zip::ZipWriter::new(fs::File::create(&project).unwrap());
    z.start_file("Metadata/model_settings.config", zip::write::SimpleFileOptions::default()).unwrap();
    z.write_all(b"<config><plate>\n</plate><plate>\n</plate></config>").unwrap();
    z.finish().unwrap();
    let mut p = slicer::Progress::new(d.path(), &project);
    fs::write(&log, "percent=80, a\npercent=100, a\npercent=5, b\npercent=50, b\n").unwrap();
    fs::remove_file(d.path().join("00000.log")).unwrap();
    wait();
    assert_eq!(p.look(), Some([0.75, 0.825]));
}

#[cfg(unix)]
#[test]
fn a_real_slicer_takes_another_size_and_tells_how_far_it_is() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_REAL_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(profiles, d.path().join("system")).unwrap();
    let s = Slicer { make: slicer::Make::Orca, exe: exe.into(), data: d.path().into() };
    choose(d.path(), "Elegoo Centauri Carbon 2 0.4 nozzle", "0.20mm Standard @Elegoo CC2 0.4 nozzle", "Elegoo PLA @ECC2");
    let p = profile(&s, &[]).unwrap();
    let room = buddy_core::plate::Room::of(&p.machine).unwrap();
    assert_eq!(room.size(), [256.0; 3]);
    let (bar, work) = (d.path().join("bar.stl"), d.path().join("work"));
    long_bar(&bar);
    let t = room.check(&[[320.0, 40.0, 10.0]]).unwrap();
    assert!(slice(&s, &p, &bar, &NONE, &work, None, &|| false).is_err());
    let small = Tune { scale: Some(t.scale.into()), ..NONE };
    let a = slice(&s, &p, &bar, &small, &work, None, &|| false).unwrap();
    let heard = std::cell::RefCell::new((slicer::Progress::new(&work, &bar), Vec::new()));
    let b = slice(&s, &p, &bar, &Tune { turn: Some(t.turn.unwrap().into()), layer: Some(0.08), infill: Some(90), ..NONE }, &work, None, &|| { let (p, all) = &mut *heard.borrow_mut(); all.extend(p.look()); false }).unwrap();
    println!("{:?} {:?} {:?} {:?} {:?}", a.info.reach, a.info.grams(), b.info.reach, b.info.grams(), heard.borrow().1);
    for i in [&a.info, &b.info] {
        assert_eq!(room.check_reach(&i.reach.unwrap()), None);
    }
    let x = a.info.reach.unwrap()[0];
    assert!((x[1] - x[0] - 252.8).abs() < 1.5 && b.info.grams() > a.info.grams());
    assert!(!heard.borrow().1.is_empty());
    let project = d.path().join("made.3mf");
    slicer::project_for(&s, &p, &bar, &small, &work, &project, &|| false).unwrap();
    let size = buddy_core::model::facts(&buddy_core::model::load(&project, "", Default::default()).unwrap()).size.unwrap();
    assert!((size[0] - 252.8).abs() < 0.1, "{size:?}");
}
