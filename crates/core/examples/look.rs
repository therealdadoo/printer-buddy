//! Prints what the app thinks of model files, and draws them: look [--png folder] files...
use buddy_core::model::{self, Fill};
use std::path::Path;
fn main() {
    let mut a: Vec<String> = std::env::args().skip(1).collect();
    let out = (a.first().map(String::as_str) == Some("--png")).then(|| { a.remove(0); a.remove(0) });
    let supports = std::env::var_os("SUPPORTS").is_some();
    for f in a {
        let p = Path::new(&f);
        let t = std::time::Instant::now();
        match model::load(p, "", Fill { supports, ..Fill::default() }) {
            Err(e) => println!("{f}: {e}"),
            Ok(m) => {
                let read = t.elapsed();
                let x = model::facts(&m);
                let w = m.parts.iter().map(model::work).fold([0.0; 5], |s, w| [s[0] + w.walls, s[1] + w.skin, s[2] + w.infill, s[3] + w.support, f64::max(s[4], w.layers)]);
                println!("{}\t{:.1}\t{:.0}\t{:.0?}\t{:.0?}\t{:?} read {read:.0?} all {:.0?} tris {}", p.file_name().unwrap().to_string_lossy(), x.cm3.unwrap_or(0.0) * 1.24, x.time_s.unwrap_or(0.0), w, x.size, x.sliced, t.elapsed(), m.parts.iter().map(|p| p.tris.len()).sum::<usize>());
                if let Some(o) = &out {
                    let b = model::draw(&m.parts, 400, model::VIEW.0, model::VIEW.1, [111, 195, 255]);
                    std::fs::write(Path::new(o).join(p.file_name().unwrap()).with_extension("png"), b).unwrap();
                }
            }
        }
    }
}
