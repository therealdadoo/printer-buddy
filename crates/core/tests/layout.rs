//! Several parts on one plate, sliced by a real slicer. See the heads of slicer.rs and prusa.rs.
use buddy_core::layout::{self, Item};
use buddy_core::model::{self, Fill, Model};
use buddy_core::plate::Room;
use buddy_core::slicer::{self, profile, slice, Make, Slicer, Tune};
use std::path::Path;
use std::sync::Arc;

/// Two that just have room beside each other are arranged, and printed with everything around them.
fn arranged(s: &Slicer, d: &Path, more: &[(&str, &str)]) {
    let p = profile(s, &[]).unwrap();
    let room = Room::of(&p.machine).unwrap();
    let [w, h, _] = room.size();
    let cube = d.join("wide.stl");
    std::fs::write(&cube, model::cube(100.0)).unwrap();
    let m: Arc<Model> = Arc::new(model::load(&cube, "", Fill::default()).unwrap());
    let pose = layout::sides(&m)[0].pose;
    let foot = Arc::new(layout::foot(&m, &pose).unwrap());
    let one = Item { path: cube.to_string_lossy().into(), stamp: (0, 0), pose, scale: 98.0, turn: 0.0, at: [0.0; 2] };
    let (mut items, feet) = (vec![one.clone(), one], vec![foot.clone(), foot]);
    assert!(layout::arrange(&mut items, &feet, &room, 12.0, &[]).is_empty());
    let file = d.join("arranged.3mf");
    layout::write(&file, &items, &feet, &|_| Ok(m.clone()), room.middle()).unwrap();
    let tune = Tune { infill: Some(5), layer: Some(0.28), more: more.iter().map(|(k, v)| (k.to_string(), v.to_string())).collect(), ..Tune::default() };
    let got = slice(s, &p, &file, &tune, &d.join("work"), None, &|| false).unwrap().info.reach.unwrap();
    println!("arranged at {:?}: {got:?} on {w} x {h}", [items[0].at, items[1].at]);
    let [x, y] = room.middle();
    assert!(got[0][0] > x - w / 2.0 + 2.0 && got[0][1] < x + w / 2.0 - 2.0 && got[1][0] > y - h / 2.0 + 2.0 && got[1][1] < y + h / 2.0 - 2.0);
}

/// Two cubes, one of them small and turned, on each side of the plate. They have to be printed there.
fn check(s: &Slicer, d: &Path, others: [&str; 2]) {
    let p = profile(s, &[]).unwrap();
    let room = Room::of(&p.machine).unwrap();
    let cube = d.join("cube.stl");
    std::fs::write(&cube, model::cube(40.0)).unwrap();
    let m: Arc<Model> = Arc::new(model::load(&cube, "", Fill::default()).unwrap());
    let at = |x: f64, y: f64, scale: f64, turn: f64| Item { path: cube.to_string_lossy().into(), stamp: (0, 0), pose: layout::sides(&m)[1].pose, scale, turn, at: [x, y] };
    let items = [at(-60.0, -50.0, 100.0, 0.0), at(70.0, 45.0, 50.0, 45.0)];
    let feet: Vec<_> = items.iter().map(|i| Arc::new(layout::foot(&m, &i.pose).unwrap())).collect();
    let file = d.join("plate.3mf");
    let tune = Tune { more: others.iter().map(|k| (k.to_string(), "0".to_string())).collect(), ..Tune::default() };
    // Made for this printer, and for one whose plate begins in its middle.
    for middle in [room.middle(), [0.0; 2]] {
        layout::write(&file, &items, &feet, &|_| Ok(m.clone()), middle).unwrap();
        let r = slice(s, &p, &file, &tune, &d.join("work"), None, &|| false).unwrap();
        let [x, y] = room.middle();
        // The nozzle of this printer is not where the printer thinks; the slicer makes up for it.
        let off = p.machine["extruder_offset"][0].as_str().and_then(|o| o.split_once('x')?.1.parse::<f64>().ok()).filter(|_| s.make != Make::Prusa);
        let y = y - off.unwrap_or(0.0);
        let want = [[x - 80.0, x + 84.1], [y - 70.0, y + 59.1], [0.2, 40.0]];
        let got = r.info.reach.unwrap();
        println!("{:?} {:?} g {:?} {:?} {:.1} s", s.make, r.info.grams(), got, want, r.took_s);
        assert!(got.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.6), "{got:?} {want:?}");
        assert!((r.plates, r.info.grams().unwrap() > 10.0) == (1, true));
        // The project for the window has them at the same places.
        let to = d.join("window.3mf");
        slicer::project_for(s, &p, &file, &tune, &d.join("work"), &to, &|| false).unwrap();
        let again = slice(s, &p, &to, &Tune::default(), &d.join("work"), None, &|| false).unwrap().info.reach.unwrap();
        assert!(again.iter().flatten().zip(want.iter().flatten()).all(|(a, b)| (a - b).abs() < 0.6), "{again:?} {want:?}");
    }
}

