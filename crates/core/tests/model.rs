//! Shapes, pictures and estimates from small files made here.
use buddy_core::model::{bounds, facts, load, picture, Fill, VIEW};
use std::io::Write;
use std::path::PathBuf;

type P = [f32; 3];

fn cube(x: f32, y: f32, z: f32) -> (Vec<P>, Vec<[usize; 3]>) {
    let p = (0..8).map(|i| [if i & 1 > 0 { x } else { 0. }, if i & 2 > 0 { y } else { 0. }, if i & 4 > 0 { z } else { 0. }]).collect();
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6]];
    (p, quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).collect())
}

fn stl(s: (Vec<P>, Vec<[usize; 3]>)) -> Vec<u8> {
    let mut b = b"solid but binary".to_vec();
    b.resize(80, 0);
    b.extend((s.1.len() as u32).to_le_bytes());
    for f in &s.1 {
        b.extend([0; 12]);
        f.iter().for_each(|i| s.0[*i].iter().for_each(|v| b.extend(v.to_le_bytes())));
        b.extend([0; 2]);
    }
    b
}

fn mesh(s: (Vec<P>, Vec<[usize; 3]>)) -> String {
    let v: String = s.0.iter().map(|p| format!("<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2])).collect();
    let t: String = s.1.iter().map(|f| format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", f[0], f[1], f[2])).collect();
    format!("<mesh><vertices>{v}</vertices><triangles>{t}</triangles></mesh>")
}

fn model(body: &str) -> String {
    format!("<?xml version=\"1.0\"?><model unit=\"millimeter\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\" xmlns:p=\"http://schemas.microsoft.com/3dmanufacturing/production/2015/06\">{body}</model>")
}

struct Dir(PathBuf);
impl Dir {
    fn new(n: &str) -> Self {
        let d = std::env::temp_dir().join(format!("buddy-model-{n}-{}", std::process::id()));
        std::fs::create_dir_all(&d).unwrap();
        Dir(d)
    }
    fn put(&self, n: &str, b: &[u8]) -> PathBuf {
        std::fs::write(self.0.join(n), b).unwrap();
        self.0.join(n)
    }
    fn zip(&self, n: &str, files: &[(&str, &str)]) -> PathBuf {
        let mut z = zip::ZipWriter::new(std::fs::File::create(self.0.join(n)).unwrap());
        for (n, b) in files {
            z.start_file(*n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(b.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        self.0.join(n)
    }
}
impl Drop for Dir {
    fn drop(&mut self) {
        let _ = std::fs::remove_dir_all(&self.0);
    }
}

#[test]
fn stl_and_obj_give_the_same_numbers_as_the_slicer_within_ten_percent() {
    let d = Dir::new("plain");
    let a = facts(&load(&d.put("a.STL", &stl(cube(40., 40., 40.))), "", Fill::default()).unwrap());
    assert_eq!((a.size, a.own), (Some([40.0; 3]), false));
    // PrusaSlicer 2.7.2 says 20.98 g and 25 min for this cube.
    let g = a.cm3.unwrap() * 1.24;
    assert!((g / 20.98 - 1.0).abs() < 0.1, "{g}");
    assert!((a.time_s.unwrap() / 1501.0 - 1.0).abs() < 0.35, "{a:?}");
    let full = facts(&load(&d.0.join("a.STL"), "", Fill { infill: 100.0, ..Fill::default() }).unwrap()).cm3.unwrap();
    assert!((full - 64.0).abs() < 1.5, "{full}");

    let (p, f) = cube(40., 40., 40.);
    let text: String = p.iter().map(|p| format!("v {} {} {}\n", p[0], p[1], p[2])).chain(f.iter().map(|f| format!("f {}/1 {}/1 {}/1\n", f[0] + 1, f[1] + 1, f[2] + 1))).collect();
    assert_eq!(facts(&load(&d.put("a.obj", text.as_bytes()), "", Fill::default()).unwrap()).cm3, a.cm3);
    let text: String = f.iter().map(|f| format!("facet normal 0 0 0\nouter loop\n{}endloop\nendfacet\n", f.iter().map(|i| format!("vertex {} {} {}\n", p[*i][0], p[*i][1], p[*i][2])).collect::<String>())).collect();
    assert_eq!(facts(&load(&d.put("b.stl", format!("solid x\n{text}endsolid x\n").as_bytes()), "", Fill::default()).unwrap()).cm3, a.cm3);
}

#[test]
fn orca_project_uses_its_parts_and_settings() {
    let d = Dir::new("orca");
    let main = model("<resources><object id=\"3\" type=\"model\"><components><component p:path=\"/3D/Objects/a.model\" objectid=\"1\" transform=\"1 0 0 0 1 0 0 0 1 0 0 0\"/><component p:path=\"/3D/Objects/a.model\" objectid=\"2\" transform=\"1 0 0 0 1 0 0 0 1 100 0 0\"/></components></object></resources><build><item objectid=\"3\" transform=\"0 1 0 -1 0 0 0 0 2 50 60 0\"/><item objectid=\"3\" printable=\"0\"/></build>");
    let parts = model(&format!("<resources><object id=\"1\" type=\"model\">{}</object><object id=\"2\" type=\"model\">{}</object></resources><build/>", mesh(cube(10., 20., 5.)), mesh(cube(9., 9., 9.))));
    let files = [
        ("3D/3dmodel.model", main.as_str()),
        ("3D/Objects/a.model", parts.as_str()),
        ("Metadata/project_settings.config", r#"{"wall_loops":"4","sparse_infill_density":"30%","layer_height":"0.28","filament_type":["PETG"],"enable_support":"0"}"#),
        ("Metadata/model_settings.config", r#"<config><object id="3"><metadata key="wall_loops" value="6"/><part id="1" subtype="normal_part"><metadata key="wall_loops" value="1"/></part><part id="2" subtype="modifier_part"/></object></config>"#),
    ];
    let m = load(&d.zip("p.3mf", &files), "", Fill::default()).unwrap();
    // Turned by 90 degrees and twice as tall; the modifier and the second item are not printed.
    assert_eq!(bounds(&m.parts).unwrap(), ([30., 60., 0.], [50., 70., 10.]));
    let f = facts(&m);
    let fill = f.fill.unwrap();
    assert_eq!((fill.walls, fill.infill, fill.layer), (6.0, 30.0, 0.28));
    assert!(f.own);
    assert_eq!((f.material.as_deref(), f.sliced), (Some("PETG"), None));

    let mut done = files.to_vec();
    done.push(("Metadata/slice_info.config", r#"<config><plate><metadata key="index" value="1"/><metadata key="prediction" value="3600"/><metadata key="weight" value="12.5"/></plate></config>"#));
    assert_eq!(facts(&load(&d.zip("q.3mf", &done), "", Fill::default()).unwrap()).sliced, Some((12.5, 3600.0)));
}

#[test]
fn pictures_from_the_shape_and_from_the_slicer() {
    let d = Dir::new("pictures");
    let m = load(&d.put("a.stl", &stl(cube(40., 20., 10.))), "", Fill::default()).unwrap();
    let a = picture(&m, 96, VIEW.0, VIEW.1, [200, 100, 50]).unwrap();
    assert!(a.starts_with("data:image/png;base64,") && a.len() > 400);
    assert_ne!(Some(a), picture(&m, 96, 2.0, VIEW.1, [200, 100, 50]));

    let g = "; HEADER\n; thumbnail begin 32x32 4\n; QUJD\n; thumbnail end\n; thumbnail begin 300x300 8\n; QUJD\n; REVG\n; thumbnail end\nG1 X1\n";
    let m = load(&d.put("a.gcode", g.as_bytes()), "", Fill::default()).unwrap();
    assert_eq!(picture(&m, 96, 0., 0., [0; 3]).unwrap(), "data:image/png;base64,QUJDREVG");
    assert_eq!(picture(&load(&d.put("b.gcode", b"G1 X1\n"), "", Fill::default()).unwrap(), 96, 0., 0., [0; 3]), None);
}

#[test]
fn damaged_files_are_refused_with_a_reason() {
    let d = Dir::new("damaged");
    let mut cut = stl(cube(40., 40., 40.));
    cut.truncate(300);
    assert!(load(&d.put("cut.stl", &cut), "", Fill::default()).is_ok(), "what is there is shown");
    let mut odd = stl(cube(40., 40., 40.));
    odd[96..100].copy_from_slice(&f32::NAN.to_le_bytes());
    assert!(facts(&load(&d.put("odd.stl", &odd), "", Fill::default()).unwrap()).cm3.unwrap().is_finite());
    for (n, b) in [("a.stl", &b""[..]), ("b.stl", b"x"), ("c.stl", &[0xff; 100]), ("d.3mf", b"PK"), ("e.obj", b"v 1 2\nf 9 9 9\n"), ("f.step", b"x")] {
        assert!(load(&d.put(n, b), "", Fill::default()).is_err(), "{n}");
    }
    // Parts that hold each other must not go on for ever.
    let round = model("<resources><object id=\"1\"><components><component objectid=\"1\"/><component objectid=\"1\"/></components></object></resources><build><item objectid=\"1\"/></build>");
    assert!(load(&d.zip("round.3mf", &[("3D/3dmodel.model", &round)]), "", Fill::default()).is_err());
    assert!(load(&d.zip("cut.3mf", &[("3D/3dmodel.model", "<model><build><item")]), "", Fill::default()).is_err());
}
