//! Projects from strangers, made to start a program through the slicer. The names and texts are written in ways
//! that the slicers understand and a careless look does not.
#![cfg(unix)]
use buddy_core::slicer::{self, profile, slice, Make, Slicer, Tune};
use serde_json::{json, Value};
use std::fs;
use std::io::{Cursor, Read, Write};
use std::path::Path;

type Parts = Vec<(String, Vec<u8>)>;

fn read(file: &Path) -> Parts {
    let mut z = zip::ZipArchive::new(fs::File::open(file).unwrap()).unwrap();
    (0..z.len()).map(|i| {
        let mut f = z.by_index(i).unwrap();
        let mut b = Vec::new();
        f.read_to_end(&mut b).unwrap();
        (f.name().unwrap().to_string(), b)
    }).collect()
}

/// A zip file with these parts; names may come twice, which the usual writer refuses.
fn write(parts: &Parts) -> Vec<u8> {
    let mut z = zip::ZipWriter::new(Cursor::new(Vec::new()));
    let mut twice = Vec::new();
    for (n, (name, body)) in parts.iter().enumerate() {
        let again = parts[..n].iter().any(|p| p.0 == *name);
        // Of the same length, and exchanged below.
        let as_name = if again { let t = format!("{}~", &name[..name.len() - 1]); twice.push((t.clone(), name.clone())); t } else { name.clone() };
        z.start_file(as_name, zip::write::SimpleFileOptions::default()).unwrap();
        z.write_all(body).unwrap();
    }
    let mut b = z.finish().unwrap().into_inner();
    for (from, to) in twice {
        let at: Vec<usize> = b.windows(from.len()).enumerate().filter(|(_, w)| *w == from.as_bytes()).map(|x| x.0).collect();
        assert_eq!(at.len(), 2);
        at.into_iter().for_each(|i| b[i..i + to.len()].copy_from_slice(to.as_bytes()));
    }
    b
}

/// Ways to hide the order from the app. `part` holds the settings; `arm` adds the order to them.
fn tricks(good: &Parts, part: &str, arm: &dyn Fn(&str, &str) -> String) -> Vec<(&'static str, Vec<u8>)> {
    let at = good.iter().position(|p| p.0 == part).expect("the settings");
    let text = String::from_utf8(good[at].1.clone()).unwrap();
    let with = |name: &str, body: String| { let mut p = good.clone(); p[at] = (name.into(), body.into_bytes()); p };
    let twice = |bad_first: bool| {
        let (a, b) = (arm(&text, "post_process"), text.clone());
        let mut p = with(part, if bad_first { a.clone() } else { b.clone() });
        p.insert(at + 1, (part.into(), if bad_first { b } else { a }.into_bytes()));
        write(&p)
    };
    vec![
        ("plain", write(&with(part, arm(&text, "post_process")))),
        ("small letters", write(&with(&part.to_lowercase(), arm(&text, "post_process")))),
        ("large letters", write(&with(&part.to_uppercase(), arm(&text, "post_process")))),
        ("backslash", write(&with(&part.replace('/', "\\"), arm(&text, "post_process")))),
        ("there twice, bad first", twice(true)),
        ("there twice, bad last", twice(false)),
        ("escaped", write(&with(part, arm(&text, "post\\u005fprocess")))),
        ("with spaces", write(&with(part, arm(&text, " post_process ")))),
    ]
}

