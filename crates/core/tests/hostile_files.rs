//! Print files that were made to exhaust the computer. Each must be refused, or read within limits.
//! The memory is measured, so the cases run one after another in one test.
use buddy_core::model::{self, Fill};
use buddy_core::slicer;
use buddy_recorder::{bgcode, gcode, layers};
use std::alloc::{GlobalAlloc, Layout, System};
use std::fs::{self, File};
use std::io::{BufReader, Write};
use std::path::Path;
use std::sync::atomic::{AtomicUsize, Ordering::Relaxed};
use std::time::Instant;

struct Counted;
static NOW: AtomicUsize = AtomicUsize::new(0);
static MOST: AtomicUsize = AtomicUsize::new(0);

// Safety: passes everything on to the system's own.
unsafe impl GlobalAlloc for Counted {
    unsafe fn alloc(&self, l: Layout) -> *mut u8 {
        MOST.fetch_max(NOW.fetch_add(l.size(), Relaxed) + l.size(), Relaxed);
        unsafe { System.alloc(l) }
    }
    unsafe fn dealloc(&self, p: *mut u8, l: Layout) {
        NOW.fetch_sub(l.size(), Relaxed);
        unsafe { System.dealloc(p, l) }
    }
    unsafe fn realloc(&self, p: *mut u8, l: Layout, new: usize) -> *mut u8 {
        let now = NOW.fetch_add(new, Relaxed) + new;
        MOST.fetch_max(now, Relaxed);
        NOW.fetch_sub(l.size(), Relaxed);
        unsafe { System.realloc(p, l, new) }
    }
}

#[global_allocator]
static ALL: Counted = Counted;

/// Everything that the app does with a file without being asked.
fn read(f: &Path) -> String {
    let m = model::load(f, "", Fill::default());
    let seen = match &m {
        Ok(m) => {
            let x = model::facts(m);
            let n = model::draw(&m.parts, 256, 0.6, 0.5, [200; 3]).len();
            format!("{} parts, {:?}, picture of {n} bytes", m.parts.len(), x.cm3.map(f64::round))
        }
        Err(e) => e.clone(),
    };
    drop(m);
    let _ = slicer::label(f);
    if let Ok(r) = bgcode::open(BufReader::new(File::open(f).unwrap())).filter_gcode(f) {
        let _ = gcode::analyse(r);
        let r = bgcode::open(BufReader::new(File::open(f).unwrap())).unwrap();
        let _ = layers::Index::read(r);
    }
    seen
}

trait Only<T> { fn filter_gcode(self, f: &Path) -> Result<T, ()>; }
impl<T> Only<T> for std::io::Result<T> {
    fn filter_gcode(self, f: &Path) -> Result<T, ()> {
        if f.extension().is_some_and(|x| x == "gcode" || x == "bgcode") { self.map_err(|_| ()) } else { Err(()) }
    }
}

fn zip(to: &Path, parts: &[(&str, &[u8], &[u8], usize, &[u8])]) {
    let mut z = zip::ZipWriter::new(std::io::BufWriter::new(File::create(to).unwrap()));
    let o = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(1)).large_file(true);
    for (name, head, body, times, tail) in parts {
        z.start_file(*name, o).unwrap();
        z.write_all(head).unwrap();
        let per = (1 << 16) / body.len().max(1) + 1;
        let lump = body.repeat(per);
        for _ in 0..times.div_ceil(per) {
            z.write_all(&lump).unwrap();
        }
        z.write_all(tail).unwrap();
    }
    z.finish().unwrap();
}

/// A binary STL of large triangles, all over the plate.
fn big_triangles(to: &Path, n: u32) {
    let mut f = std::io::BufWriter::new(File::create(to).unwrap());
    f.write_all(&[0; 80]).unwrap();
    f.write_all(&n.to_le_bytes()).unwrap();
    for i in 0..n {
        let z = (i % 1000) as f32 / 10.0;
        let mut b = [0u8; 50];
        for (k, v) in [0.0, 0.0, z, 0.0, 250.0, z, 250.0, 0.0, z + 1.0].iter().enumerate() {
            b[12 + k * 4..16 + k * 4].copy_from_slice(&(*v as f32).to_le_bytes());
        }
        f.write_all(&b).unwrap();
    }
    f.flush().unwrap();
}

const HEAD: &[u8] = b"<model unit=\"millimeter\"><resources><object id=\"1\"><mesh><vertices>";

