//! Cura: finds what is chosen in it, works out its settings and runs its engine. With a small stand-in, or with the real
//! program, if BUDDY_REAL_CURA names it and BUDDY_REAL_CURA_DATA its settings.
#![cfg(unix)]
mod cura_stand_in;
use buddy_core::slicer::{self, choose, filaments, is_own, slice, usual, Make, Slicer, Tune};
use cura_stand_in::*;
use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::time::Instant;

fn cut(s: &Slicer, d: &Path, file: &Path, tune: &Tune) -> Result<slicer::Sliced, String> {
    slice(s, &choose(s, &[], None)?.0, file, tune, &d.join("work"), Some(&d.join("keep.gcode")), &|| false)
}

#[test]
fn what_is_chosen_in_cura_is_used() {
    let d = tempfile::tempdir().unwrap();
    let s = small(d.path());
    assert_eq!(choose(&s, &[], None).unwrap_err(), "Open Cura once and add your printer, so that its settings exist.");
    chosen(&s.data, "infill_sparse_density = 35.0", "normal");
    let (p, sure) = choose(&s, &["Made Up One".into()], None).unwrap();
    assert_eq!((p.names(), sure), (["My printer".to_string(), "Normal".into(), "Generic PLA".into()], true));
    assert_eq!(slicer::machines(&s), ["My printer"]);
    assert!(!choose(&s, &["Another".into()], None).unwrap().1);
    let u = usual(&s, &p, Path::new("a.stl"), None).unwrap().tune;
    assert_eq!((u.infill, u.walls, u.layer, u.nozzle, u.bed, u.supports, u.brim.as_deref()), (Some(35), Some(4), Some(0.2), Some(200), Some(60), Some(false), Some("outer_only")));
    // Settings of another version are not read, because their names can mean something else.
    let notes = s.data.join("5.14/cura.cfg");
    fs::write(&notes, fs::read_to_string(&notes).unwrap().replace("27", "26")).unwrap();
    assert!(choose(&s, &[], None).unwrap_err().starts_with("The settings of Cura are from another version"));
}

#[test]
fn the_engine_gets_every_setting_worked_out() {
    let d = tempfile::tempdir().unwrap();
    let (s, cube, root) = (small(d.path()), d.path().join("cube.stl"), d.path().join("Cura"));
    chosen(&s.data, "", "normal");
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    let r = cut(&s, d.path(), &cube, &Tune::default()).unwrap();
    assert!((r.info.grams().unwrap() - 1000.0 * 0.875 * 0.875 * std::f64::consts::PI / 1000.0 * 1.24).abs() < 0.01, "{:?}", r.info.grams());
    assert!(r.kept && !r.own && r.info.time_s == Some(600) && r.info.material.as_deref() == Some("PLA"));
    let nozzle = |k: &str| given(&root, "extruder.0", k);
    assert_eq!([nozzle("infill_line_distance"), nozzle("speed_wall"), nozzle("wall_line_count"), nozzle("material_print_temperature_layer_0")], ["2.0", "20.0", "4", "205"]);
    assert_eq!([given(&root, "global", "layer_height"), given(&root, "global", "machine_width"), given(&root, "global", "material_bed_temperature")], ["0.2", "200", "60"]);
    // The shape stands in the middle, as the engine wants it.
    let b = buddy_core::model::load(&root.join("last.stl"), "", Default::default()).unwrap();
    assert_eq!(buddy_core::model::bounds(&b.parts).unwrap(), ([-10.0, -10.0, 0.0], [10.0, 10.0, 20.0]));
    // What is set for one file wins, and everything that follows from it changes too.
    let t = Tune { infill: Some(50), nozzle: Some(220), layer: Some(0.28), brim: Some("no_brim".into()), supports: Some(true), more: [("speed_wall_0".to_string(), "x".to_string())].into(), ..Tune::default() };
    cut(&s, d.path(), &cube, &Tune { more: Default::default(), ..t }).unwrap();
    assert_eq!([nozzle("infill_line_distance"), nozzle("material_print_temperature"), nozzle("material_print_temperature_layer_0"), nozzle("support_enable")], ["0.8", "220", "225", "True"]);
    assert_eq!([given(&root, "global", "layer_height"), given(&root, "global", "adhesion_type")], ["0.28", "none"]);
    // Too large, and a fault of the engine.
    let big = d.path().join("big.stl");
    fs::write(&big, buddy_core::model::cube(190.0)).unwrap();
    assert_eq!(cut(&s, d.path(), &big, &Tune::default()).unwrap_err(), "This does not fit on the plate. It is 190 × 190 × 190 mm, and the printer has room for 200 × 180 × 100 mm.");
    fs::write(root.join("broken"), "").unwrap();
    assert_eq!(cut(&s, d.path(), &cube, &Tune::default()).unwrap_err(), "Cura did not slice this file (code 1): The shape has no inside");
}