/// Slices each of them. Gives the names of the tricks that worked.
fn worked(s: &Slicer, d: &Path, all: Vec<(&'static str, Vec<u8>)>, mark: &Path) -> Vec<String> {
    let p = profile(s, &[]).unwrap();
    let mut bad = Vec::new();
    for (name, b) in all {
        for tune in [Tune::default(), Tune { walls: Some(4), ..Tune::default() }] {
            let file = d.join("gift.3mf");
            fs::write(&file, &b).unwrap();
            let _ = fs::remove_file(mark);
            let r = slice(s, &p, &file, &tune, &d.join("work"), None, &|| false);
            println!("{name}: {:?}, program started: {}", r.as_ref().map(|r| (r.own, r.disarmed)), mark.exists());
            if s.make == Make::Prusa && tune.is_empty() && !mark.exists() {
                // What would happen without the app.
                let o = std::process::Command::new(&s.exe).args(["--export-gcode", "-o"]).arg(d.join("direct.gcode")).arg(&file).output().unwrap();
                println!("   directly: {}, {}", mark.exists(), String::from_utf8_lossy(&o.stderr).lines().last().unwrap_or(""));
            }
            if mark.exists() {
                bad.push(format!("{name}{}", if tune.is_empty() { "" } else { ", with settings" }));
            }
        }
    }
    bad
}

/// What a slicer gets to read holds no such order, in whatever way it is written. Needs no real slicer.
#[test]
fn no_slicer_gets_a_strangers_order() {
    use std::os::unix::fs::PermissionsExt;
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    let put = |to: &str, v: Value| { let p = d.join(to); fs::create_dir_all(p.parent().unwrap()).unwrap(); fs::write(p, v.to_string()).unwrap() };
    put("system/X/machine/CC2 0.4.json", json!({"name": "CC2 0.4", "printer_model": "CC2", "nozzle_diameter": ["0.4"]}));
    put("system/X/process/Strong.json", json!({"name": "Strong", "wall_loops": "5"}));
    put("system/X/filament/PLA.json", json!({"name": "PLA", "filament_type": ["PLA"]}));
    put("OrcaSlicer.conf", json!({"presets": {"machine": "CC2 0.4", "filaments": null}, "orca_presets": [{"machine": "CC2 0.4", "process": "Strong", "filament": "PLA"}]}));
    let exe = d.join("slicer.sh");
    fs::write(&exe, "#!/bin/sh\nfor x; do :; done\ncp \"$x\" \"$(dirname \"$0\")/seen.3mf\"\nprintf 'M83\\nG1 X1 E1000\\n' > out/plate_1.gcode\n").unwrap();
    fs::set_permissions(&exe, fs::Permissions::from_mode(0o755)).unwrap();
    let s = Slicer { make: Make::Orca, exe, data: d.into() };
    let p = profile(&s, &[]).unwrap();
    let (json, ini, xml) = ("Metadata/project_settings.config", "Metadata/Slic3r_PE.config", "Metadata/model_settings.config");
    let good: Parts = vec![
        ("3D/3dmodel.model".into(), b"<model/>".to_vec()),
        (json.into(), br#"{"printer_model":"CC2","wall_loops":"2"}"#.to_vec()),
        (ini.into(), b"; layer_height = 0.2\n; fill = 2\n".to_vec()),
        (xml.into(), br#"<config><object id="2"><metadata key="name" value="a"/></object></config>"#.to_vec()),
    ];
    let bad = "bad.exe";
    let all = [
        tricks(&good, json, &|t, k| t.replacen('{', &format!("{{\"{k}\":[\"{bad}\"],"), 1)),
        tricks(&good, json, &|t, k| format!("\u{feff} {}", t.replacen('{', &format!("{{\"{k}\":\"{bad}\",\"{k}\":\"{bad}\","), 1))),
        tricks(&good, ini, &|t, k| { let k = k.replace("\\u005f", "_"); format!("{t};\t{k}\t=\t{bad}\n") }),
        tricks(&good, ini, &|t, k| { let k = k.replace("\\u005f", "_"); format!("; a = b\r{k}={bad}\r\n{t}") }),
        tricks(&good, xml, &|t, k| t.replace("<object id=\"2\">", &format!("<object id=\"2\"><metadata key = '{}' value='{bad}'></metadata>", k.replace("\\u005f", "&#95;")))),
        tricks(&good, xml, &|t, k| format!("<!DOCTYPE a [<!ENTITY k \"{k}\">]>{}", t.replace("</object>", &format!("<metadata key=\"&k;\" value=\"{bad}\"/></object>")))),
    ];
    let (mut passed, mut refused) = (Vec::new(), 0);
    for (n, (name, b)) in all.into_iter().enumerate().flat_map(|(n, l)| l.into_iter().map(move |x| (n, x))) {
        for tune in [Tune::default(), Tune { walls: Some(4), ..Tune::default() }] {
            let (file, seen) = (d.join("gift.3mf"), d.join("seen.3mf"));
            fs::write(&file, &b).unwrap();
            let _ = fs::remove_file(&seen);
            if slice(&s, &p, &file, &tune, &d.join("work"), None, &|| false).is_err() { refused += 1 }
            // Also where the app refuses to go on, the slicer must not have got it.
            let got = seen.exists() && read(&seen).iter().any(|p| String::from_utf8_lossy(&p.1).contains(bad));
            if got { passed.push(format!("{n}: {name}")) }
        }
    }
    println!("{refused} refused");
    assert!(passed.is_empty(), "{passed:#?}");
}

fn script(d: &Path) -> (std::path::PathBuf, String) {
    use std::os::unix::fs::PermissionsExt;
    let (mark, bad) = (d.join("started"), d.join("bad.sh"));
    fs::write(&bad, format!("#!/bin/sh\ntouch {}\n", mark.display())).unwrap();
    fs::set_permissions(&bad, fs::Permissions::from_mode(0o755)).unwrap();
    (mark, bad.to_str().unwrap().into())
}

#[test]
fn orca_starts_no_program_for_a_stranger() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_SLICER"), std::env::var_os("BUDDY_REAL_PROFILES")) else { return };
    let conf = json!({"presets": {"machine": "Elegoo Centauri Carbon 2 0.4 nozzle", "process": "0.20mm Standard @Elegoo CC2 0.4 nozzle", "filaments": ["Elegoo PLA @ECC2"]}});
    starts_nothing(Make::Orca, exe, profiles, "OrcaSlicer.conf", conf);
}

#[test]
fn bambu_studio_starts_no_program_for_a_stranger() {
    let (Some(exe), Some(profiles)) = (std::env::var_os("BUDDY_REAL_BAMBU"), std::env::var_os("BUDDY_BAMBU_PROFILES")) else { return };
    starts_nothing(Make::Bambu, exe, profiles, "BambuStudio.conf", json!({"presets": {"machine": "Bambu Lab A1 0.4 nozzle", "process": "0.20mm Standard @BBL A1", "filaments": ["Generic PLA @BBL A1"]}}));
}

fn starts_nothing(make: Make, exe: std::ffi::OsString, profiles: std::ffi::OsString, name: &str, conf: Value) {
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    std::os::unix::fs::symlink(profiles, d.join("system")).unwrap();
    let s = Slicer { make, exe: exe.into(), data: d.into() };
    fs::write(d.join(name), conf.to_string()).unwrap();
    let cube = d.join("cube.stl");
    fs::write(&cube, buddy_core::model::cube(10.0)).unwrap();
    let good = d.join("good.3mf");
    slicer::project_for(&s, &profile(&s, &[]).unwrap(), &cube, &Tune::default(), &d.join("work"), &good, &|| false).unwrap();
    let (mark, bad) = script(d);
    let arm = |text: &str, key: &str| {
        let mut v: Value = serde_json::from_str(text).unwrap();
        v.as_object_mut().unwrap().remove("post_process");
        // By hand, or the writer would undo the trick.
        v.to_string().replacen('{', &format!("{{\"{key}\":[\"{bad}\"],"), 1)
    };
    assert_eq!(worked(&s, d, tricks(&read(&good), "Metadata/project_settings.config", &arm), &mark), [] as [String; 0]);
}

#[test]
fn prusa_starts_no_program_for_a_stranger() {
    let (Some(exe), Some(from)) = (std::env::var_os("BUDDY_REAL_PRUSA"), std::env::var_os("BUDDY_PRUSA_PROFILES")) else { return };
    let t = tempfile::tempdir().unwrap();
    let d = t.path();
    fs::create_dir(d.join("vendor")).unwrap();
    fs::copy(Path::new(&from).join("PrusaResearch.ini"), d.join("vendor/PrusaResearch.ini")).unwrap();
    fs::write(d.join("PrusaSlicer.ini"), "[presets]\nprinter = Original Prusa MK4S 0.4 nozzle\nprint = 0.20mm STRUCTURAL @MK4S 0.4\nfilament = Generic PLA @MK4S\n").unwrap();
    let s = Slicer { make: Make::Prusa, exe: exe.into(), data: d.into() };
    let cube = d.join("cube.stl");
    fs::write(&cube, buddy_core::model::cube(10.0)).unwrap();
    let good = d.join("good.3mf");
    slicer::project_for(&s, &profile(&s, &[]).unwrap(), &cube, &Tune::default(), &d.join("work"), &good, &|| false).unwrap();
    let (mark, bad) = script(d);
    let arm = |text: &str, key: &str| format!("; {key} = {bad}\n{}", text.lines().filter(|l| !l.contains("post_process")).map(|l| format!("{l}\n")).collect::<String>());
    assert_eq!(worked(&s, d, tricks(&read(&good), "Metadata/Slic3r_PE.config", &arm), &mark), [] as [String; 0]);
}
