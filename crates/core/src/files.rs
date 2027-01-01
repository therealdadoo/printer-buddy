//! Reads the folders with print files. Nothing in them is ever changed.
use crate::setup::{join, split, Key};
use crate::ledger::{e, Ledger, Ms, Res};
use crate::model::{Facts, Fill};
use crate::slicer::Tune;
use buddy_recorder::gcode::{self, GcodeInfo};
use rusqlite::params;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File};
use std::io::{BufRead, BufReader, Read};
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// A slicer may still be writing a file that changed less than this long ago.
pub(crate) const SETTLE_MS: i64 = 1500;
pub const UNSLICED: &str = "Needs slicing";
const MAX_DEPTH: usize = 12;
pub(crate) const MAX_FILES: usize = 20_000;

#[derive(Debug, Clone, Serialize)]
pub struct Folder {
    pub id: i64,
    pub path: String,
    pub deep: bool,
    /// Why the folder cannot be read right now.
    pub problem: Option<String>,
}

#[derive(Debug, Clone, PartialEq)]
pub struct PrintFile {
    pub folder: i64,
    pub path: String,
    /// Which plate of a sliced 3MF, or empty.
    pub plate: String,
    pub size: u64,
    pub mtime: Ms,
    /// When it came to this place, if the drive keeps that. Not remembered: it is read with the folder.
    pub added: Option<Ms>,
    pub info: Option<GcodeInfo>,
    pub problem: Option<String>,
}

impl PrintFile {
    pub fn name(&self) -> String {
        let n = Path::new(&self.path).file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
        if self.plate.is_empty() { n } else { format!("{n}, plate {}", self.plate) }
    }
}

#[derive(Clone, Copy, PartialEq)]
enum Type { Gcode, ThreeMf, Model }

fn type_of(p: &Path) -> Option<Type> {
    match p.extension()?.to_str()?.to_ascii_lowercase().as_str() {
        "gcode" | "gco" | "g" | "bgcode" => Some(Type::Gcode),
        "3mf" => Some(Type::ThreeMf),
        "stl" | "step" | "stp" | "obj" => Some(Type::Model),
        _ => None,
    }
}

pub(crate) fn is_print_file(p: &Path) -> bool {
    type_of(p).is_some()
}

/// What was read from the shape in a file, and which version of the file that was.
#[derive(Debug, Clone, PartialEq)]
pub struct Shape {
    pub size: u64,
    pub mtime: Ms,
    /// The settings that were assumed where the file has none.
    pub usual: String,
    pub facts: Facts,
    pub picture: bool,
}

/// What the user's slicer said about a file, and which version of the file that was.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Exact {
    pub size: u64,
    pub mtime: Ms,
    /// The settings it was sliced with; none if the file brought its own.
    pub key: Option<String>,
    /// Print and filament settings, by name.
    pub names: Option<[String; 2]>,
    pub info: Option<GcodeInfo>,
    pub problem: Option<String>,
    pub took_s: f64,
    pub peak_mb: Option<u64>,
    /// What was set for this file alone.
    #[serde(default)]
    pub tune: Tune,
    #[serde(default)]
    pub plates: usize,
    /// Name of the sliced file, while the app keeps it for printing.
    #[serde(default)]
    pub kept: Option<String>,
    /// How the app gave the settings to the slicer. Projects that were changed the first way may have
    /// been sliced without the changes.
    #[serde(default)]
    pub way: u8,
    /// Name of the slicer; none from before there was a choice.
    #[serde(default)]
    pub by: Option<String>,
}

impl Exact {
    pub fn is_for(&self, stamp: (u64, Ms)) -> bool {
        (self.size, self.mtime) == stamp
    }
}

impl Ledger {
    pub fn exacts(&self) -> Res<HashMap<Key, Exact>> {
        let mut q = self.db.prepare_cached("SELECT path, facts FROM exact").map_err(e)?;
        let r = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
        Ok(r.flatten().filter_map(|(p, x)| Some((split(p), serde_json::from_str::<Exact>(&x).ok()?))).filter(|(_, x)| x.way > 0 || x.key.is_some() || x.tune.is_empty()).collect())
    }

    pub fn save_exact(&self, k: &Key, x: &Exact) -> Res<()> {
        let facts = serde_json::to_string(x).map_err(e)?;
        self.db.execute("INSERT OR REPLACE INTO exact VALUES(?1,?2,?3,?4)", params![join(k), x.size as i64, x.mtime, facts]).map_err(e)?;
        Ok(())
    }