/// Cura then takes the profile for that material, and another height if there is none for this one.
#[test]
fn another_material_brings_its_own_profile() {
    let d = tempfile::tempdir().unwrap();
    let (s, cube, root) = (small(d.path()), d.path().join("cube.stl"), d.path().join("Cura"));
    chosen(&s.data, "material_print_temperature = 190", "normal");
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    let p = choose(&s, &[], None).unwrap().0;
    let all: Vec<_> = filaments(&s, &p).into_iter().map(|f| (f.name, f.material, f.density, f.nozzle)).collect();
    assert_eq!(all, [("Generic PLA".to_string(), "PLA".to_string(), Some(1.24), Some(200.0)), ("Someone Blue PETG".into(), "PETG".into(), Some(1.27), Some(240.0))]);
    let t = Tune { filament: Some("Someone Blue PETG".into()), ..Tune::default() };
    let r = cut(&s, d.path(), &cube, &t).unwrap();
    assert_eq!((r.info.material.as_deref(), r.info.density), (Some("PETG"), Some(1.27)));
    let nozzle = |k: &str| given(&root, "extruder.0", k);
    assert_eq!([given(&root, "global", "layer_height"), nozzle("wall_line_count"), nozzle("speed_wall"), nozzle("material_print_temperature")], ["0.3", "5", "30", "240"], "the temperature set by hand was for the other one");
    assert!(cut(&s, d.path(), &cube, &Tune { filament: Some("../../x".into()), ..Tune::default() }).unwrap_err().contains("cannot be found"));
}