#[cfg(unix)]
#[test]
fn a_real_slicer_keeps_the_places() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_REAL_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::os::unix::fs::symlink(profiles, d.path().join("system")).unwrap();
    let machine = "Elegoo Centauri Carbon 2 0.4 nozzle";
    std::fs::write(d.path().join("OrcaSlicer.conf"), serde_json::json!({"presets": {"machine": machine, "process": "0.20mm Standard @Elegoo CC2 0.4 nozzle", "filaments": ["Elegoo PLA @ECC2"]}, "orca_presets": [{"machine": machine, "process": "0.20mm Standard @Elegoo CC2 0.4 nozzle", "filament": "Elegoo PLA @ECC2"}]}).to_string()).unwrap();
    let s = Slicer { make: Make::Orca, exe: exe.into(), data: d.path().into() };
    check(&s, d.path(), ["skirt_loops", "brim_width"]);
    arranged(&s, d.path(), &[("brim_type", "outer_only"), ("brim_width", "5")]);
}

#[cfg(unix)]
#[test]
fn a_real_bambu_studio_keeps_the_places() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_BAMBU"), std::env::var_os("BUDDY_BAMBU_PROFILES")) else { return };
    for (machine, process, filament) in [("Bambu Lab A1 0.4 nozzle", "0.20mm Standard @BBL A1", "Generic PLA @BBL A1"), ("Bambu Lab P1S 0.4 nozzle", "0.20mm Standard @BBL X1C", "Generic PLA")] {
        let d = tempfile::tempdir().unwrap();
        std::os::unix::fs::symlink(&profiles, d.path().join("system")).unwrap();
        std::fs::write(d.path().join("BambuStudio.conf"), serde_json::json!({"presets": {"machine": machine, "process": process, "filaments": [filament]}}).to_string()).unwrap();
        let s = Slicer { make: Make::Bambu, exe: exe.clone().into(), data: d.path().into() };
        check(&s, d.path(), ["skirt_loops", "brim_width"]);
        arranged(&s, d.path(), &[("brim_type", "outer_only"), ("brim_width", "5")]);
    }
}

#[test]
fn a_real_prusaslicer_keeps_the_places() {
    let (Some(exe), Some(from)) = (std::env::var_os("BUDDY_REAL_PRUSA"), std::env::var_os("BUDDY_PRUSA_PROFILES")) else { return };
    let d = tempfile::tempdir().unwrap();
    std::fs::create_dir_all(d.path().join("vendor")).unwrap();
    std::fs::copy(Path::new(&from).join("PrusaResearch.ini"), d.path().join("vendor/PrusaResearch.ini")).unwrap();
    std::fs::write(d.path().join("PrusaSlicer.ini"), "[presets]\nprinter = Original Prusa MK4S 0.4 nozzle\nprint = 0.20mm SPEED @MK4S 0.4\nfilament = Prusament PLA @MK4S\n[vendor:PrusaResearch]\nmodel:MK4S = \"0.4\"\n").unwrap();
    check(&Slicer { make: Make::Prusa, exe: exe.into(), data: d.path().into() }, d.path(), ["skirts", "brim_width"]);
}