    pub fn tunes(&self) -> Res<HashMap<Key, Tune>> {
        let mut q = self.db.prepare_cached("SELECT path, data FROM tunes").map_err(e)?;
        let r = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
        Ok(r.flatten().filter_map(|(p, x)| Some((split(p), serde_json::from_str(&x).ok()?))).collect())
    }

    pub fn save_tune(&self, k: &Key, t: &Tune) -> Res<()> {
        if t.is_empty() {
            self.db.execute("DELETE FROM tunes WHERE path=?1", [join(k)]).map_err(e)?;
        } else {
            self.db.execute("INSERT OR REPLACE INTO tunes VALUES(?1,?2)", params![join(k), serde_json::to_string(t).map_err(e)?]).map_err(e)?;
        }
        Ok(())
    }

    /// The settings to assume for files that have none.
    pub fn usual_fill(&self) -> Fill {
        self.setting("fill").and_then(|s| serde_json::from_str(&s).ok()).unwrap_or_default()
    }

    pub fn shapes(&self) -> Res<HashMap<(String, String), Shape>> {
        let mut q = self.db.prepare_cached("SELECT path, plate, size, mtime, usual, facts, picture IS NOT NULL FROM shapes").map_err(e)?;
        let r = q
            .query_map([], |r| {
                let facts = serde_json::from_str(&r.get::<_, String>(5)?).unwrap_or_default();
                Ok(((r.get(0)?, r.get(1)?), Shape { size: r.get::<_, i64>(2)? as u64, mtime: r.get(3)?, usual: r.get(4)?, facts, picture: r.get(6)? }))
            })
            .map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }

    pub fn save_shape(&self, key: &(String, String), s: &Shape, picture: Option<&str>) -> Res<()> {
        let facts = serde_json::to_string(&s.facts).map_err(e)?;
        self.db.execute("INSERT OR REPLACE INTO shapes VALUES(?1,?2,?3,?4,?5,?6,?7)", params![key.0, key.1, s.size as i64, s.mtime, s.usual, facts, picture]).map_err(e)?;
        Ok(())
    }

    /// The small picture of a file.
    pub fn picture(&self, path: &str, plate: &str) -> Option<String> {
        self.db.query_row("SELECT picture FROM shapes WHERE path=?1 AND plate=?2", [path, plate], |r| r.get(0)).ok().flatten()
    }

    pub fn folders(&self) -> Res<Vec<Folder>> {
        let mut q = self.db.prepare_cached("SELECT id, path, deep FROM folders ORDER BY id").map_err(e)?;
        let r = q.query_map([], |r| Ok(Folder { id: r.get(0)?, path: r.get(1)?, deep: r.get(2)?, problem: None })).map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }

    pub fn add_folder(&self, path: &str, deep: bool) -> Res<()> {
        let p = Path::new(path.trim().trim_matches('"'));
        if !p.is_absolute() {
            return Err(format!("Give the full folder path, such as {}.", if cfg!(windows) { "D:\\Prints" } else { "/home/me/Prints" }));
        }
        if !p.is_dir() {
            return Err("That folder cannot be found.".into());
        }
        let path = p.to_string_lossy();
        self.db.execute("INSERT INTO folders(path, deep) VALUES(?1,?2) ON CONFLICT(path) DO UPDATE SET deep=?2", params![path, deep]).map_err(e)?;
        Ok(())
    }

    /// Forgets a folder. The files in it stay as they are.
    pub fn remove_folder(&self, id: i64) -> Res<()> {
        self.db.execute("DELETE FROM files WHERE folder=?1", [id]).map_err(e)?;
        self.db.execute("DELETE FROM folders WHERE id=?1", [id]).map_err(e)?;
        Ok(())
    }

    pub fn files(&self) -> Res<Vec<PrintFile>> {
        let mut q = self.db.prepare_cached("SELECT folder, path, plate, size, mtime, info, problem FROM files").map_err(e)?;
        let r = q
            .query_map([], |r| {
                Ok(PrintFile {
                    folder: r.get(0)?,
                    path: r.get(1)?,
                    plate: r.get(2)?,
                    size: r.get::<_, i64>(3)? as u64,
                    mtime: r.get(4)?,
                    added: None,
                    info: r.get::<_, Option<String>>(5)?.and_then(|s| serde_json::from_str(&s).ok()),
                    problem: r.get(6)?,
                })
            })
            .map_err(e)?;
        r.collect::<Result<_, _>>().map_err(e)
    }