fn project(to: &Path, parts: &[(String, String)], object: &str) {
    let mut z = zip::ZipWriter::new(fs::File::create(to).unwrap());
    let o = zip::write::SimpleFileOptions::default();
    for (name, text) in parts {
        z.start_file(format!("Cura/{}", name.split('/').next_back().unwrap().replace("%23", "#")), o).unwrap();
        z.write_all(text.as_bytes()).unwrap();
    }
    z.start_file("3D/3dmodel.model", o).unwrap();
    write!(z, r#"<?xml version="1.0" encoding="UTF-8"?><model unit="millimeter" xmlns="http://schemas.microsoft.com/3dmanufacturing/core/2015/02"><resources><object id="1" type="model"><metadatagroup><metadata name="cura:print_order">0</metadata>{object}</metadatagroup><mesh><vertices><vertex x="0" y="0" z="0"/><vertex x="10" y="0" z="0"/><vertex x="0" y="10" z="0"/><vertex x="0" y="0" z="10"/></vertices><triangles><triangle v1="0" v2="2" v3="1"/><triangle v1="0" v2="1" v3="3"/><triangle v1="0" v2="3" v3="2"/><triangle v1="1" v2="2" v3="3"/></triangles></mesh></object></resources><build><item objectid="1" transform="1 0 0 0 1 0 0 0 1 120 90 0"/></build></model>"#).unwrap();
    z.finish().unwrap();
}

#[test]
fn a_project_of_cura_keeps_its_own_settings() {
    let d = tempfile::tempdir().unwrap();
    let (s, file, root) = (small(d.path()), d.path().join("part.3mf"), d.path().join("Cura"));
    chosen(&s.data, "infill_sparse_density = 35.0", "normal");
    let p = choose(&s, &[], None).unwrap().0;
    project(&file, &printer("infill_sparse_density = 80.0", "draft"), "");
    assert!(is_own(&p, &file));
    let r = cut(&s, d.path(), &file, &Tune::default()).unwrap();
    assert!(r.own && !r.disarmed);
    assert_eq!([given(&root, "extruder.0", "infill_sparse_density"), given(&root, "global", "layer_height")], ["80.0", "0.3"]);
    let b = buddy_core::model::load(&root.join("last.stl"), "", Default::default()).unwrap();
    assert_eq!(buddy_core::model::bounds(&b.parts).unwrap().0, [20.0, 0.0, 0.0], "where it stands in the project");
    // Commands for the printer never come out of a file.
    project(&file, &printer("machine_start_gcode = M104 S300", "draft"), "");
    let mut parts = printer("", "draft");
    parts[2].1 += "machine_start_gcode = M104 S300\n";
    parts[4].1 += "machine_start_gcode = M104 S301\n";
    project(&file, &parts, "");
    let r = cut(&s, d.path(), &file, &Tune::default()).unwrap();
    assert!(r.disarmed);
    assert_eq!(given(&root, "global", "machine_start_gcode"), "G28 ;{material_bed_temperature}");
    // What only Cura's window can do is refused, and not left out without a word.
    project(&file, &printer("", "draft"), r#"<metadata name="cura:support_mesh">True</metadata>"#);
    assert_eq!(cut(&s, d.path(), &file, &Tune::default()).unwrap_err(), "Objects in this project have settings of their own. Only Cura's own window can slice them.");
    // Settings that name each other have no end.
    let circle = "wall_line_count = =infill_sparse_density + infill_sparse_density * infill_sparse_density\ninfill_sparse_density = =wall_line_count + wall_line_count * wall_line_count";
    project(&file, &printer(circle, "draft"), "");
    let began = Instant::now();
    let x = cut(&s, d.path(), &file, &Tune::default()).unwrap_err();
    assert!(x.starts_with("Cura's settings have a formula that the app does not know") && began.elapsed().as_secs() < 5, "{x}");
    // One for another printer is only a shape.
    let other: Vec<_> = printer("infill_sparse_density = 80.0", "draft").into_iter().map(|(n, t)| (n, t.replace("7 = made_up_one\n", "7 = another\n"))).collect();
    project(&file, &other, "");
    assert!(!is_own(&p, &file) && !cut(&s, d.path(), &file, &Tune::default()).unwrap().own);
    assert_eq!(given(&root, "extruder.0", "infill_sparse_density"), "35.0");
}

fn real() -> Option<Slicer> {
    let of = |k: &str| std::env::var_os(k).map(PathBuf::from);
    Some(Slicer { make: Make::Cura, exe: of("BUDDY_REAL_CURA")?, data: of("BUDDY_REAL_CURA_DATA")? })
}

#[test]
fn with_the_real_cura() {
    let Some(s) = real() else { return };
    let d = tempfile::tempdir().unwrap();
    let (work, keep, cube) = (d.path().join("work"), d.path().join("keep.gcode"), d.path().join("cube.stl"));
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    let all = slicer::machines(&s);
    let most = std::env::var("BUDDY_REAL_CURA_MOST").ok().and_then(|v| v.parse().ok()).unwrap_or(5);
    for name in all.iter().take(most) {
        let t = Instant::now();
        let (p, sure) = choose(&s, &[], Some(name)).unwrap();
        assert!(sure);
        let (t1, t) = (t.elapsed(), Instant::now());
        let f = filaments(&s, &p);
        println!("{name} ({}): {:?}, {} materials; {t1:?} {:?}", p.machine["printer_model"], p.names(), f.len(), t.elapsed());
        let u = usual(&s, &p, &cube, None).unwrap();
        println!("   {:?} {:?} {:?}", u.tune, u.nozzle, u.layer);
        let o = slicer::options(&s, &p, &cube, &Tune::default(), &Default::default()).unwrap();
        assert!(o.len() > 80, "{}", o.len());
        let cut = |t: &Tune| slice(&s, &p, &cube, t, &work, Some(&keep), &|| false);
        let plain = cut(&Tune::default()).unwrap();
        let set = Tune { nozzle: Some(231), bed: Some(63), infill: Some(80), walls: Some(5), brim: Some("outer_only".into()), ..Tune::default() };
        let more = cut(&set).unwrap();
        let text = fs::read_to_string(&keep).unwrap();
        println!("   {:?} g {:?} s, with more {:?} g {:?} s; took {:.1} s", plain.info.grams(), plain.info.time_s, more.info.grams(), more.info.time_s, plain.took_s);
        // Some printers have more infill than that by themselves.
        assert!(more.info.grams() != plain.info.grams() && more.kept, "{name}");
        assert!(text.contains(" S231") || text.contains("TEMPERATURE:231"), "{name}");
        let l = slicer::label(&keep).unwrap();
        println!("   {l:?}");
    }
}

/// Projects that the real Cura has saved: BUDDY_REAL_CURA_PROJECTS names a folder with them. Each is called after its
/// printer in Cura, and has Cura's own print file beside it.
#[test]
fn projects_of_the_real_cura() {
    let (Some(s), Some(dir)) = (real(), std::env::var_os("BUDDY_REAL_CURA_PROJECTS")) else { return };
    let d = tempfile::tempdir().unwrap();
    let mut n = 0;
    for file in fs::read_dir(dir).unwrap().flatten().map(|x| x.path()).filter(|p| p.extension().is_some_and(|x| x == "3mf")) {
        let name = file.file_stem().unwrap().to_string_lossy().to_string();
        let (p, _) = choose(&s, &[], Some(name.split('-').next().unwrap())).unwrap();
        assert!(is_own(&p, &file), "{name}");
        let keep = d.path().join("keep.gcode");
        let r = slice(&s, &p, &file, &Tune::default(), &d.path().join("work"), Some(&keep), &|| false);
        if name.ends_with("-each") {
            assert!(r.unwrap_err().starts_with("Objects in this project have settings of their own."));
            continue;
        }
        let r = r.unwrap();
        assert!(r.own && !r.disarmed, "{name}");
        // All but the time of day, the name and where a seam starts.
        let lines = |p: &std::path::Path| fs::read_to_string(p).unwrap().lines().filter(|l| l.contains("E") && l.starts_with("G1")).count();
        let (mine, its) = (lines(&keep), lines(&file.with_extension("gcode")));
        println!("{name}: {:?} g, {mine} and {its} moves", r.info.grams());
        assert_eq!(mine, its, "{name}");
        n += 1;
    }
    assert!(n > 0);
}