#[test]
fn files_cannot_exhaust_the_computer() {
    let t = tempfile::tempdir().unwrap();
    let only = std::env::var("BUDDY_ONLY").ok();
    let zeros = |p: &Path| File::create(p).unwrap().set_len(1_400_000_000).unwrap();
    type Make<'a> = Box<dyn Fn(&Path) + 'a>;
    let cases: Vec<(&str, &str, Make)> = vec![
        ("one endless line", "obj", Box::new(zeros)),
        ("one endless line", "stl", Box::new(zeros)),
        ("one endless line", "gcode", Box::new(zeros)),
        ("endless text between the marks", "3mf", Box::new(|p| zip(p, &[("3D/3dmodel.model", HEAD, b" ", 1_000_000_000, b"")]))),
        ("an endless mark", "3mf", Box::new(|p| zip(p, &[("3D/3dmodel.model", b"<model a=\"", b">", 1_000_000_000, b"")]))),
        ("too many points", "3mf", Box::new(|p| zip(p, &[("3D/3dmodel.model", HEAD, b"<vertex x=\"1\" y=\"1\" z=\"1\"/>", 50_000_000, b"")]))),
        ("too many pieces", "3mf", Box::new(|p| zip(p, &[("3D/3dmodel.model", b"<model><build>", b"<item objectid=\"1\"/>", 15_000_000, b"</build></model>")]))),
        ("too many objects", "3mf", Box::new(|p| zip(p, &[("3D/3dmodel.model", b"<model>", b"<object id=\"1\"><components><component objectid=\"2\"/></components></object>", 8_000_000, b"</model>")]))),
        ("large settings", "3mf", Box::new(|p| zip(p, &[("Metadata/project_settings.config", b"{\"a\":[", b"1,", 30_000_000, b"1]}")]))),
        ("large old settings", "3mf", Box::new(|p| zip(p, &[("Metadata/Slic3r_PE.config", b"", b"\na=", 20_000_000, b"")]))),
        ("large notes", "3mf", Box::new(|p| zip(p, &[("Metadata/model_settings.config", b"<config><object id=\"1\">", b"<part id=\"1\" subtype=\"a\"/>", 2_400_000, b"</object></config>")]))),
        ("many bombs", "3mf", Box::new(|p| {
            let names: Vec<String> = (0..12).map(|n| format!("3D/{n}.model")).collect();
            let all: Vec<_> = names.iter().map(|n| (n.as_str(), HEAD, &b"<a/>"[..], 40_000_000, &b""[..])).collect();
            zip(p, &all)
        })),
        ("a large picture", "3mf", Box::new(|p| zip(p, &[("Metadata/thumbnail.png", b"", b"a", 300_000_000, b"")]))),
        ("large triangles", "stl", Box::new(|p| big_triangles(p, 400_000))),
        ("large triangles with supports", "3mf", Box::new(|p| {
            let mut v = Vec::new();
            for i in 0..1000 {
                let z = i as f32 / 10.0;
                write!(v, "<vertex x=\"0\" y=\"0\" z=\"{z}\"/><vertex x=\"0\" y=\"250\" z=\"{z}\"/><vertex x=\"250\" y=\"0\" z=\"{}\"/>", z + 1.0).unwrap();
            }
            let mut f = String::from("</vertices><triangles>");
            for i in 0..400_000 { f += &format!("<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", i % 1000 * 3, i % 1000 * 3 + 1, i % 1000 * 3 + 2) }
            f += "</triangles></mesh></object></resources><build><item objectid=\"1\"/></build></model>";
            let head = [HEAD, &v].concat();
            zip(p, &[("Metadata/project_settings.config", b"{\"enable_support\":\"1\"}", b"", 0, b""), ("3D/3dmodel.model", &head, b"", 0, f.as_bytes())]);
        })),
        ("endless settings in binary G-code", "bgcode", Box::new(|p| {
            // Many blocks of settings, each packed well.
            let one = bgcode::sample(&"a=b\n".repeat(4_000_000), "M83\n");
            fs::write(p, one).unwrap();
        })),
    ];
    let mut bad = Vec::new();
    for (what, kind, make) in &cases {
        if only.as_ref().is_some_and(|o| !what.contains(o.as_str())) {
            continue;
        }
        let f = t.path().join(format!("a.{kind}"));
        make(&f);
        let size = f.metadata().unwrap().len() / 1000;
        let before = NOW.load(Relaxed);
        MOST.store(before, Relaxed);
        let start = Instant::now();
        let said = read(&f);
        let (mb, s) = ((MOST.load(Relaxed) - before) / 1_000_000, start.elapsed().as_secs_f64());
        println!("{what}, {kind} of {size} KB: {mb} MB, {s:.1} s: {said}");
        // The tests are not built for speed; the app is several times faster.
        if mb > 450 || s > 60.0 {
            bad.push(format!("{what} ({kind}): {mb} MB, {s:.0} s"));
        }
        fs::remove_file(f).unwrap();
    }
    assert!(bad.is_empty(), "{bad:#?}");
}