    /// Replaces what is remembered about one folder.
    /// Writes what differs from `old`, which is what was written before.
    pub fn save_files(&self, folder: i64, old: &[PrintFile], files: &[PrintFile]) -> Res<()> {
        let key = |f: &'_ PrintFile| (f.path.clone(), f.plate.clone());
        let mut before: HashMap<_, &PrintFile> = old.iter().filter(|f| f.folder == folder).map(|f| (key(f), f)).collect();
        self.atomic(|s| {
            let mut q = s.db.prepare_cached("INSERT OR REPLACE INTO files VALUES(?1,?2,?3,?4,?5,?6,?7)").map_err(e)?;
            for f in files {
                // The time of arrival is not stored.
                if before.remove(&key(f)).is_some_and(|o| (o.size, o.mtime, &o.info, &o.problem) == (f.size, f.mtime, &f.info, &f.problem)) {
                    continue;
                }
                let info = f.info.as_ref().and_then(|i| serde_json::to_string(i).ok());
                q.execute(params![folder, f.path, f.plate, f.size as i64, f.mtime, info, f.problem]).map_err(e)?;
            }
            let mut q = s.db.prepare_cached("DELETE FROM files WHERE folder=?1 AND path=?2 AND plate=?3").map_err(e)?;
            for (path, plate) in before.keys() {
                q.execute(params![folder, path, plate]).map_err(e)?;
            }
            Ok(())
        })
    }
}

/// Reads one folder. Files that did not change since `known` are not opened again. Also tells whether
/// a file was left out because something still writes it, so that it is worth to look again soon.
pub fn scan(folder: &Folder, known: &[PrintFile], now: Ms) -> Result<(Vec<PrintFile>, bool), String> {
    let mut paths = Vec::new();
    walk(Path::new(&folder.path), folder.deep, 0, &mut paths).map_err(|x| match x.kind() {
        std::io::ErrorKind::NotFound => "The folder cannot be found. Is the drive connected?".to_string(),
        std::io::ErrorKind::PermissionDenied => "This computer does not allow the app to read this folder.".to_string(),
        _ => x.to_string(),
    })?;
    paths.sort_by(|a, b| a.0.cmp(&b.0));
    let mut before: HashMap<&str, Vec<&PrintFile>> = HashMap::new();
    for f in known.iter().filter(|f| f.folder == folder.id) {
        before.entry(&f.path).or_default().push(f);
    }
    let (mut out, mut soon) = (Vec::with_capacity(paths.len()), false);
    let ms = |t: std::io::Result<std::time::SystemTime>| t.ok().and_then(|t| t.duration_since(UNIX_EPOCH).ok()).map(|d| d.as_millis() as Ms);
    let changed = |m: &fs::Metadata| ms(m.modified()).unwrap_or(0);
    let added = |m: &fs::Metadata| ms(m.created()).filter(|t| *t > 0);
    for (path, kind, listed) in paths {
        let text = path.to_string_lossy().into_owned();
        let old = before.get(text.as_str());
        // Versions before 0.2.23 could not read binary files, and noted that.
        let same = |m: &fs::Metadata| old.filter(|o| o[0].size == m.len() && o[0].mtime == changed(m) && o[0].problem.as_deref() != Some("Binary G-code is not supported yet") && o.iter().all(|o| o.info.as_ref().is_none_or(|i| i.way == gcode::WAY)));
        // Windows gives these together with the names, so nothing more has to be asked for old files.
        if let Some((old, m)) = listed.as_ref().and_then(|m| same(m).zip(Some(m))) {
            out.extend(old.iter().map(|f| PrintFile { added: added(m), ..(*f).clone() }));
            continue;
        }
        let Ok(meta) = fs::metadata(&path) else { continue };
        if let Some(old) = same(&meta) {
            out.extend(old.iter().map(|f| PrintFile { added: added(&meta), ..(*f).clone() }));
            continue;
        }
        let mtime = changed(&meta);
        if (now - mtime).abs() < SETTLE_MS {
            soon = true;
            // Keep the old figures until the slicer has finished writing.
            out.extend(old.into_iter().flatten().map(|f| (*f).clone()));
            continue;
        }
        let row = |plate: String, info, problem: Option<&str>| PrintFile { folder: folder.id, path: text.clone(), plate, size: meta.len(), mtime, added: added(&meta), info, problem: problem.map(String::from) };
        match kind {
            Type::Model => out.push(row(String::new(), None, Some(UNSLICED))),
            Type::Gcode => match File::open(&path).and_then(|f| gcode::analyse(BufReader::with_capacity(1 << 18, f))) {
                Ok(i) if i.total_mm > 0.0 => out.push(row(String::new(), Some(i), None)),
                Ok(_) => out.push(row(String::new(), None, Some("No filament found in this file"))),
                Err(x) if x.kind() == std::io::ErrorKind::InvalidData => out.push(row(String::new(), None, Some("This binary G-code cannot be read"))),
                // Locked or half copied: try again soon.
                Err(_) => soon = true,
            },
            Type::ThreeMf => match plates(&path) {
                Ok(p) if p.is_empty() => out.push(row(String::new(), None, Some(UNSLICED))),
                Ok(p) => {
                    let one = p.len() == 1;
                    out.extend(p.into_iter().map(|(n, i)| row(if one { String::new() } else { n }, Some(i), None)));
                }
                Err(_) => out.push(row(String::new(), None, Some("This 3MF file cannot be read"))),
            },
        }
    }
    Ok((out, soon))
}

