//! The settings of the slicer, as they can be changed for one file.
//! With real programs: BUDDY_REAL_SLICER, BUDDY_REAL_PROFILES (Orca Slicer), BUDDY_REAL_PRUSA, BUDDY_PRUSA_PROFILES,
//! BUDDY_REAL_BAMBU, BUDDY_BAMBU_PROFILES.
#![cfg(unix)]
use buddy_core::options::{same, Opt};
use buddy_core::slicer::{known, options, profile, slice, Make, Profile, Slicer, Tune};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::{env, fs};

fn orca(d: &Path) -> Option<(Slicer, Profile)> {
    std::os::unix::fs::symlink(env::var_os("BUDDY_REAL_PROFILES")?, d.join("system")).unwrap();
    let (m, p, f) = ("Elegoo Centauri Carbon 2 0.4 nozzle", "0.20mm Standard @Elegoo CC2 0.4 nozzle", "Elegoo PLA @ECC2");
    fs::write(d.join("OrcaSlicer.conf"), serde_json::json!({"app": {"preset_folder": ""}, "presets": {"machine": m}, "orca_presets": [{"machine": m, "process": p, "filament": f}]}).to_string()).unwrap();
    let s = Slicer { make: Make::Orca, exe: env::var_os("BUDDY_REAL_SLICER")?.into(), data: d.into() };
    let p = profile(&s, &[]).unwrap();
    Some((s, p))
}

fn bambu(d: &Path) -> Option<(Slicer, Profile)> {
    std::os::unix::fs::symlink(env::var_os("BUDDY_BAMBU_PROFILES")?, d.join("system")).unwrap();
    fs::write(d.join("BambuStudio.conf"), serde_json::json!({"app": {"preset_folder": ""}, "presets": {"machine": "Bambu Lab A1 0.4 nozzle", "process": "0.20mm Standard @BBL A1", "filaments": ["Generic PLA @BBL A1"]}}).to_string()).unwrap();
    let s = Slicer { make: Make::Bambu, exe: env::var_os("BUDDY_REAL_BAMBU")?.into(), data: d.into() };
    let p = profile(&s, &[]).unwrap();
    Some((s, p))
}

fn prusa(d: &Path) -> Option<(Slicer, Profile)> {
    let exe = env::var_os("BUDDY_REAL_PRUSA")?.into();
    fs::create_dir_all(d.join("vendor")).unwrap();
    fs::copy(PathBuf::from(env::var_os("BUDDY_PRUSA_PROFILES")?).join("PrusaResearch.ini"), d.join("vendor/PrusaResearch.ini")).unwrap();
    fs::write(d.join("PrusaSlicer.ini"), "[presets]\nprinter = Original Prusa MK4S 0.4 nozzle\nprint = 0.20mm SPEED @MK4S 0.4\nfilament = Prusament PLA @MK4S\n[vendor:PrusaResearch]\nmodel:MK4S = \"0.4\"\n").unwrap();
    let s = Slicer { make: Make::Prusa, exe, data: d.into() };
    let p = profile(&s, &[]).unwrap();
    Some((s, p))
}

/// Values that differ from the one in use.
fn others(o: &Opt) -> Vec<String> {
    let v = o.value.as_deref();
    if o.switch {
        return vec![if v == Some("1") { "0" } else { "1" }.into()];
    }
    if !o.choices.is_empty() {
        return o.choices.iter().map(|c| c[0].to_string()).filter(|c| Some(c.as_str()) != v).collect();
    }
    let part = v.is_some_and(|v| v.ends_with('%'));
    let n: f64 = v.map_or(1.0, |v| v.trim_end_matches('%').parse().unwrap());
    // Less than zero stands for "found by the slicer".
    let n = if n < 0.0 && !o.signed { 1.0 } else { n };
    let n = if o.whole || ["%", "°", "mm/s", "mm/s²", "s"].contains(&o.unit) && n >= 2.0 { n + 1.0 } else { ((n + 0.05) * 1000.0).round() / 1000.0 };
    // A share can be above everything only for a few.
    let n = if o.unit == "%" && n > 100.0 { 90.0 } else { n };
    vec![format!("{n}{}", if part { "%" } else { "" })]
}