fn walk(dir: &Path, deep: bool, depth: usize, out: &mut Vec<(PathBuf, Type, Option<fs::Metadata>)>) -> std::io::Result<()> {
    for entry in fs::read_dir(dir)? {
        let Ok(entry) = entry else { continue };
        // Links are not followed, so a link to a parent folder cannot loop.
        let Ok(kind) = entry.file_type() else { continue };
        let path = entry.path();
        if entry.file_name().to_string_lossy().starts_with('.') || out.len() >= MAX_FILES {
            continue;
        }
        if kind.is_dir() && deep && depth < MAX_DEPTH {
            // One closed subfolder must not hide the rest.
            let _ = walk(&path, deep, depth + 1, out);
        } else if kind.is_file() {
            if let Some(t) = type_of(&path) {
                out.push((path, t, entry.metadata().ok()));
            }
        }
    }
    Ok(())
}

const MAX_PLATES_BYTES: u64 = 4 << 30;

/// The sliced plates inside a 3MF, which is a zip file.
fn plates(path: &Path) -> Result<Vec<(String, GcodeInfo)>, String> {
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(path).map_err(e)?)).map_err(e)?;
    let mut names: Vec<String> = z.file_names().flatten().map(|n| n.into_owned()).filter(|n| n.starts_with("Metadata/plate_") && n.ends_with(".gcode")).collect();
    // Slicers allow 36. Each one becomes a line in the list of files.
    if names.len() > 500 {
        return Err("it has too many plates".into());
    }
    names.sort();
    let mut out = Vec::new();
    // A small file can hold endless commands, well packed.
    let mut left = MAX_PLATES_BYTES;
    for n in names {
        let mut f = z.by_name(&n).map_err(e)?.take(left);
        let r: Box<dyn BufRead + '_> = Box::new(BufReader::with_capacity(1 << 18, &mut f));
        let info = gcode::analyse(r).map_err(e)?;
        left = f.limit();
        if left == 0 {
            return Err("it is too large".into());
        }
        if info.total_mm > 0.0 {
            out.push((n["Metadata/plate_".len()..n.len() - ".gcode".len()].to_string(), info));
        }
    }
    Ok(out)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Write;

    const G: &str = "; generated by ElegooSlicer 1.1.0 on 2026\n; filament_density: 1.24\nM83\nSET_PRINT_STATS_INFO CURRENT_LAYER=1\nG1 X1 E100\n; filament_type = PLA\n";

    #[test]
    fn binary_files_are_read_also_where_an_earlier_version_could_not() {
        let d = tempfile::tempdir().unwrap();
        let text = "M83\nSET_PRINT_STATS_INFO CURRENT_LAYER=1\nG1 X1 E100\n";
        fs::write(d.path().join("a.bgcode"), buddy_recorder::bgcode::sample("filament_type=PETG\nfilament_density=1.27\n", text)).unwrap();
        fs::write(d.path().join("b.bgcode"), [&b"GCDE\x01\0\0\0\0\0\x01\0\0\0"[..], &[0xFF; 60]].concat()).unwrap();
        let f = folder(d.path(), false);
        let far = Ms::MAX / 2;
        let (mut all, _) = scan(&f, &[], far).unwrap();
        let i = all[0].info.clone().unwrap();
        assert_eq!((i.total_mm, i.material.as_deref(), i.slicer.as_deref()), (100.0, Some("PETG"), Some("PrusaSlicer 2.9.0")));
        assert_eq!(all[1].problem.as_deref(), Some("This binary G-code cannot be read"));
        (all[0].info, all[0].problem) = (None, Some("Binary G-code is not supported yet".into()));
        assert!(scan(&f, &all, far).unwrap().0[0].info.is_some());
        let l = crate::slicer::label(&d.path().join("a.bgcode")).unwrap();
        assert_eq!((l.printer, l.diameter), (None, None));
    }

    fn folder(p: &Path, deep: bool) -> Folder {
        Folder { id: 1, path: p.to_string_lossy().into(), deep, problem: None }
    }

    #[test]
    fn finds_gcode_sliced_3mf_and_models_and_reads_changed_files_only() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.gcode"), G).unwrap();
        fs::write(d.path().join("Gear.STL"), "x").unwrap();
        fs::write(d.path().join("notes.txt"), "x").unwrap();
        fs::create_dir(d.path().join("sub")).unwrap();
        let mut z = zip::ZipWriter::new(File::create(d.path().join("sub/two.gcode.3mf")).unwrap());
        for n in ["Metadata/plate_1.gcode", "Metadata/plate_2.gcode", "3D/3dmodel.model"] {
            z.start_file(n, zip::write::SimpleFileOptions::default()).unwrap();
            z.write_all(G.as_bytes()).unwrap();
        }
        z.finish().unwrap();
        let later = now() + 60_000;
        assert_eq!(scan(&folder(d.path(), false), &[], later).unwrap().0.len(), 2);
        let mut all = scan(&folder(d.path(), true), &[], later).unwrap().0;
        let names: Vec<_> = all.iter().map(|f| f.name()).collect();
        assert_eq!(names, ["Gear.STL", "a.gcode", "two.gcode.3mf, plate 1", "two.gcode.3mf, plate 2"]);
        assert_eq!(all[0].problem.as_deref(), Some(UNSLICED));
        assert_eq!(all[1].info.as_ref().unwrap().material.as_deref(), Some("PLA"));
        // A marked copy comes back unchanged, so the file was not opened again.
        all[1].problem = Some("seen".into());
        assert_eq!(scan(&folder(d.path(), true), &all, later).unwrap().0, all);
    }

    #[test]
    fn waits_for_a_file_that_is_still_being_written_and_reports_a_missing_folder() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("a.gcode"), G).unwrap();
        assert_eq!(scan(&folder(d.path(), true), &[], now()).unwrap(), (vec![], true));
        assert!(scan(&folder(&d.path().join("gone"), true), &[], 0).unwrap_err().contains("drive"));
    }

    #[test]
    fn a_broken_3mf_is_listed_with_its_problem() {
        let d = tempfile::tempdir().unwrap();
        fs::write(d.path().join("bad.3mf"), "not a zip").unwrap();
        assert!(scan(&folder(d.path(), true), &[], now() + 9999).unwrap().0[0].problem.is_some());
    }

    #[test]
    fn numbers_that_may_miss_the_changes_are_forgotten() {
        let d = tempfile::tempdir().unwrap();
        let led = Ledger::open(&d.path().join("b.db")).unwrap();
        let x = |way, key: Option<&str>, walls| Exact { size: 1, mtime: 1, key: key.map(Into::into), names: None, info: None, problem: None, took_s: 0.0, peak_mb: None, tune: Tune { walls, ..Default::default() }, plates: 1, kept: None, way, by: None };
        for (n, e) in [("wrong", x(0, None, Some(3))), ("new", x(1, None, Some(3))), ("plain", x(0, None, None)), ("shape", x(0, Some("k"), Some(3)))] {
            led.save_exact(&(String::new(), n.into()), &e).unwrap();
        }
        let mut names: Vec<_> = led.exacts().unwrap().into_keys().map(|k| k.1).collect();
        names.sort();
        assert_eq!(names, ["new", "plain", "shape"]);
    }

    fn now() -> Ms {
        UNIX_EPOCH.elapsed().unwrap().as_millis() as Ms
    }
}