/// Every setting of the list, with every choice, reaches the real slicer.
fn all_arrive(s: &Slicer, p: &Profile, d: &Path) {
    let file = d.join("cube.stl");
    fs::write(&file, buddy_core::model::cube(8.0)).unwrap();
    let known = known(s, p, &d.join("known"), &|| false).unwrap();
    let list = options(s, p, &file, &Tune::default(), &known).unwrap();
    assert!(list.len() > 130, "{}", list.len());
    let jobs: Mutex<Vec<(String, String)>> = Mutex::new(list.iter().flat_map(|o| others(o).into_iter().map(|v| (o.key.clone(), o.clean(&v).unwrap_or_else(|why| panic!("{}: {why}", o.key))))).collect());
    eprintln!("{} known, {} in the list, {} runs", known.len(), list.len(), jobs.lock().unwrap().len());
    let bad = Mutex::new(Vec::new());
    std::thread::scope(|x| {
        for n in 0..4 {
            let (jobs, bad, file) = (&jobs, &bad, &file);
            x.spawn(move || loop {
                let Some((k, v)) = jobs.lock().unwrap().pop() else { return };
                let (work, keep) = (d.join(format!("work{n}")), d.join(format!("kept{n}.gcode")));
                let t = Tune { more: [(k.clone(), v.clone())].into(), supports: Some(k.contains("support") || k.contains("raft")), ..Tune::default() };
                match slice(s, p, file, &t, &work, Some(&keep), &|| false) {
                    Err(why) => bad.lock().unwrap().push(format!("{k} = {v}: {why}")),
                    Ok(_) => {
                        let g = fs::read_to_string(&keep).unwrap();
                        let is = g.lines().find_map(|l| l.strip_prefix("; ")?.strip_prefix(k.as_str())?.strip_prefix(" = ")).map(|v| v.trim().to_string());
                        if !is.as_deref().is_some_and(|is| same(is.split(',').next().unwrap_or(""), &v) || is == v || is == ["disabled", "enabled"][usize::from(v == "1")]) {
                            bad.lock().unwrap().push(format!("{k} = {v}: the file says {is:?}"));
                        }
                    }
                }
            });
        }
    });
    let bad = bad.into_inner().unwrap();
    assert!(bad.is_empty(), "{} of them:\n{}", bad.len(), bad.join("\n"));
}

#[test]
fn a_real_orca_slicer_takes_every_setting() {
    let d = tempfile::tempdir().unwrap();
    if env::var_os("BUDDY_REAL_SLICER").is_none() { return }
    let (s, p) = orca(d.path()).unwrap();
    all_arrive(&s, &p, d.path());
}

#[test]
fn a_real_bambu_studio_takes_every_setting() {
    let d = tempfile::tempdir().unwrap();
    if env::var_os("BUDDY_REAL_BAMBU").is_none() { return }
    let (s, p) = bambu(d.path()).unwrap();
    all_arrive(&s, &p, d.path());
}

#[test]
fn a_real_prusaslicer_takes_every_setting() {
    let d = tempfile::tempdir().unwrap();
    if env::var_os("BUDDY_REAL_PRUSA").is_none() { return }
    let (s, p) = prusa(d.path()).unwrap();
    all_arrive(&s, &p, d.path());
}

/// A value that the slicer does not take is told, and not exchanged for another.
#[test]
fn a_real_slicer_refuses_a_wrong_value() {
    for (name, of) in [("BUDDY_REAL_SLICER", orca as fn(&Path) -> _), ("BUDDY_REAL_BAMBU", bambu)] {
        if env::var_os(name).is_some() { refuses(of) }
    }
}

fn refuses(of: fn(&Path) -> Option<(Slicer, Profile)>) {
    let d = tempfile::tempdir().unwrap();
    let (s, p) = of(d.path()).unwrap();
    let file = d.path().join("cube.stl");
    fs::write(&file, buddy_core::model::cube(8.0)).unwrap();
    for (k, v) in [("infill_direction", "4000"), ("overhang_fan_speed", "900"), ("filament_flow_ratio", "70")] {
        let r = slice(&s, &p, &file, &Tune { more: [(k.to_string(), v.to_string())].into(), ..Tune::default() }, &d.path().join("work"), None, &|| false);
        assert!(r.unwrap_err().starts_with(&format!("{} does not take this value. ", s.make.name())), "{k}");
    }
}
