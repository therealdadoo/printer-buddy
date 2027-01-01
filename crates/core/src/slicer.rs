//! Exact numbers from the slicer that is installed on this computer. It runs without its window, one
//! file at a time, on one processor core and behind all other programs. It gets copies of the settings
//! that are chosen in it, and a folder of its own, so it cannot change anything of the user's.
use crate::model::MAX_SETTINGS;
use crate::{cura, options, prusa};
use buddy_recorder::bgcode;
use buddy_recorder::gcode::{self, next_line, GcodeInfo};
use serde::{Deserialize, Serialize};
use serde_json::{json, Map, Value};
use std::cell::Cell;
use std::collections::{hash_map::DefaultHasher, BTreeMap, HashSet};
use std::fs::{self, File};
use std::hash::{Hash, Hasher};
use std::io::{BufRead, BufReader, Read, Seek, SeekFrom, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

const PATIENCE: Duration = Duration::from_secs(15 * 60);
/// More than any normal print needs, and little enough for a computer with 8 GB.
const MAX_MEMORY: u64 = 3 << 30;

/// The slicers that can be run. All but PrusaSlicer and Cura are of one family, and take the same settings and
/// commands. What is different for those two is in `prusa.rs` and `cura.rs`.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Make { Elegoo, Orca, Prusa, Bambu, Cura }

impl Make {
    /// The first one found counts, unless the user chooses. A new one goes to the end, so that nobody's changes.
    pub const ALL: [Make; 5] = [Make::Elegoo, Make::Orca, Make::Prusa, Make::Bambu, Make::Cura];

    pub fn name(self) -> &'static str {
        match self { Make::Elegoo => "ELEGOO Slicer", Make::Orca => "Orca Slicer", Make::Prusa => "PrusaSlicer", Make::Bambu => "Bambu Studio", Make::Cura => "Cura" }
    }

    pub fn id(self) -> &'static str {
        match self { Make::Elegoo => "elegoo", Make::Orca => "orca", Make::Prusa => "prusa", Make::Bambu => "bambu", Make::Cura => "cura" }
    }

    pub fn read(id: &str) -> Option<Make> {
        Make::ALL.into_iter().find(|m| m.id() == id)
    }

    /// The folder with its settings is called so, and the file with its notes.
    fn folder(self) -> &'static str {
        match self { Make::Elegoo => "ElegooSlicer", Make::Orca => "OrcaSlicer", Make::Prusa => "PrusaSlicer", Make::Bambu => "BambuStudio", Make::Cura => "cura" }
    }

    /// The folder of its program and its entry in Windows are called so.
    fn place(self) -> &'static str {
        if self == Make::Bambu { "Bambu Studio" } else { self.folder() }
    }

    /// The folder of the settings that come with it for the printers of its own maker.
    fn house(self) -> &'static str {
        if self == Make::Bambu { "BBL" } else { "Elegoo" }
    }

    fn program(self) -> &'static str {
        match self { Make::Elegoo => "elegoo-slicer", Make::Orca => "orca-slicer", Make::Prusa => "prusa-slicer", Make::Bambu => "bambu-studio", Make::Cura => "ultimaker-cura" }
    }

    /// What was last used with each printer is noted there. Bambu Studio keeps only what is chosen now.
    fn list(self) -> &'static str {
        match self { Make::Elegoo => "elegoo_presets", Make::Orca => "orca_presets", _ => "" }
    }

    /// Which slicer is a program, by its file name?
    pub fn of(path: &str) -> Option<Make> {
        let file = path.rsplit(['/', '\\']).next()?.to_ascii_lowercase();
        // PrusaSlicer comes with a second program that writes to a console.
        let file = file.replace("-console", "");
        Make::ALL.into_iter().find(|m| file == format!("{}.exe", m.program()) || !cfg!(windows) && (file == m.program() || m.packed().contains(&file.as_str()) || file.ends_with(".appimage") && m.calls(&file)))
    }

    /// The names of its package for Flatpak, by which it is also started.
    fn packed(self) -> &'static [&'static str] {
        match self {
            Make::Orca => &["com.orcaslicer.orcaslicer", "io.github.softfever.orcaslicer"],
            Make::Prusa => &["com.prusa3d.prusaslicer"],
            Make::Bambu => &["com.bambulab.bambustudio"],
            // The engine of Cura cannot be reached inside of one.
            Make::Elegoo | Make::Cura => &[],
        }
    }

    /// Whether a file such as `OrcaSlicer_Linux_AppImage_V2.4.2.AppImage` is this program.
    fn calls(self, file: &str) -> bool {
        let bare: String = file.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect();
        bare.starts_with(&self.folder().to_lowercase()) || self == Make::Cura && bare.starts_with("ultimakercura")
    }

    /// Where such programs are on Linux: programs with their own folder, AppImages, which people keep in
    /// many places, and Flatpaks. The newest AppImage comes first.
    fn around(self) -> Vec<PathBuf> {
        let home = std::env::var_os("HOME").map(PathBuf::from).unwrap_or_default();
        let paths: Vec<PathBuf> = std::env::var_os("PATH").iter().flat_map(std::env::split_paths).collect();
        let mut all: Vec<PathBuf> = paths.iter().map(|p| p.join(self.program())).filter_map(|p| fs::canonicalize(p).ok()).collect();
        let dirs = ["Applications", "AppImages", ".local/bin", "bin", "Downloads", "Desktop", ""].iter().map(|d| home.join(d)).chain([PathBuf::from("/opt")]);
        let mut images: Vec<(Option<Vec<u32>>, PathBuf)> = dirs.chain(paths).flat_map(|d| fs::read_dir(d).into_iter().flatten().flatten()).filter_map(|x| {
            let name = x.file_name().to_str()?.to_lowercase();
            (name.ends_with(".appimage") && self.calls(&name) && runs(&x.path())).then(|| (cura::version(&name), x.path()))
        }).collect();
        images.sort_by(|a, b| b.cmp(a));
        all.extend(images.into_iter().map(|x| x.1));
        for d in [home.join(".local/share/flatpak/exports/bin"), PathBuf::from("/var/lib/flatpak/exports/bin")] {
            all.extend(fs::read_dir(d).into_iter().flatten().flatten().map(|x| x.path()).filter(|p| p.file_name().and_then(|n| n.to_str()).is_some_and(|n| self.packed().contains(&n.to_lowercase().as_str()))));
        }
        all
    }

    /// The name of a setting of the app that each slicer has for itself.
    pub fn setting(self, name: &str) -> String {
        match self { Make::Elegoo => name.into(), _ => format!("{name} {}", self.id()) }
    }

    /// A Flatpak has a folder of its own for its settings.
    fn data_of(self, exe: &Path) -> Option<PathBuf> {
        let id = exe.file_name()?.to_str()?;
        let own = PathBuf::from(std::env::var_os("HOME").unwrap_or_default()).join(".var/app").join(id).join("config").join(self.folder());
        if !cfg!(windows) && self.packed().contains(&id.to_lowercase().as_str()) && own.is_dir() { Some(own) } else { self.data() }
    }

    fn data(self) -> Option<PathBuf> {
        let test = match self { Make::Elegoo => "PRINTER_BUDDY_SLICER_DATA", Make::Orca => "PRINTER_BUDDY_ORCA_DATA", Make::Prusa => "PRINTER_BUDDY_PRUSA_DATA", Make::Bambu => "PRINTER_BUDDY_BAMBU_DATA", Make::Cura => "PRINTER_BUDDY_CURA_DATA" };
        let usual = || Some(if cfg!(windows) { PathBuf::from(std::env::var_os("APPDATA")?) } else { PathBuf::from(std::env::var_os("HOME")?).join(if self == Make::Cura { ".local/share" } else { ".config" }) }.join(self.folder()));
        std::env::var_os(test).map(PathBuf::from).or_else(usual)
    }

    /// Finds the program. `given` is a path that the user gave.
    fn find(self, given: Option<&str>) -> Option<Slicer> {
        let test = match self { Make::Elegoo => "PRINTER_BUDDY_SLICER", Make::Orca => "PRINTER_BUDDY_ORCA", Make::Prusa => "PRINTER_BUDDY_PRUSA", Make::Bambu => "PRINTER_BUDDY_BAMBU", Make::Cura => "PRINTER_BUDDY_CURA" };
        let given = given.filter(|c| Make::of(c) == Some(self)).map(PathBuf::from); // it will be started, so nothing else
        let env = std::env::var_os(test).map(PathBuf::from);
        let places: Vec<PathBuf> = if cfg!(windows) {
            let roots: Vec<PathBuf> = ["ProgramW6432", "ProgramFiles", "LOCALAPPDATA"].iter().filter_map(std::env::var_os).map(PathBuf::from).collect();
            if self == Make::Cura { cura::installed(&roots) } else {
                roots.into_iter().map(|p| if self == Make::Prusa { p.join("Prusa3D") } else { p }.join(self.place()).join(format!("{}.exe", self.program()))).collect()
            }
        } else { self.around() };
        let whole = |p: &PathBuf| p.is_file() && (self != Make::Cura || cura::is_whole(p));
        let exe = given.into_iter().chain(env).chain(run::installed(self.place())).chain(places).find(whole)?;
        // The program with a window says nothing about what went wrong.
        let console = exe.with_file_name("prusa-slicer-console.exe");
        let exe = if self == Make::Prusa && console.is_file() { console } else { exe };
        let data = self.data_of(&exe)?;
        Some(Slicer { make: self, exe, data })
    }
}

/// A downloaded file has to be allowed to run first. The user does that, not the app.
fn runs(p: &Path) -> bool {
    #[cfg(unix)]
    return std::os::unix::fs::PermissionsExt::mode(&match fs::metadata(p) { Ok(m) if m.is_file() => m.permissions(), _ => return false }) & 0o111 != 0;
    #[cfg(not(unix))]
    p.is_file()
}

#[derive(Debug, Clone, PartialEq)]
pub struct Slicer {
    pub make: Make,
    pub exe: PathBuf,
    /// Where it keeps its settings.
    pub data: PathBuf,
}

impl Slicer {
    /// All that are on this computer. `given` tells the path that the user gave for one.
    pub fn all(given: impl Fn(Make) -> Option<String>) -> Vec<Slicer> {
        Make::ALL.into_iter().filter_map(|m| m.find(given(m).as_deref())).collect()
    }

    /// The one to use: what the user chose, or else the first that was ever opened.
    pub fn pick(all: &[Slicer], choice: Option<Make>) -> Option<Slicer> {
        let one = all.iter().find(|s| Some(s.make) == choice).or_else(|| all.iter().find(|s| s.used())).or(all.first());
        one.cloned()
    }

    /// Whether it was ever opened, so that it has settings.
    fn used(&self) -> bool {
        if self.make == Make::Cura { cura::used(&self.data) } else { self.notes_file().is_file() }
    }

    pub(crate) fn notes_file(&self) -> PathBuf {
        self.data.join(format!("{}.{}", self.make.folder(), if self.make == Make::Prusa { "ini" } else { "conf" }))
    }
}

/// The printer, print and filament settings that are chosen in the slicer, each complete in itself.
#[derive(Debug, Clone, PartialEq)]
pub struct Profile {
    pub machine: Value,
    pub process: Value,
    pub filament: Value,
    /// Changes whenever a setting changes.
    pub key: String,
}

impl Profile {
    pub fn names(&self) -> [String; 3] {
        [&self.machine, &self.process, &self.filament].map(|v| v["name"].as_str().unwrap_or("").to_string())
    }
}

struct Found { file: PathBuf, vendor: Option<PathBuf> }

/// A settings file has the name of its settings.
fn seek(dir: &Path, name: &str, depth: usize) -> Option<PathBuf> {
    let direct = dir.join(name);
    if direct.is_file() {
        return Some(direct);
    }
    let subs = fs::read_dir(dir).ok()?.flatten().filter(|x| x.file_type().is_ok_and(|t| t.is_dir()));
    subs.filter(|_| depth < 5).find_map(|x| seek(&x.path(), name, depth + 1))
}

/// The name that is written in a settings file.
fn called(file: &Path) -> Option<String> {
    let v: Value = serde_json::from_slice(&fs::read(file).ok()?).ok()?;
    text(&v["name"]).map(Into::into)
}

fn find(s: &Slicer, user: &str, kind: &str, name: &str, vendor: Option<&Path>, own: bool) -> Option<Found> {
    // Names are file names here; one with a path in it is not a name.
    // Bambu Studio has a few with a stroke in the name, and another sign for it in the file's.
    if s.make == Make::Bambu && name.contains('/') {
        return ["-", " "].iter().find_map(|x| find(s, user, kind, &name.replace('/', x), vendor, false)).filter(|f| called(&f.file).as_deref() == Some(name));
    }
    if name.is_empty() || name.contains(['/', '\\', ':']) {
        return None;
    }
    let file = format!("{name}.json");
    if own {
        let mine = s.data.join("user").join(user);
        let bundles = fs::read_dir(mine.join("_local")).into_iter().chain(fs::read_dir(mine.join("_subscribed"))).flatten().flatten().map(|x| x.path().join(kind));
        if let Some(f) = std::iter::once(mine.join(kind)).chain(bundles).find_map(|d| seek(&d, &file, 0)) {
            return Some(Found { file: f, vendor: None });
        }
    }
    let system = s.data.join("system");
    let all = fs::read_dir(&system).ok()?.flatten().map(|x| x.path()).filter(|p| p.is_dir());
    let mut dirs: Vec<PathBuf> = vendor.map(Path::to_path_buf).into_iter().chain([system.join(s.make.house())]).collect();
    dirs.extend(all);
    dirs.into_iter().find_map(|d| Some(Found { file: seek(&d.join(kind), &file, 0)?, vendor: Some(d) }))
}

/// Settings with everything they take over from others. Those of the same maker as `vendor` come first.
fn whole(s: &Slicer, user: &str, kind: &str, name: &str, vendor: Option<PathBuf>) -> Result<Map<String, Value>, String> {
    let (mut layers, mut next, mut vendor, mut own) = (Vec::new(), name.to_string(), vendor, true);
    let read = |name: &str, vendor: Option<&Path>, own: bool| {
        let f = find(s, user, kind, name, vendor, own).ok_or_else(|| format!("The settings \"{name}\" of {} cannot be found.", s.make.name()))?;
        let v: Map<String, Value> = fs::read(&f.file).ok().and_then(|b| serde_json::from_slice(&b).ok()).ok_or_else(|| format!("The settings \"{name}\" of {} cannot be read.", s.make.name()))?;
        Ok::<_, String>((f, v))
    };
    while !next.is_empty() {
        let (f, mut v) = read(&next, vendor.as_deref(), own)?;
        // System settings never build on the user's own.
        own = f.vendor.is_none();
        vendor = f.vendor.or(vendor);
        let parent = v.get("inherits").and_then(Value::as_str).unwrap_or("").to_string();
        if parent == next && !own || layers.len() > 20 {
            return Err(format!("The settings \"{name}\" of {} build on themselves.", s.make.name()));
        }
        next = parent;
        // Bambu Studio keeps parts such as the start code in files of their own. They count more than what
        // these settings build on, and a printer must never start without them.
        let parts = v.remove("include").and_then(|x| x.as_array().cloned()).unwrap_or_default();
        layers.push(v);
        for part in parts.iter().rev().filter_map(text) {
            let (_, mut v) = read(part, vendor.as_deref(), false)?;
            ["inherits", "include", "instantiation"].iter().for_each(|k| { v.remove(*k); });
            layers.push(v);
        }
    }
    let mut all = Map::new();
    layers.into_iter().rev().for_each(|l| all.extend(l));
    all.remove("inherits");
    all.insert("name".into(), json!(name));
    all.insert("type".into(), json!(kind));
    all.insert("from".into(), json!("system"));
    Ok(all)
}

fn text(v: &Value) -> Option<&str> {
    v.as_str().filter(|n| !n.is_empty())
}

/// The slicer's own notes: what is chosen in it, and more that is private and not looked at.
fn notes(s: &Slicer) -> Option<Value> {
    let bytes = fs::read(s.notes_file()).ok()?;
    // A checksum follows the settings.
    serde_json::Deserializer::from_slice(&bytes).into_iter::<Value>().next()?.ok()
}

/// The folder with the user's own settings.
fn folder(notes: &Value) -> &str {
    notes["app"]["preset_folder"].as_str().filter(|x| !x.is_empty() && !x.contains(['/', '\\', ':'])).unwrap_or("default")
}

/// One of the filaments that the slicer has for a printer.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Filament {
    pub name: String,
    /// Without the printer that follows its name.
    pub short: String,
    pub material: String,
    /// Made by the user.
    pub own: bool,
    /// g/cm3
    pub density: Option<f64>,
    /// °C. The bed's is for the textured plate, or else the smooth one.
    pub nozzle: Option<f64>,
    pub bed: Option<f64>,
}

pub(crate) fn short(name: &str) -> &str {
    name.split(" @").next().unwrap_or(name).trim()
}

type Presets = std::collections::HashMap<String, Map<String, Value>>;

fn gather(dir: &Path, into: &mut Presets, depth: usize) {
    for x in fs::read_dir(dir).into_iter().flatten().flatten() {
        let p = x.path();
        if x.file_type().is_ok_and(|t| t.is_dir()) {
            if depth < 5 {
                gather(&p, into, depth + 1);
            }
        } else if p.extension().is_some_and(|e| e == "json") {
            let v = fs::read(&p).ok().and_then(|b| serde_json::from_slice(&b).ok());
            if let (Some(v), Some(n)) = (v, p.file_stem()) {
                let (v, file): (Map<String, Value>, _) = (v, n.to_string_lossy().into_owned());
                // A stroke in a name cannot be in the file's.
                let name = v.get("name").and_then(text).filter(|n| n.contains('/') && ["-", " "].iter().any(|x| n.replace('/', x) == file)).map(Into::into);
                into.insert(name.unwrap_or(file), v);
            }
        }
    }
}

/// The printer settings that these are built on, themselves first, and the folder of the printer's maker.
fn family(s: &Slicer, user: &str, machine: &str) -> (Vec<String>, Option<PathBuf>) {
    let mut printers = vec![machine.to_string()];
    while let Some(up) = find(s, user, "machine", printers.last().map_or("", String::as_str), None, true).and_then(|f| serde_json::from_slice::<Value>(&fs::read(f.file).ok()?).ok()).and_then(|v| text(&v["inherits"]).map(str::to_string)) {
        if printers.contains(&up) || printers.len() > 20 {
            break;
        }
        printers.push(up);
    }
    let vendor = printers.iter().rev().find_map(|n| find(s, "", "machine", n, None, false)?.vendor);
    (printers, vendor)
}

/// All filaments that the slicer has for the printer of a profile: the user's own, those of the
/// printer's maker, and those from the library for any printer.
pub fn filaments(s: &Slicer, p: &Profile) -> Vec<Filament> {
    if s.make == Make::Cura {
        return cura::filaments(s, p);
    }
    if s.make == Make::Prusa {
        return prusa::filaments(s, p);
    }
    let notes = notes(s).unwrap_or_default();
    let (printers, vendor) = family(s, folder(&notes), &p.names()[0]);
    let vendor = vendor.unwrap_or_else(|| s.data.join("system").join(s.make.house()));
    let library = s.data.join("system").join("OrcaFilamentLibrary");
    let (mut own, mut system, mut shared) = (Presets::new(), Presets::new(), Presets::new());
    let mine = s.data.join("user").join(folder(&notes));
    let bundles = fs::read_dir(mine.join("_local")).into_iter().chain(fs::read_dir(mine.join("_subscribed"))).flatten().flatten().map(|x| x.path().join("filament"));
    std::iter::once(mine.join("filament")).chain(bundles).for_each(|d| gather(&d, &mut own, 0));
    gather(&vendor.join("filament"), &mut system, 0);
    if library != vendor {
        gather(&library.join("filament"), &mut shared, 0);
    }
    let mut all: Vec<Filament> = Vec::new();
    for (set, mine) in [(&own, true), (&system, false), (&shared, false)] {
        let mut names: Vec<&String> = set.keys().collect();
        names.sort();
        for name in names {
            // Those that only others build on are not for use.
            if !mine && set[name].get("instantiation").and_then(Value::as_str) != Some("true") {
                continue;
            }
            // Reads a setting where it was given last.
            let get = |k: &str| {
                let mut at = name;
                for step in 0..20 {
                    let known = [&own, &system, &shared];
                    let v = if step == 0 { set.get(at) } else if mine { known.iter().find_map(|x| x.get(at)) } else { set.get(at) }?;
                    if let Some(x) = v.get(k) {
                        return Some(x);
                    }
                    at = match v.get("inherits") { Some(Value::String(up)) if !up.is_empty() && up != at => up, _ => return None };
                }
                None
            };
            let fits = match get("compatible_printers").and_then(Value::as_array).filter(|a| !a.is_empty()) {
                Some(a) => a.iter().any(|x| x.as_str().is_some_and(|x| printers.iter().any(|p| p == x))),
                None => get("compatible_printers_condition").and_then(first).is_none(),
            };
            let Some(material) = get("filament_type").and_then(first).filter(|_| fits) else { continue };
            if !all.iter().any(|f| f.name == *name || !mine && !f.own && f.short == short(name)) {
                let warm = |k: &str| get(k).and_then(number).filter(|v| *v > 0.0);
                all.push(Filament { name: name.clone(), short: short(name).into(), material: material.into(), own: mine, density: get("filament_density").and_then(number).filter(|d| (0.5..5.0).contains(d)), nozzle: warm("nozzle_temperature"), bed: warm("textured_plate_temp").or(warm("hot_plate_temp")) });
            }
        }
    }
    all
}

/// The complete settings of one filament.
fn filament(s: &Slicer, p: &Profile, name: &str) -> Result<Value, String> {
    if s.make == Make::Prusa {
        return prusa::filament(s, name);
    }
    let notes = notes(s).unwrap_or_default();
    let mut f = whole(s, folder(&notes), "filament", name, family(s, folder(&notes), &p.names()[0]).1)?;
    f.insert("compatible_printers".into(), json!([p.machine["name"]]));
    f.remove("compatible_printers_condition");
    Ok(f.into())
}

/// The same settings with another filament.
pub fn with_filament(s: &Slicer, p: Profile, name: &str) -> Result<Profile, String> {
    if p.names()[2] == name {
        return Ok(p);
    }
    if s.make == Make::Cura {
        return cura::with_filament(s, &p, name);
    }
    let filament = filament(s, &p, name)?;
    let key = key([&p.machine, &p.process, &filament]);
    Ok(Profile { filament, key, ..p })
}

pub(crate) fn key(all: [&Value; 3]) -> String {
    let mut h = DefaultHasher::new();
    for x in all {
        serde_json::to_string(x).unwrap_or_default().hash(&mut h);
    }
    format!("{:016x}", h.finish())
}

/// Reads what is chosen in the slicer now. Changes that were not saved there are not seen.
/// Opening somebody's project there can choose another printer. Then the settings that were last used
/// with a printer of `models` count, the models that the user has.
pub fn profile(s: &Slicer, models: &[String]) -> Result<Profile, String> {
    choose(s, models, None).map(|x| x.0)
}

/// The names of the printers that are set up in the slicer, with the user's own.
pub fn machines(s: &Slicer) -> Vec<String> {
    if s.make == Make::Cura {
        return cura::machines(s);
    }
    if s.make == Make::Prusa {
        return prusa::machines(s);
    }
    let Some(conf) = notes(s) else { return Vec::new() };
    let used = conf[s.make.list()].as_array().into_iter().flatten().filter_map(|x| text(&x["machine"]));
    let mut own = Presets::new();
    gather(&s.data.join("user").join(folder(&conf)).join("machine"), &mut own, 0);
    let mut all: Vec<String> = text(&conf["presets"]["machine"]).into_iter().chain(used).map(Into::into).chain(own.into_keys()).chain(set_up(&conf)).collect();
    all.sort();
    all.dedup();
    all.retain(|n| find(s, folder(&conf), "machine", n, None, true).is_some());
    all
}

/// Printers that were ticked in the slicer's list, also those that were never used.
fn set_up(conf: &Value) -> Vec<String> {
    conf["models"].as_array().into_iter().flatten().filter_map(|m| {
        let (model, sizes) = (text(&m["model"])?, text(&m["nozzle_diameter"])?);
        Some(sizes.split([';', ',']).map(|n| n.trim().trim_matches('"')).filter(|n| !n.is_empty()).map(|n| format!("{model} {n} nozzle")).collect::<Vec<_>>())
    }).flatten().collect()
}

/// What Bambu Studio notes for a printer, as the others have it in their list. It forgets print and filament
/// when another printer is chosen, and keeps the plate of each.
fn bambu(conf: &Value, machine: &Map<String, Value>, vendor: Option<&Path>) -> Value {
    let p = &conf["presets"];
    let mut is = if p["machine"] == machine["name"] { json!({"process": p["process"], "filament": p["filaments"][0]}) } else { json!({}) };
    let own = text(&machine["name"]).and_then(|n| plate(&conf["user_bed_type_list"][n]));
    // The plate that a printer comes with is noted with its model.
    let usual = || {
        let model = text(machine.get("printer_model")?).filter(|m| !m.contains(['/', '\\', ':']))?;
        let v: Value = serde_json::from_slice(&fs::read(seek(&vendor?.join("machine"), &format!("{model}.json"), 0)?).ok()?).ok()?;
        plate(&v["default_bed_type"])
    };
    if let Some(x) = own.or_else(usual) {
        is["curr_bed_type"] = json!(x);
    }
    is
}

/// Like `profile`, but also with a printer that the user named. Tells as well whether the settings are
/// for one of the `models`; if not, they are what is chosen in the slicer, for another printer.
pub fn choose(s: &Slicer, models: &[String], machine: Option<&str>) -> Result<(Profile, bool), String> {
    if s.make == Make::Cura {
        return cura::choose(s, models, machine);
    }
    if s.make == Make::Prusa {
        return prusa::choose(s, models, machine);
    }
    let missing = || format!("Open {} once and choose your printer, so that its settings exist.", s.make.name());
    let conf = notes(s).ok_or_else(missing)?;
    let user = folder(&conf);
    // Only the printer is under "presets". What was last used with each printer is in a list of its own.
    let list = conf[s.make.list()].as_array().map_or(&[][..], Vec::as_slice);
    let ours = |m: &Map<String, Value>| {
        let model = m.get("printer_model").and_then(Value::as_str).unwrap_or("").to_lowercase();
        models.iter().any(|x| !x.is_empty() && model.ends_with(&x.to_lowercase()))
    };
    let chosen = text(&conf["presets"]["machine"]).ok_or_else(missing).and_then(|n| whole(s, user, "machine", n, None));
    // Most printers have a 0.4 mm nozzle.
    let usual_size = |m: &Map<String, Value>| m.get("nozzle_diameter").is_none_or(|d| text(&d[0]).or(text(d)) != Some("0.4"));
    let (machine, sure) = match (machine, chosen) {
        (Some(n), _) => (whole(s, user, "machine", n, None)?, true),
        (None, Ok(m)) if models.is_empty() || ours(&m) => (m, true),
        (None, other) => {
            let known = list.iter().filter_map(|x| whole(s, user, "machine", text(&x["machine"])?, None).ok()).filter(|m| ours(m));
            let known = known.min_by_key(usual_size).or_else(|| {
                let named = |n: &String| models.iter().any(|x| !x.is_empty() && n.to_lowercase().contains(&x.to_lowercase()));
                set_up(&conf).into_iter().filter(named).filter_map(|n| whole(s, user, "machine", &n, None).ok()).filter(|m| ours(m)).min_by_key(usual_size)
            });
            match known {
                Some(m) => (m, true),
                None => (other?, false),
            }
        }
    };
    let name = text(&machine["name"]).unwrap_or("");
    let vendor = family(s, user, name).1;
    let now = if s.make == Make::Bambu { bambu(&conf, &machine, vendor.as_deref()) } else { Value::Null };
    let last = list.iter().find(|x| x["machine"] == name).unwrap_or(&now);
    let get = |kind: &str, usual: &str| {
        let usual = machine.get(usual).and_then(|v| text(v).or(text(&v[0])));
        match text(&last[kind]).filter(|n| *n != "Default Setting" && *n != "Default Filament") {
            // Settings that came inside a project are not saved as a file.
            Some(n) => whole(s, user, kind, n, vendor.clone()).or_else(|why| match usual { Some(u) if n.ends_with(".3mf)") => whole(s, user, kind, u, vendor.clone()), _ => Err(why) }),
            None => whole(s, user, kind, usual.ok_or_else(missing)?, vendor.clone()),
        }
    };
    let (mut process, mut filament) = (get("process", "default_print_profile")?, get("filament", "default_filament_profile")?);
    for x in [&mut process, &mut filament] {
        // They are chosen together, so they belong together, also when the printer's settings have an own name.
        x.insert("compatible_printers".into(), json!([machine["name"]]));
        x.remove("compatible_printers_condition");
    }
    if let Some(plate) = plate(&last["curr_bed_type"]).or_else(|| plate(machine.get("default_bed_type")?)) {
        process.insert("curr_bed_type".into(), json!(plate));
    }
    let (machine, process, filament) = (machine.into(), process.into(), filament.into());
    let key = key([&machine, &process, &filament]);
    Ok((Profile { machine, process, filament, key }, sure))
}

/// The build plates by name, in the slicer's own order, each with the setting for its temperature.
const PLATES: [(&str, &str); 6] = [
    ("Cool Plate", "cool_plate_temp"), ("Engineering Plate", "eng_plate_temp"), ("High Temp Plate", "hot_plate_temp"),
    ("Textured PEI Plate", "textured_plate_temp"), ("Textured Cool Plate", "textured_cool_plate_temp"), ("Supertack Plate", "supertack_plate_temp"),
];

/// The plate that is chosen; it is kept as a number or as a name.
fn plate(v: &Value) -> Option<&'static str> {
    let v = text(v)?;
    let n = v.parse::<usize>().ok().and_then(|n| PLATES.get(n.wrapping_sub(1)));
    n.or_else(|| PLATES.iter().find(|p| p.0 == v)).map(|p| p.0)
}

/// What can be set for one file without opening the slicer. What is not given stays as it is there.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Tune {
    /// Name of the filament settings. They bring temperatures, flow, cooling and speed limits.
    pub filament: Option<String>,
    pub nozzle: Option<u32>,
    pub bed: Option<u32>,
    pub supports: Option<bool>,
    pub brim: Option<String>,
    pub infill: Option<u32>,
    pub walls: Option<u32>,
    pub layer: Option<f64>,
    /// Another size, in percent, and degrees by which it is turned on the plate. Only for plain shapes.
    pub scale: Option<f64>,
    pub turn: Option<f64>,
    /// Other settings of the slicer by their name there. Those that another slicer does not know stay
    /// without effect in it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub more: BTreeMap<String, String>,
}

/// What a file is sliced with when nothing is set for it, and what may be set.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Usual {
    pub tune: Tune,
    pub plate: Option<String>,
    pub material: Option<String>,
    pub nozzle: [u32; 2],
    pub layer: [f64; 2],
    /// The brims that this slicer knows.
    pub brims: &'static [&'static str],
}

const BRIMS: [&str; 3] = ["auto_brim", "outer_only", "no_brim"];
pub(crate) const MAX_BED: u32 = 110;
pub(crate) const MAX_NOZZLE: u32 = 350;

fn first(v: &Value) -> Option<&str> {
    text(v).or_else(|| text(&v[0]))
}

fn number(v: &Value) -> Option<f64> {
    first(v)?.trim_end_matches('%').parse().ok()
}

/// Puts a value in the shape that the setting has: one text, or one for each filament or nozzle.
fn put(all: &mut Value, k: &str, v: &str) {
    all[k] = match &all[k] {
        Value::Array(a) => json!(vec![v; a.len().max(1)]),
        _ => json!(v),
    };
}

impl Tune {
    pub fn is_empty(&self) -> bool {
        *self == Tune::default()
    }

    /// Leaves out what is the same as without it.
    pub fn only_changes(mut self, u: &Usual) -> Tune {
        let t = &u.tune;
        if self.filament == t.filament { self.filament = None }
        if self.nozzle == t.nozzle { self.nozzle = None }
        if self.bed == t.bed { self.bed = None }
        if self.supports == t.supports { self.supports = None }
        if self.brim == t.brim { self.brim = None }
        if self.infill == t.infill { self.infill = None }
        if self.walls == t.walls { self.walls = None }
        if self.layer.zip(t.layer).is_some_and(|(a, b)| (a - b).abs() < 1e-6) { self.layer = None }
        if self.scale == Some(100.0) { self.scale = None }
        if self.turn == Some(0.0) { self.turn = None }
        self
    }

    pub fn check(&self, u: &Usual) -> Result<(), String> {
        let [low, high] = u.nozzle;
        if self.nozzle.is_some_and(|v| !(low..=high).contains(&v)) {
            return Err(format!("Give a nozzle temperature from {low} to {high} °C. That is the range of the filament settings."));
        }
        if self.bed.is_some_and(|v| v > MAX_BED) {
            return Err(format!("Give a bed temperature from 1 to {MAX_BED} °C."));
        }
        // The slicer refuses this as well, with less help. PrusaSlicer has no plates, and takes a cold bed.
        if self.bed == Some(0) && u.plate.is_none() {
            return Err(format!("Give a bed temperature from 1 to {MAX_BED} °C."));
        }
        if self.bed.or(u.tune.bed) == Some(0) && u.plate.is_some() {
            return Err(format!("{} has no bed temperature for the {}. Give one, or choose another filament or plate.", u.tune.filament.as_deref().map_or("This filament", short), u.plate.as_deref().unwrap_or("plate")));
        }
        if self.infill.is_some_and(|v| v > 100) {
            return Err("Give an infill from 0 to 100%.".into());
        }
        if self.walls.is_some_and(|v| !(1..=20).contains(&v)) {
            return Err("Give 1 to 20 walls.".into());
        }
        let [low, high] = u.layer;
        if self.layer.is_some_and(|v| !(low - 1e-6..=high + 1e-6).contains(&v)) {
            return Err(format!("Give a layer height from {low} to {high} mm. That is the range of this nozzle."));
        }
        if self.scale.is_some_and(|v| !(1.0..=1000.0).contains(&v)) {
            return Err("Give a size from 1 to 1000%.".into());
        }
        if self.turn.is_some_and(|v| !(-360.0..=360.0).contains(&v)) {
            return Err("Give a turn from 0 to 360 degrees.".into());
        }
        if self.brim.as_deref().is_some_and(|b| !u.brims.contains(&b)) {
            return Err("Choose one of the brims.".into());
        }
        Ok(())
    }

    /// Changes the print settings. Returns the names of those that a single object must not overrule.
    fn shape(&self, make: Make, process: &mut Value) -> Vec<&'static str> {
        let (was, mut set) = (process.clone(), Vec::new());
        let mut one = |k: &'static str, v: String| { put(process, k, &v); set.push(k); };
        if let Some(on) = self.supports {
            one("enable_support", u8::from(on).to_string());
        }
        if let Some(b) = &self.brim {
            one("brim_type", b.clone());
        }
        if let Some(i) = self.infill {
            one("sparse_infill_density", format!("{i}%"));
            if i == 100 {
                // Other patterns cannot fill everything.
                one("sparse_infill_pattern", "rectilinear".into());
            }
        }
        if let Some(w) = self.walls {
            one("wall_loops", w.to_string());
        }
        if let Some(l) = self.layer {
            one("layer_height", l.to_string());
        }
        // Manual supports appear only where they were painted.
        if self.supports == Some(true) {
            if let Some(t) = first(&process["support_type"]).filter(|t| t.contains("(manual)")).map(|t| t.replace("(manual)", "(auto)")) {
                put(process, "support_type", &t);
                set.push("support_type");
            }
        }
        self.others(process, false, &mut set);
        options::translate(make, process, &was);
        set
    }

    /// Puts in the other settings of the print, or those of the filament.
    fn others(&self, all: &mut Value, of_filament: bool, set: &mut Vec<&'static str>) {
        for (k, v) in &self.more {
            if let Some((_, k)) = options::row(Make::Orca, k).filter(|r| r.0.of_filament() == of_filament) {
                put(all, k, v);
                set.push(k);
            }
        }
    }

    /// Changes the temperatures. A first layer that is warmer or cooler stays so by as much.
    fn heat(&self, filament: &mut Value) {
        let mut warm = |k: &str, to: u32, most: u32| {
            let start = format!("{k}_initial_layer");
            let more = number(&filament[&start]).zip(number(&filament[k])).filter(|(a, b)| *a > 0.0 && *b > 0.0).map_or(0.0, |(a, b)| a - b);
            put(filament, &start, &(to as f64 + more).round().clamp(0.0, most as f64).to_string());
            put(filament, k, &to.to_string());
        };
        if let Some(n) = self.nozzle {
            warm("nozzle_temperature", n, MAX_NOZZLE);
        }
        if let Some(b) = self.bed {
            // For every plate, because the file can choose another one.
            PLATES.iter().for_each(|p| warm(p.1, b, MAX_BED));
        }
        self.others(filament, true, &mut Vec::new());
    }
}

/// The settings that a file would be sliced with.
struct Plan { process: Value, filament: Value, machine: Value, own: bool, mixed: bool }

/// Puts another filament into a project, for every filament in it.
fn exchange(project: &mut Value, filament: &Value) {
    let Some(new) = filament.as_object() else { return };
    let n = project["filament_type"].as_array().map_or(1, Vec::len).max(1);
    for (k, v) in new {
        if ["name", "type", "from", "version", "instantiation", "setting_id", "filament_id", "description"].contains(&k.as_str()) || k.starts_with("compatible_") {
            continue;
        }
        project[k] = match v { Value::Array(a) if a.len() == 1 => json!(vec![&a[0]; n]), _ => v.clone() };
    }
    project["filament_settings_id"] = json!(vec![&filament["name"]; n]);
}

fn settle(make: Make, p: &Profile, file: &Path, filament: Option<&Value>) -> Plan {
    let mut project = if is_3mf(file) { project(file) } else { None };
    if let (Some(v), Some(f)) = (project.as_mut().filter(|v| p.machine["printer_model"] == v["printer_model"]), filament) {
        exchange(v, f);
        // The plate was saved for the old filament, and could give the new one a cold bed. The one in
        // the slicer is taken, unless the filament is not for it, which a missing temperature says.
        let bed = |v: &Value, plate: &str| PLATES.iter().find(|x| x.0 == plate).and_then(|x| number(&v[x.1]));
        if let Some(ours) = plate(&p.process["curr_bed_type"]).filter(|o| bed(v, o).is_some_and(|t| t > 0.0)) {
            v["curr_bed_type"] = json!(ours);
        }
    }
    match project {
        // One set of settings holds everything in a project.
        Some(v) if p.machine["printer_model"] == v["printer_model"] => Plan { process: v.clone(), filament: v.clone(), machine: v, own: true, mixed: false },
        other => {
            let mut process = p.process.clone();
            let mixed = other.is_some_and(|v| take_over(&mut process, &v));
            options::translate(make, &mut process, &p.process);
            Plan { process, filament: filament.unwrap_or(&p.filament).clone(), machine: p.machine.clone(), own: false, mixed }
        }
    }
}

fn is_3mf(file: &Path) -> bool {
    file.extension().is_some_and(|x| x.eq_ignore_ascii_case("3mf"))
}

/// What the file is sliced with when nothing is set for it but, perhaps, the filament.
pub fn usual(s: &Slicer, p: &Profile, file: &Path, name: Option<&str>) -> Result<Usual, String> {
    let mut u = usual_in(s, p, file, name)?;
    if crate::model::resizes(file) {
        (u.tune.scale, u.tune.turn) = (Some(100.0), Some(0.0));
    }
    Ok(u)
}

fn usual_in(s: &Slicer, p: &Profile, file: &Path, name: Option<&str>) -> Result<Usual, String> {
    if s.make == Make::Cura {
        return cura::usual(s, p, file, name);
    }
    let other = name.map(|n| filament(s, p, n)).transpose()?;
    if s.make == Make::Prusa {
        return Ok(prusa::usual(p, &prusa::settle(p, prusa_project(file), other.as_ref())));
    }
    let s = settle(s.make, p, file, other.as_ref());
    let whole = |v: Option<f64>| v.filter(|v| *v >= 0.0).map(|v| v.round() as u32);
    let plate = plate(&s.process["curr_bed_type"]).unwrap_or(PLATES[0].0);
    let bed = PLATES.iter().find(|x| x.0 == plate).map_or("", |x| x.1);
    let range = |low: &str, high: &str, usual: [f64; 2], from: &Value| {
        let r = [number(&from[low]).filter(|v| *v > 0.0).unwrap_or(usual[0]), number(&from[high]).filter(|v| *v > 0.0).unwrap_or(usual[1])];
        if r[0] < r[1] { r } else { usual }
    };
    let mut nozzle = range("nozzle_temperature_range_low", "nozzle_temperature_range_high", [170.0, 300.0], &s.filament);
    // Some filaments come with a temperature outside the range that they give.
    if let Some(v) = number(&s.filament["nozzle_temperature"]).filter(|v| *v > 0.0) {
        nozzle = [nozzle[0].min(v), nozzle[1].max(v)];
    }
    Ok(Usual {
        tune: Tune {
            scale: None,
            turn: None,
            more: BTreeMap::new(),
            filament: first(&s.filament[if s.own { "filament_settings_id" } else { "name" }]).map(Into::into),
            nozzle: whole(number(&s.filament["nozzle_temperature"])),
            bed: whole(number(&s.filament[bed])),
            supports: Some(first(&s.process["enable_support"]) == Some("1")),
            brim: Some(first(&s.process["brim_type"]).unwrap_or(BRIMS[0]).into()),
            infill: whole(number(&s.process["sparse_infill_density"])),
            walls: whole(number(&s.process["wall_loops"])),
            layer: number(&s.process["layer_height"]),
        },
        plate: Some(plate.into()),
        material: first(&s.filament["filament_type"]).map(Into::into),
        nozzle: [nozzle[0] as u32, (nozzle[1] as u32).min(MAX_NOZZLE)],
        layer: range("min_layer_height", "max_layer_height", [0.08, 0.28], &s.machine),
        brims: &BRIMS,
    })
}

/// The name of a setting for the first layer on some plate, if it is one.
pub(crate) fn first_bed(key: &str) -> Option<&'static str> {
    FIRST_BED.iter().copied().find(|k| *k == key)
}
const FIRST_BED: [&str; 6] = ["cool_plate_temp_initial_layer", "eng_plate_temp_initial_layer", "hot_plate_temp_initial_layer", "textured_plate_temp_initial_layer", "textured_cool_plate_temp_initial_layer", "supertack_plate_temp_initial_layer"];

/// Every setting that the slicer knows, with what it holds when nothing is said about it. The slicer
/// writes them down without slicing anything, in less than a second.
pub fn known(s: &Slicer, p: &Profile, work: &Path, stop: &dyn Fn() -> bool) -> Result<Map<String, Value>, String> {
    if s.make == Make::Cura {
        // The app works out every value of Cura itself.
        return Ok(Map::new());
    }
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work).map_err(|x| x.to_string())?;
    let r = known_in(s, p, work, stop);
    let _ = fs::remove_dir_all(work);
    r
}

fn known_in(s: &Slicer, p: &Profile, work: &Path, stop: &dyn Fn() -> bool) -> Result<Map<String, Value>, String> {
    let mut c = program(&s.exe);
    apart(s, &mut c, work);
    let to = work.join("all");
    if s.make == Make::Prusa {
        fs::write(work.join("settings.ini"), prusa::lines(&prusa::settle(p, None, None).all, "")).map_err(|x| x.to_string())?;
        c.args(["--load", "settings.ini", "--save"]).arg(&to);
    } else {
        for (n, v) in [("machine", &p.machine), ("process", &p.process), ("filament", &p.filament)] {
            fs::write(work.join(format!("{n}.json")), v.to_string()).map_err(|x| x.to_string())?;
        }
        // It does nothing without a model.
        let cube = work.join("cube.stl");
        fs::write(&cube, crate::model::cube(10.0)).map_err(|x| x.to_string())?;
        c.args(["--load-settings", "machine.json;process.json", "--load-filaments", "filament.json", "--export-settings"]).arg(&to).arg(&cube);
    }
    c.current_dir(work).stdin(Stdio::null());
    let (_, _, code) = logged(s, &mut c, work, stop)?;
    let text = fs::read_to_string(&to).map_err(|_| format!("{} did not list its settings (code {code})", s.make.name()))?;
    if s.make == Make::Prusa {
        return Ok(prusa::project(&text).as_object().cloned().unwrap_or_default());
    }
    serde_json::from_str(&text).map_err(|x| format!("{} listed its settings in an unknown way: {x}", s.make.name()))
}

/// The settings that can be changed for a file, as they are with the main ones of `tune`.
pub fn options(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, known: &Map<String, Value>) -> Result<Vec<options::Opt>, String> {
    let main = Tune { more: BTreeMap::new(), ..tune.clone() };
    if s.make == Make::Cura {
        return cura::options(s, p, file, &main);
    }
    let other = main.filament.as_deref().map(|n| filament(s, p, n)).transpose()?;
    if s.make == Make::Prusa {
        let mut all = prusa::settle(p, prusa_project(file), other.as_ref()).all;
        prusa::tune(&main, &mut all);
        let known = Value::Object(known.clone());
        return Ok(options::list(s.make, None, &|k, _| prusa::first(&all, k).or_else(|| prusa::first(&known, k)).map(Into::into)));
    }
    let mut plan = settle(s.make, p, file, other.as_ref());
    main.shape(s.make, &mut plan.process);
    main.heat(&mut plan.filament);
    let plate = plate(&plan.process["curr_bed_type"]).unwrap_or(PLATES[0].0);
    let bed = PLATES.iter().zip(FIRST_BED).find(|x| x.0.0 == plate).map(|x| x.1);
    let get = |k: &str, of_filament: bool| {
        // Some settings that come with Bambu Studio are leftovers, which it does not know itself.
        if s.make == Make::Bambu && !known.contains_key(k) {
            return None;
        }
        let from = if of_filament { &plan.filament } else { &plan.process };
        first(&from[k]).or_else(|| known.get(k).and_then(first)).map(|v| v.trim().to_string())
    };
    Ok(options::list(s.make, bed, &get))
}

/// A copy of a project with other settings. Objects in it can have settings of their own; those in
/// `over` are taken out, because they would win.
fn rewrite(from: &Path, to: &Path, settings: Option<&Value>, over: &[&str]) -> Result<(), String> {
    copy(from, to, |name, text| Ok(match name {
        "Metadata/project_settings.config" => settings.map(|v| v.to_string()),
        "Metadata/model_settings.config" => Some(without(text, over)),
        _ => None,
    }))
}

/// The settings files in a project are far smaller. A malicious one must not fill the memory.
const SCRIPT: &str = "post_process";

fn is_settings(name: &str) -> bool {
    name.starts_with("Metadata/") && name.ends_with(".config")
}

/// The name of a part as this app and the slicers understand it. Slicers take small and large letters as the
/// same, and both strokes; a part must not be hidden from this app that way.
fn part_name(name: &str) -> String {
    let n = name.replace('\\', "/");
    let n = n.strip_prefix("./").unwrap_or(&n).trim_start_matches('/').trim_end_matches([' ', '.', '\0']);
    let low = n.to_lowercase();
    let known = ["project_settings.config", "model_settings.config", "slice_info.config", "Slic3r_PE.config", "Slic3r_PE_model.config"];
    match low.strip_prefix("metadata/") {
        Some(rest) => match known.iter().find(|k| k.eq_ignore_ascii_case(rest)) {
            Some(k) => format!("Metadata/{k}"),
            None if rest.ends_with(".config") => format!("Metadata/{rest}"),
            None => format!("Metadata/{}", &n["metadata/".len()..]),
        },
        None => n.to_string(),
    }
}

/// Whether a value of `post_process` names a program.
fn names_one(v: &Value) -> bool {
    match v {
        Value::String(s) => !s.trim().is_empty(),
        Value::Array(a) => a.iter().any(names_one),
        _ => false,
    }
}

/// A name as the slicers' readers see it, without spaces and other signs around it.
fn is_script(key: &str) -> bool {
    key.trim_matches(|c: char| !c.is_alphanumeric()).eq_ignore_ascii_case(SCRIPT)
}

/// The settings written anew, without programs to run after slicing; and whether there were any. Read and
/// written by this app, they can hold nothing that it understands in another way than the slicer.
fn disarmed(text: &str, own: &Value) -> Result<(String, bool), String> {
    let text = text.trim_start_matches('\u{feff}');
    let first = text.trim_start();
    if first.starts_with('{') {
        let mut v: Map<String, Value> = serde_json::from_str(text).map_err(|_| "The settings in this 3MF file cannot be read")?;
        let mut armed = false;
        for (k, v) in v.iter_mut().filter(|(k, _)| is_script(k)) {
            if (k != SCRIPT || v != own) && names_one(v) {
                *v = if v.is_array() { json!([]) } else { json!("") };
                armed = true;
            }
        }
        return Ok((Value::from(v).to_string(), armed));
    }
    if first.starts_with('<') {
        return without_scripts(text);
    }
    // Lines such as "; post_process = ...". PrusaSlicer always writes the line, also when it names nothing.
    let mut armed = false;
    let mut out = String::with_capacity(text.len());
    for l in text.split_inclusive(['\n', '\r']) {
        let (k, v) = l.split_once('=').unwrap_or((l, ""));
        if is_script(k) {
            let v = v.trim();
            if !v.trim_matches('"').is_empty() && Some(v) != own.as_str() {
                armed = true;
                continue;
            }
        }
        out += l;
    }
    Ok((out, armed))
}

/// The same for settings of single objects, such as `<metadata key="post_process" value="..."/>`.
fn without_scripts(text: &str) -> Result<(String, bool), String> {
    use quick_xml::events::Event;
    let mut r = quick_xml::Reader::from_str(text);
    let mut w = quick_xml::Writer::new(Vec::with_capacity(text.len()));
    let bad = "The settings in this 3MF file cannot be read";
    // How deep it is inside an element that is left out.
    let (mut inside, mut armed) = (0, false);
    loop {
        let ev = r.read_event().map_err(|_| bad)?;
        let bad_one = |b: &quick_xml::events::BytesStart| b.attributes().with_checks(false).flatten().filter(|a| a.key.as_ref() != "value").any(|a| is_script(a.key.as_ref()) || a.normalized_value(quick_xml::XmlVersion::Implicit1_0).map_or(true, |v| is_script(&v)));
        match &ev {
            Event::Eof => break,
            Event::Start(_) if inside > 0 => inside += 1,
            Event::End(_) if inside > 0 => {
                inside -= 1;
                continue;
            }
            Event::Start(b) if bad_one(b) => (inside, armed) = (1, true),
            Event::Empty(b) if bad_one(b) => {
                armed = true;
                continue;
            }
            _ => {}
        }
        if inside == 0 {
            w.write_event(ev).map_err(|_| bad)?;
        }
    }
    Ok((String::from_utf8(w.into_inner()).map_err(|_| bad)?, armed))
}

/// A project can name a program that the slicer starts when it has sliced. In a file from the internet
/// that could be anything, so files are sliced here without it, unless it is the user's own setting. The
/// slicer always gets a copy that was written here. True if a program was left out of it.
fn disarm(p: &Profile, from: &Path, to: &Path) -> Result<bool, String> {
    let (own, armed) = (&p.process[SCRIPT], Cell::new(false));
    copy(from, to, |_, text| {
        let (new, was) = disarmed(text, own)?;
        armed.set(armed.get() || was);
        Ok(Some(new))
    })?;
    Ok(armed.get())
}

pub(crate) fn all_of(f: impl Read) -> Result<String, String> {
    let mut b = Vec::new();
    f.take(MAX_SETTINGS + 1).read_to_end(&mut b).map_err(|x| x.to_string())?;
    if b.len() as u64 > MAX_SETTINGS { Err("the settings in it are too large".into()) } else { Ok(String::from_utf8_lossy(&b).into_owned()) }
}

/// Copies a project. `change` gets the name and the text of each part with settings, and returns new
/// text for it, or nothing to keep it.
pub(crate) fn copy(from: &Path, to: &Path, change: impl Fn(&str, &str) -> Result<Option<String>, String>) -> Result<(), String> {
    let e = |x: &dyn std::fmt::Display| format!("The settings in this file cannot be changed: {x}");
    let mut there = HashSet::new();
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(from).map_err(|x| e(&x))?)).map_err(|x| e(&x))?;
    let mut out = zip::ZipWriter::new(File::create(to).map_err(|x| e(&x))?);
    for i in 0..z.len() {
        let mut f = z.by_index(i).map_err(|x| e(&x))?;
        let name = part_name(&f.name().map_err(|x| e(&x))?);
        if !there.insert(name.to_lowercase()) {
            return Err(e(&format!("{name} is there twice")));
        }
        let new = if is_settings(&name) { change(&name, &all_of(&mut f).map_err(|x| e(&x))?)? } else { None };
        drop(f);
        match new {
            Some(t) => {
                out.start_file(name, zip::write::SimpleFileOptions::default()).map_err(|x| e(&x))?;
                out.write_all(t.as_bytes()).map_err(|x| e(&x))?;
            }
            None => out.raw_copy_file_rename(z.by_index_raw(i).map_err(|x| e(&x))?, name).map_err(|x| e(&x))?,
        }
    }
    out.finish().map_err(|x| e(&x))?;
    Ok(())
}

/// Takes out `<metadata key="..." value="..."/>` for the given keys.
fn without(t: &str, keys: &[&str]) -> String {
    let mut out = String::with_capacity(t.len());
    let mut rest = t;
    while let Some(at) = rest.find("<metadata ") {
        let Some(end) = rest[at..].find('>').map(|n| at + n + 1) else { break };
        let tag = &rest[at..end];
        let gone = tag.ends_with("/>") && keys.iter().any(|k| tag.contains(&format!("key=\"{k}\"")));
        out.push_str(&rest[..if gone { at } else { end }]);
        rest = &rest[end..];
    }
    out + rest
}

/// What a sliced file says about itself, for a last look before it is printed.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Label {
    pub printer: Option<String>,
    pub nozzle: Option<u32>,
    pub bed: Option<u32>,
    pub plate: Option<String>,
    pub diameter: Option<String>,
    pub supports: Option<bool>,
}

/// Around the settings in a file of Bambu Studio, which has them at its beginning.
const BLOCK: [&str; 2] = ["; CONFIG_BLOCK_START", "; CONFIG_BLOCK_END"];

/// Reads the settings that the slicer writes into a sliced file, mostly at its end.
pub fn label(file: &Path) -> std::io::Result<Label> {
    let mut f = File::open(file)?;
    let n = f.metadata()?.len();
    let (first, _) = bgcode::peek(&f)?;
    let binary = first == bgcode::MARK;
    f.rewind()?;
    // Cura says what it knows at the beginning, and gives no settings.
    let (mut made_for, mut heat, mut front) = (None, [None; 2], false);
    for l in BufReader::new((&f).take(if binary { 0 } else { 40_000 })).split(b'\n') {
        let l = l?; // at most the 40,000
        let l = String::from_utf8_lossy(&l);
        let l = l.trim();
        // The others have such a block at the end, far behind the commands.
        front |= l == BLOCK[0];
        if let Some(x) = l.strip_prefix(";TARGET_MACHINE.NAME:").filter(|x| !x.is_empty()) {
            made_for = Some(x.to_string());
        }
        let mut words = l.split(' ');
        let i = match words.next() { Some("M104" | "M109") => 0, Some("M140" | "M190") => 1, _ => continue };
        let to = words.find_map(|w| w.strip_prefix('S')?.parse::<f64>().ok()).filter(|t| *t > 0.0);
        heat[i] = heat[i].or(to.map(|t| t.round() as u32));
    }
    // A binary file has them before its commands.
    f.seek(SeekFrom::Start(if binary || front { 0 } else { n.saturating_sub(400_000) }))?;
    let mut all = Map::new();
    let (mut r, mut l, mut read) = (bgcode::open(BufReader::new(f))?, Vec::new(), 0);
    loop {
        let n = next_line(&mut r, &mut l)?;
        read += n;
        // Settings are far smaller than this; pictures come before them.
        if n == 0 || binary && !l.starts_with(b";") || read > 64 << 20 || all.len() > 10_000 {
            break;
        }
        let l = String::from_utf8_lossy(&l);
        if front && l.trim_end() == BLOCK[1] {
            break;
        }
        if let Some((k, v)) = l.strip_prefix("; ").and_then(|l| l.split_once(" = ")) {
            // One value for each filament or nozzle; these files use one.
            let v = v.trim().trim_matches('"');
            all.insert(k.trim().into(), json!(v));
        }
    }
    let all = Value::from(all);
    let one = |k: &str| text(&all[k]).and_then(|v| v.split(',').next()).map(str::to_string);
    let whole = |k: &str| one(k)?.parse::<f64>().ok().map(|v| v.round() as u32);
    let plate = plate(&all["curr_bed_type"]);
    let bed = PLATES.iter().find(|p| Some(p.0) == plate).map(|p| p.1);
    Ok(Label {
        // PrusaSlicer has other names for some of these.
        printer: one("printer_model").or(made_for),
        nozzle: whole("nozzle_temperature").or_else(|| whole("temperature")).or(heat[0]),
        bed: bed.and_then(whole).or_else(|| whole("bed_temperature")).or(heat[1]),
        plate: plate.map(Into::into),
        diameter: one("nozzle_diameter"),
        supports: one("enable_support").or_else(|| one("support_material")).map(|v| v == "1"),
    })
}

#[derive(Debug, Clone, PartialEq)]
pub struct Sliced {
    /// All plates together. Layers are only given for one plate.
    pub info: GcodeInfo,
    pub plates: usize,
    pub took_s: f64,
    pub peak_mb: Option<u64>,
    /// The file brought its own settings for this printer.
    pub own: bool,
    /// Some settings came from the file, which is a project for another printer.
    pub mixed: bool,
    /// The sliced file was put where the caller wanted it.
    pub kept: bool,
    /// The file named a program to run after slicing. It was not run.
    pub disarmed: bool,
}

/// The settings in a project of PrusaSlicer.
fn prusa_project(file: &Path) -> Option<Value> {
    if !is_3mf(file) {
        return None;
    }
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(file).ok()?)).ok()?;
    let t = all_of(z.by_name(prusa::PART).ok()?).ok()?;
    Some(prusa::project(&t))
}

/// The settings in a project, if it holds complete ones.
fn project(file: &Path) -> Option<Value> {
    let mut z = zip::ZipArchive::new(BufReader::new(File::open(file).ok()?)).ok()?;
    let t = all_of(z.by_name("Metadata/project_settings.config").ok()?).ok()?;
    serde_json::from_str(&t).ok()
}

/// What makes the part, taken over from a project for another printer: walls, layers, infill, supports,
/// and what was changed by hand. Speeds stay as they are, because they belong to the printer.
fn take_over(process: &mut Value, project: &Value) -> bool {
    let Some(p) = process.as_object_mut() else { return false };
    let changed = text(&project["different_settings_to_system"][0]).unwrap_or("");
    let mut taken = false;
    for k in ["layer_height", "wall_loops", "sparse_infill_density", "sparse_infill_pattern", "enable_support"].into_iter().chain(changed.split(';')) {
        let printers = ["speed", "acceleration", "accel", "jerk", "compatible", "gcode", "post_process", "inherits", "settings_id"].iter().any(|x| k.contains(x));
        let Some(v) = project.get(k).filter(|_| !printers) else { continue };
        // Some slicers keep one value for each nozzle where others keep a single one.
        let v = match (p.get(k), v) {
            (Some(Value::Array(_)), Value::String(_)) => json!([v]),
            (Some(Value::Array(_)), _) => v.clone(),
            (_, Value::Array(a)) => a.first().cloned().unwrap_or_default(),
            _ => v.clone(),
        };
        if (v.is_string() || v.is_array()) && p.get(k) != Some(&v) {
            p.insert(k.into(), v);
            taken = true;
        }
    }
    taken
}

/// Settings from another slicer that this one refuses, with a value that it takes: its own usual one
/// where that is known, else the lowest.
fn refused(log: &Path, process: &Value) -> Vec<(String, Value)> {
    let all = fs::read(log).unwrap_or_default();
    String::from_utf8_lossy(&all).lines().filter_map(|l| {
        let (k, rest) = l.trim().split_once(": ")?;
        let low = rest.split_once(" not in range [")?.1.split(',').next()?.trim().parse::<f64>().ok()?;
        let single = json!(match k { "raft_first_layer_expansion" => "2".to_string(), _ => low.to_string() });
        let v = if process[k].is_array() { json!([single]) } else { single };
        (!k.contains(' ')).then(|| (k.to_string(), v))
    }).collect()
}

/// Slices one file in `work`, a folder for this alone, which is emptied before and after.
/// The sliced file goes to `keep` if there is one plate.
pub fn slice(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, work: &Path, keep: Option<&Path>, stop: &dyn Fn() -> bool) -> Result<Sliced, String> {
    let clean = || match fs::remove_dir_all(work) {
        Err(x) if x.kind() != std::io::ErrorKind::NotFound => Err(format!("{} cannot be emptied: {x}", work.display())),
        _ => Ok(()),
    };
    clean()?;
    let mut r = slice_in(s, p, file, tune, work, stop);
    if let (Ok(Sliced { plates: 1, kept, .. }), Some(to)) = (&mut r, keep) {
        let from = fs::read_dir(work.join("out")).ok().and_then(|d| d.flatten().map(|x| x.path()).find(|p| p.extension().is_some_and(|e| e == "gcode")));
        *kept = from.is_some_and(|f| fs::rename(f, to).is_ok());
    }
    match &r {
        Ok(x) => crate::trace::note("slicer", &format!("{}: sliced in {:.1} s, {} MB", s.make.name(), x.took_s, x.peak_mb.map_or("?".into(), |m| m.to_string()))),
        Err(why) => crate::trace::note("slicer", &format!("{}: {why}{}", s.make.name(), tail(&work.join("log.txt")))),
    }
    let _ = clean();
    r
}

/// The end of the slicer's own log, for the technical log.
fn tail(log: &Path) -> String {
    let all = fs::read(log).unwrap_or_default();
    let text = String::from_utf8_lossy(&all[all.len().saturating_sub(200_000)..]).into_owned();
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !["[debug]", "[trace]"].iter().any(|k| l.contains(k))).collect();
    lines[lines.len().saturating_sub(25)..].iter().map(|l| format!("\n{}", l.chars().take(300).collect::<String>())).collect()
}

/// A program of the user's, to be started. When this app runs from an AppImage, the variables that lead to the libraries
/// in there are not handed on: another program would take the wrong ones.
pub(crate) fn program(exe: &Path) -> Command {
    let mut c = Command::new(exe);
    if let Some(inside) = std::env::var("APPDIR").ok().filter(|d| !cfg!(windows) && d.len() > 1) {
        for (k, v) in std::env::vars_os() {
            let Some(v) = v.to_str().filter(|v| v.contains(&inside)) else { continue };
            let rest: Vec<&str> = v.split(':').filter(|p| !p.is_empty() && !p.contains(&inside)).collect();
            if rest.is_empty() { c.env_remove(k) } else { c.env(k, rest.join(":")) };
        }
        for k in ["APPDIR", "APPIMAGE", "ARGV0", "OWD", "GDK_BACKEND", "GTK_THEME"] {
            c.env_remove(k);
        }
    }
    c
}

/// Opens the slicer's window with a file.
pub fn launch(s: &Slicer, file: &Path) -> Result<(), String> {
    let window = s.exe.with_file_name("prusa-slicer.exe");
    let exe = if s.make == Make::Prusa && window.is_file() { &window } else { &s.exe };
    let mut c = program(exe);
    if let Some(d) = exe.parent() {
        c.current_dir(d);
    }
    c.arg(file).stdin(Stdio::null()).stdout(Stdio::null()).stderr(Stdio::null()).spawn().map_err(|x| format!("{} did not start: {x}", s.make.name()))?;
    Ok(())
}

/// A project for the printer of the profile.
pub fn is_own(p: &Profile, file: &Path) -> bool {
    if !p.machine["piles"].is_null() {
        return cura::is_own(p, file);
    }
    prusa_project(file).is_some_and(|v| prusa::is_for(p, &v)) || is_3mf(file) && project(file).is_some_and(|v| !v["printer_model"].is_null() && v["printer_model"] == p.machine["printer_model"])
}

/// The settings that are not as in the settings they are built on. When it opens a project, the slicer
/// takes all others from its own files.
fn changed(is: &Value, was: &Value) -> Vec<String> {
    let all = is.as_object().into_iter().flatten();
    all.filter(|(k, v)| was[k.as_str()] != **v && !["name", "from", "curr_bed_type", "different_settings_to_system"].contains(&k.as_str()) && !k.ends_with("_settings_id")).map(|(k, _)| k.clone()).collect()
}

/// Changes a project, which holds everything together. It also lists what is changed in it, and the
/// slicer takes back every other difference. The names that no object may overrule are returned.
fn retune(make: Make, all: &mut Value, tune: &Tune, exchanged: bool) -> Vec<&'static str> {
    let before = all.clone();
    let over = tune.shape(make, all);
    let shaped = all.clone();
    tune.heat(all);
    let (print, heat) = (changed(&shaped, &before), changed(all, &shaped));
    let n = all["filament_settings_id"].as_array().map_or(1, Vec::len).max(1);
    let old = all["different_settings_to_system"].as_array().cloned().unwrap_or_default();
    let list: Vec<String> = (0..n + 2).map(|i| {
        let mut keys: Vec<&str> = old.get(i).and_then(Value::as_str).unwrap_or("").split(';').filter(|k| !k.is_empty()).collect();
        // The new filament comes as it is in the slicer.
        if exchanged && (1..=n).contains(&i) {
            keys.clear();
        }
        let more = if i == 0 { &print[..] } else if i <= n { &heat[..] } else { &[] };
        for k in more {
            if !keys.contains(&k.as_str()) {
                keys.push(k);
            }
        }
        keys.join(";")
    }).collect();
    all["different_settings_to_system"] = json!(list);
    over
}

/// Writes a project that holds the file and the settings it is sliced with, for the slicer's window.
pub fn project_for(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, work: &Path, to: &Path, stop: &dyn Fn() -> bool) -> Result<(), String> {
    if s.make == Make::Cura {
        return Err("Cura takes no settings from another program.".into());
    }
    let _ = fs::remove_dir_all(work);
    fs::create_dir_all(work).map_err(|x| x.to_string())?;
    let r = project_in(s, p, file, tune, work, stop).and_then(|new| {
        fs::create_dir_all(to.parent().unwrap_or(to)).map_err(|x| x.to_string())?;
        fs::rename(new, to).map_err(|x| x.to_string())
    });
    let _ = fs::remove_dir_all(work);
    r
}

fn project_in(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, work: &Path, stop: &dyn Fn() -> bool) -> Result<PathBuf, String> {
    // The slicer reads the file here too, before its window does.
    let safe = work.join("safe.3mf");
    let file = if is_3mf(file) {
        disarm(p, file, &safe)?;
        &safe
    } else { file };
    let sized = fitted(p, file, tune, work)?;
    let file = sized.as_deref().unwrap_or(file);
    let other = tune.filament.as_deref().map(|n| self::filament(s, p, n)).transpose()?;
    if s.make == Make::Prusa {
        return prusa_in(s, p, file, tune, other.as_ref(), work, stop, true).map(|x| x.1);
    }
    let exchanged = other.is_some();
    let Plan { mut process, mut filament, own, .. } = settle(s.make, p, file, other.as_ref());
    let new = work.join("new.3mf");
    if own {
        let over = retune(s.make, &mut process, tune, exchanged);
        rewrite(file, &new, Some(&process), &over)?;
        return Ok(new);
    }
    let before = filament.clone();
    let over = tune.shape(s.make, &mut process);
    tune.heat(&mut filament);
    let mut source = file.to_path_buf();
    if is_3mf(file) && !over.is_empty() {
        source = work.join("changed.3mf");
        rewrite(file, &source, None, &over)?;
    }
    let mut r = run_it(s, p, (&process, &filament), &source, work, stop, own, true);
    for _ in 0..2 {
        if work.join("out").join(PROJECT).is_file() {
            break;
        }
        let bad = refused(&work.join("log.txt"), &process);
        if bad.is_empty() || bad.iter().any(|b| tune.more.contains_key(&b.0)) {
            break;
        }
        bad.into_iter().for_each(|(k, v)| process[k] = v);
        r = run_it(s, p, (&process, &filament), &source, work, stop, own, true);
    }
    let code = r?.2;
    let out = work.join("out").join(PROJECT);
    let mut settings = project(&out).ok_or_else(|| last_words(&work.join("log.txt")).map_or_else(|| format!("{} made no project (code {code})", s.make.name()), |why| format!("{} made no project: {why}", s.make.name())))?;
    settings["different_settings_to_system"] = json!([changed(&process, &p.process).join(";"), changed(&filament, &before).join(";"), ""]);
    rewrite(&out, &new, Some(&settings), &[])?;
    Ok(new)
}

/// The last line that tells of an error, else the last line.
fn last_words(log: &Path) -> Option<String> {
    let all = fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&all[all.len().saturating_sub(2_000_000)..]).into_owned();
    // What it says about its progress explains nothing.
    let chat = |l: &str| ["[debug]", "[info]", "[trace]"].iter().any(|k| l.contains(k));
    let lines: Vec<&str> = text.lines().map(str::trim).filter(|l| !l.is_empty() && !chat(l)).collect();
    let bad = |l: &&&str| { let l = l.to_lowercase(); (l.contains("error") || l.contains("fail")) && !l.contains("found error, ") };
    Some(lines.iter().rev().find(bad).or(lines.last())?.chars().take(300).collect())
}

fn slice_in(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, work: &Path, stop: &dyn Fn() -> bool) -> Result<Sliced, String> {
    fs::create_dir_all(work).map_err(|x| x.to_string())?;
    let safe = work.join("safe.3mf");
    let disarmed = is_3mf(file) && disarm(p, file, &safe)?;
    let file = if is_3mf(file) { &safe } else { file };
    if s.make == Make::Cura {
        let sized = resized(file, tune, work)?;
        return cura_in(s, p, sized.as_deref().unwrap_or(file), tune, work, stop).map(|r| Sliced { disarmed: disarmed || r.disarmed, ..r });
    }
    let sized = fitted(p, file, tune, work)?;
    let file = sized.as_deref().unwrap_or(file);
    let other = tune.filament.as_deref().map(|n| self::filament(s, p, n)).transpose()?;
    if s.make == Make::Prusa {
        let (plan, _, (took_s, peak_mb, code)) = prusa_in(s, p, file, tune, other.as_ref(), work, stop, false)?;
        return harvest(s, work, took_s, peak_mb, code, plan.own).map(|r| Sliced { mixed: plan.mixed, disarmed, ..r });
    }
    let Plan { mut process, mut filament, own, mixed, .. } = settle(s.make, p, file, other.as_ref());
    let mut source = file.to_path_buf();
    if !tune.is_empty() {
        let over = if own { retune(s.make, &mut process, tune, tune.filament.is_some()) } else {
            let over = tune.shape(s.make, &mut process);
            tune.heat(&mut filament);
            over
        };
        if is_3mf(file) {
            source = work.join("changed.3mf");
            rewrite(file, &source, own.then_some(&process), &over)?;
        }
    }
    let mut r = attempt(s, p, (&process, &filament), &source, work, stop, own);
    for _ in 0..2 {
        let bad = if own || r.is_ok() { Vec::new() } else { refused(&work.join("log.txt"), &process) };
        // What the user has set must not be exchanged silently.
        if bad.is_empty() || bad.iter().any(|b| tune.more.contains_key(&b.0)) {
            break;
        }
        bad.into_iter().for_each(|(k, v)| process[k] = v);
        r = attempt(s, p, (&process, &filament), &source, work, stop, own);
    }
    let r = r.map_err(|why| out_of_range(s, tune, &work.join("log.txt")).unwrap_or(why));
    r.map(|r| Sliced { mixed, disarmed, ..r })
}

/// Says which of the user's own values the slicer has refused, if it was one.
fn out_of_range(s: &Slicer, tune: &Tune, log: &Path) -> Option<String> {
    let all = fs::read(log).ok()?;
    let text = String::from_utf8_lossy(&all);
    text.lines().find_map(|l| {
        let (k, rest) = l.trim().split_once(": ")?;
        tune.more.get(k)?;
        let (low, high) = rest.split_once(" not in range [")?.1.trim_end_matches(']').split_once(',')?;
        let [group, label] = options::row(s.make, k)?.0.name();
        let n = |v: &str| v.trim().parse::<f64>().ok().map(|v| v.to_string());
        Some(format!("{} does not take this value. {group}, {label}: from {} to {}.", s.make.name(), n(low)?, n(high)?))
    })
}

const PROJECT: &str = "project.3mf";

/// The file as the slicer has to get it, where that is another one: in another size, or a plate of this
/// app for a printer whose plate has its middle elsewhere.
fn fitted(p: &Profile, file: &Path, tune: &Tune, work: &Path) -> Result<Option<PathBuf>, String> {
    let (Some(was), Some(room)) = (crate::layout::made_for(file), crate::plate::Room::of(&p.machine)) else { return resized(file, tune, work) };
    let by = [0, 1].map(|k| room.middle()[k] - was[k]);
    if by.iter().all(|v| v.abs() < 0.01) {
        return Ok(None);
    }
    let to = work.join("plate.3mf");
    crate::layout::moved(file, &to, by).map(|()| Some(to))
}

/// The shape in the size that was set for it, in a file of the same name. The slicers have options
/// for this too, but some then leave the shape in the air.
fn resized(file: &Path, tune: &Tune, work: &Path) -> Result<Option<PathBuf>, String> {
    if tune.scale.is_none() && tune.turn.is_none() || !crate::model::resizes(file) {
        return Ok(None);
    }
    let dir = work.join("sized");
    fs::create_dir_all(&dir).map_err(|x| x.to_string())?;
    let to = dir.join(file.with_extension("stl").file_name().ok_or("This file has no name")?);
    crate::model::resize(file, tune.scale.unwrap_or(100.0), tune.turn.unwrap_or(0.0), &to)?;
    Ok(Some(to))
}

/// Follows what a slicer says about its progress while it runs. PrusaSlicer prints lines such as
/// "45 => Making infill". The others note a percentage in their log, in a file or in what they print.
pub struct Progress {
    work: PathBuf,
    /// How many plates there are, how many are done, and the percentage of the one it is at.
    plates: usize,
    done: usize,
    percent: f64,
    /// How much of each file was read.
    read: std::collections::HashMap<PathBuf, u64>,
    last: Instant,
}

/// The next step after each: until then no more can be said.
const STEPS: [f64; 13] = [5.0, 15.0, 20.0, 25.0, 30.0, 35.0, 45.0, 50.0, 65.0, 71.0, 75.0, 80.0, 90.0];

impl Progress {
    pub fn new(work: &Path, file: &Path) -> Progress {
        Progress { work: work.into(), plates: plates(file).max(1), done: 0, percent: 0.0, read: Default::default(), last: Instant::now() }
    }

    /// The least and the most that is done, from 0 to 1, if there is something new.
    pub fn look(&mut self) -> Option<[f64; 2]> {
        if self.last.elapsed() < Duration::from_millis(250) {
            return None;
        }
        self.last = Instant::now();
        let logs = fs::read_dir(&self.work).ok()?.flatten().map(|x| x.path()).filter(|p| p.extension().is_some_and(|x| x == "log" || x == "txt"));
        let mut new = false;
        for p in logs {
            let from = self.read.entry(p.clone()).or_default();
            let Ok(mut f) = File::open(&p) else { continue };
            let n = f.metadata().map_or(0, |m| m.len());
            // A second try begins with an empty file.
            if n < *from {
                *from = 0;
            }
            let mut b = Vec::new();
            if n == *from || f.seek(SeekFrom::Start(*from)).is_err() || f.take(8 << 20).read_to_end(&mut b).is_err() {
                continue;
            }
            // Half a line is read when it is whole.
            let Some(end) = b.iter().rposition(|c| *c == b'\n') else { continue };
            *from += end as u64 + 1;
            for l in String::from_utf8_lossy(&b[..end]).lines() {
                let Some(v) = percent(l) else { continue };
                if v + 40.0 < self.percent && self.done + 1 < self.plates {
                    self.done += 1;
                    self.percent = 0.0;
                }
                new |= v > self.percent;
                self.percent = self.percent.max(v);
            }
        }
        let whole = |v: f64| ((self.done as f64 + v / 100.0) / self.plates as f64).min(0.99);
        new.then(|| [whole(self.percent), whole(STEPS.into_iter().find(|s| *s > self.percent).unwrap_or(99.0))])
    }
}

fn percent(line: &str) -> Option<f64> {
    if let Some(v) = cura::percent(line) {
        return Some(v);
    }
    let v = match line.split_once("percent=") {
        Some((_, r)) => r.split(',').next()?,
        None => line.split_once(" => ")?.0,
    };
    v.trim().parse::<f64>().ok().filter(|v| (0.0..=100.0).contains(v))
}

/// How many plates a project of Orca Slicer or its relatives has.
fn plates(file: &Path) -> usize {
    let count = || {
        let mut z = zip::ZipArchive::new(BufReader::new(File::open(file).ok()?)).ok()?;
        let mut t = String::new();
        z.by_name("Metadata/model_settings.config").ok()?.take(50_000_000).read_to_string(&mut t).ok()?;
        Some(t.matches("<plate>").count())
    };
    if is_3mf(file) { count().unwrap_or(1) } else { 1 }
}

/// Runs PrusaSlicer, to slice or only to write a project. Returns the settings it was given and the
/// place of the project.
#[allow(clippy::too_many_arguments)]
fn prusa_in(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, filament: Option<&Value>, work: &Path, stop: &dyn Fn() -> bool, export: bool) -> Result<(prusa::Plan, PathBuf, (f64, Option<u64>, i32)), String> {
    let project = prusa_project(file);
    let has = project.is_some();
    let mut plan = prusa::settle(p, project, filament);
    let over = prusa::tune(tune, &mut plan.all);
    if !export {
        // The same commands as text, which every printer takes and the app can show.
        plan.all["binary_gcode"] = json!("0");
    }
    let set = |from: &Path, to: &Path| prusa::rewrite(from, to, &plan.all, |t| without(t, &over));
    let new = work.join("new.3mf");
    let mut source = file;
    if has {
        // Its own settings would fill in where these say nothing.
        set(file, &new)?;
        if export && plan.own {
            return Ok((plan, new, (0.0, None, 0)));
        }
        source = &new;
    }
    let out = work.join("out");
    fs::create_dir_all(&out).map_err(|x| x.to_string())?;
    let ini = work.join("settings.ini");
    fs::write(&ini, prusa::lines(&plan.all, "")).map_err(|x| x.to_string())?;
    let to = out.join(if export { PROJECT } else { "plate.gcode" });
    let mut c = program(&s.exe);
    c.arg("--datadir").arg(work.join("data")).arg("--load").arg(&ini).arg(if export { "--export-3mf" } else { "--export-gcode" });
    if plan.own || crate::layout::made_for(source).is_some() {
        c.arg("--dont-arrange");
    } else if let Some([x, y]) = prusa::middle(&plan.all).filter(|_| export) {
        // A project is written without arranging, and its objects would lie at the edge of the bed.
        c.args(["--center", &format!("{x},{y}")]);
    }
    c.arg("--output").arg(&to).arg(source).current_dir(work).stdin(Stdio::null());
    let ran = logged(s, &mut c, work, stop)?;
    if !export {
        return Ok((plan, to, ran));
    }
    if !to.is_file() {
        let name = s.make.name();
        return Err(last_words(&work.join("log.txt")).map_or_else(|| format!("{name} made no project (code {})", ran.2), |why| format!("{name} made no project: {why}")));
    }
    // The program leaves the settings out of a project that it writes without its window.
    let done = work.join("project.3mf");
    set(&to, &done)?;
    Ok((plan, done, ran))
}

/// Runs Cura's engine.
fn cura_in(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, work: &Path, stop: &dyn Fn() -> bool) -> Result<Sliced, String> {
    if plates(file) > 1 {
        return Err("This project has more than one plate, and Cura knows only one.".into());
    }
    let (mut c, extra) = cura::prepare(s, p, file, tune, work)?;
    let (took_s, peak_mb, code) = logged(s, &mut c, work, stop)?;
    let mut r = harvest(s, work, took_s, peak_mb, code, false)?;
    let (info, to) = (&mut r.info, work.join("out").join("plate.gcode"));
    if cura::unfinished(&to) {
        return Err("This version of Cura is too old for the app: its engine leaves parts of the start code open. Install the newest one.".into());
    }
    (info.density, info.diameter) = (info.density.or(extra.density), info.diameter.or(extra.diameter));
    info.material = info.material.take().or(extra.material);
    info.nozzle = info.nozzle.or(extra.nozzle);
    (r.own, r.disarmed) = (extra.own, extra.left_out);
    if !p.machine["piles"][0]["scripts"].is_null() {
        // Cura's own scripts, such as a pause, would be missing in it. Only the numbers count.
        let _ = fs::remove_file(to);
    }
    Ok(r)
}

/// Runs the program with everything that it prints in a file.
fn logged(s: &Slicer, c: &mut Command, work: &Path, stop: &dyn Fn() -> bool) -> Result<(f64, Option<u64>, i32), String> {
    let to = File::create(work.join("log.txt")).map_err(|x| x.to_string())?;
    c.stdout(to.try_clone().map_err(|x| x.to_string())?).stderr(to);
    let began = Instant::now();
    let (peak_mb, code) = run::quietly(s.make.name(), c, stop)?;
    Ok((began.elapsed().as_secs_f64(), peak_mb, code))
}

/// Gives the slicer a folder of its own for its settings. Bambu Studio refuses this option. Without its window
/// it does not touch the user's folder.
fn apart(s: &Slicer, c: &mut Command, work: &Path) {
    if s.make != Make::Bambu {
        c.arg("--datadir").arg(work.join("data"));
    }
}

/// Runs the slicer without its window, to slice or only to write a project. Returns the time it took,
/// the memory and the exit code.
#[allow(clippy::too_many_arguments)]
fn run_it(s: &Slicer, p: &Profile, (process, filament): (&Value, &Value), file: &Path, work: &Path, stop: &dyn Fn() -> bool, own: bool, export: bool) -> Result<(f64, Option<u64>, i32), String> {
    let out = work.join("out");
    fs::create_dir_all(&out).map_err(|x| x.to_string())?;
    let mut c = program(&s.exe);
    apart(s, &mut c, work);
    c.args(if export { ["--export-3mf", PROJECT] } else { ["--slice", "0"] }).arg("--allow-newer-file");
    // Its log then tells how far it is. That takes no time that could be measured.
    c.args(["--debug", "5"]);
    if !is_3mf(file) {
        c.args(["--arrange", "1"]);
    } else if crate::layout::made_for(file).is_some() {
        // Without this it arranges every file that does not come from itself.
        c.args(["--arrange", "0"]);
    }
    if !own {
        for (n, v) in [("machine", &p.machine), ("process", process), ("filament", filament)] {
            fs::write(work.join(format!("{n}.json")), v.to_string()).map_err(|x| x.to_string())?;
        }
        // Names without a folder, because a semicolon in a path would split it.
        c.args(["--load-settings", "machine.json;process.json", "--load-filaments", "filament.json"]);
    }
    c.arg("--outputdir").arg(&out).arg(file).current_dir(work).stdin(Stdio::null());
    logged(s, &mut c, work, stop)
}

fn attempt(s: &Slicer, p: &Profile, settings: (&Value, &Value), file: &Path, work: &Path, stop: &dyn Fn() -> bool, own: bool) -> Result<Sliced, String> {
    let (took_s, peak_mb, code) = run_it(s, p, settings, file, work, stop, own, false)?;
    harvest(s, work, took_s, peak_mb, code, own)
}

/// Reads what the slicer has written.
fn harvest(s: &Slicer, work: &Path, took_s: f64, peak_mb: Option<u64>, code: i32, own: bool) -> Result<Sliced, String> {
    let (out, log) = (work.join("out"), work.join("log.txt"));
    let mut plates = Vec::new();
    for x in fs::read_dir(&out).map_err(|x| x.to_string())?.flatten().filter(|x| x.path().extension().is_some_and(|e| e == "gcode")) {
        let f = File::open(x.path()).map_err(|x| x.to_string())?;
        plates.push(gcode::analyse(BufReader::with_capacity(1 << 18, f)).map_err(|x| x.to_string())?);
    }
    let said = fs::read(out.join("result.json")).ok().and_then(|b| serde_json::from_slice::<Value>(&b).ok());
    let failed = said.as_ref().filter(|v| v["return_code"].as_i64() != Some(0)).and_then(|v| v["error_string"].as_str());
    if failed.is_some() || plates.iter().map(|i| i.total_mm).sum::<f64>() <= 0.0 {
        return Err(match failed {
            Some(why) => format!("{}: {}", s.make.name(), why.chars().take(200).collect::<String>()),
            // The reason is only in what it prints; on Windows it writes no result.json.
            None => match if s.make == Make::Cura { cura::reason(&String::from_utf8_lossy(&fs::read(&log).unwrap_or_default())) } else { last_words(&log) } {
                Some(why) => format!("{} did not slice this file (code {code}): {why}", s.make.name()),
                None => format!("{} did not slice this file and gave no reason (code {code}).", s.make.name()),
            },
        });
    }
    let n = plates.len();
    let mut info = plates.swap_remove(0);
    if n > 1 {
        let add = |a: Option<f64>, b: Option<f64>| Some(a? + b?);
        for i in plates {
            info.total_mm += i.total_mm;
            info.slicer_mm = add(info.slicer_mm, i.slicer_mm);
            info.slicer_g = add(info.slicer_g, i.slicer_g);
            info.time_s = info.time_s.zip(i.time_s).map(|(a, b)| a + b);
            info.filaments = info.filaments.max(i.filaments);
        }
        info.layer_start_mm.clear();
    }
    Ok(Sliced { info, plates: n, took_s, peak_mb, own, mixed: false, kept: false, disarmed: false })
}

#[cfg(windows)]
mod run {
    use super::*;
    use std::mem::{size_of, zeroed};
    use std::os::windows::{ffi::OsStringExt, io::AsRawHandle, process::CommandExt};
    use std::ptr::{null, null_mut};
    use windows_sys::Win32::Foundation::{CloseHandle, HANDLE};
    use windows_sys::Win32::System::JobObjects::*;
    use windows_sys::Win32::System::ProcessStatus::*;
    use windows_sys::Win32::System::Registry::*;
    use windows_sys::Win32::System::Threading::*;

    struct Job(HANDLE);
    impl Drop for Job {
        fn drop(&mut self) {
            // Also ends the slicer if it still runs.
            unsafe { CloseHandle(self.0) };
        }
    }

    /// Where the installer says that the program is.
    pub fn installed(entry: &str) -> Option<PathBuf> {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let value = wide("DisplayIcon");
        [HKEY_LOCAL_MACHINE, HKEY_CURRENT_USER].into_iter().find_map(|root| {
            ["", "WOW6432Node\\"].into_iter().find_map(|w| {
                let key = wide(&format!("SOFTWARE\\{w}Microsoft\\Windows\\CurrentVersion\\Uninstall\\{entry}"));
                let (mut b, mut n) = ([0u16; 1024], 2048u32);
                let r = unsafe { RegGetValueW(root, key.as_ptr(), value.as_ptr(), RRF_RT_REG_SZ, null_mut(), b.as_mut_ptr().cast(), &mut n) };
                let text = std::ffi::OsString::from_wide(&b[..b.iter().position(|c| *c == 0)?]);
                let p = PathBuf::from(text.to_string_lossy().trim_matches('"').split(",").next()?);
                (r == 0 && p.is_file() && p.extension().is_some_and(|x| x.eq_ignore_ascii_case("exe"))).then_some(p)
            })
        })
    }

    pub fn quietly(name: &str, c: &mut Command, stop: &dyn Fn() -> bool) -> Result<(Option<u64>, i32), String> {
        unsafe {
            let job = Job(CreateJobObjectW(null(), null()));
            let mut l: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = zeroed();
            l.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE | JOB_OBJECT_LIMIT_JOB_MEMORY | JOB_OBJECT_LIMIT_PRIORITY_CLASS;
            l.BasicLimitInformation.PriorityClass = BELOW_NORMAL_PRIORITY_CLASS;
            l.JobMemoryLimit = MAX_MEMORY as usize;
            let (mut mine, mut all) = (0usize, 0usize);
            let mut core = 0;
            if GetProcessAffinityMask(GetCurrentProcess(), &mut mine, &mut all) != 0 && mine != 0 {
                // The last core; Windows itself is busiest on the first.
                l.BasicLimitInformation.LimitFlags |= JOB_OBJECT_LIMIT_AFFINITY;
                core = 1 << (usize::BITS - 1 - mine.leading_zeros());
                l.BasicLimitInformation.Affinity = core;
            }
            let size = size_of::<JOBOBJECT_EXTENDED_LIMIT_INFORMATION>() as u32;
            if job.0.is_null() || SetInformationJobObject(job.0, JobObjectExtendedLimitInformation, (&raw const l).cast(), size) == 0 {
                return Err("Windows did not allow the limits for the slicer.".into());
            }
            let mut child = c.creation_flags(CREATE_NO_WINDOW | BELOW_NORMAL_PRIORITY_CLASS).spawn().map_err(|x| format!("{name} did not start: {x}"))?;
            if AssignProcessToJobObject(job.0, child.as_raw_handle()) == 0 {
                let _ = child.kill();
                return Err("Windows did not allow the limits for the slicer.".into());
            }
            let process = child.as_raw_handle();
            if core != 0 {
                SetProcessAffinityMask(process, core);
            }
            let used = || {
                let mut m: PROCESS_MEMORY_COUNTERS = zeroed();
                let ok = K32GetProcessMemoryInfo(process, &raw mut m, size_of::<PROCESS_MEMORY_COUNTERS>() as u32);
                if ok == 0 { 0 } else { m.PeakPagefileUsage.max(m.PeakWorkingSetSize) as u64 }
            };
            let mut peak = 0;
            let code = wait(name, &mut child, stop, &mut || {
                peak = peak.max(used());
                // The job refuses more than this; the slicer may then hang instead of ending.
                peak > MAX_MEMORY / 20 * 19
            })?;
            peak = peak.max(used());
            Ok(((peak > 0).then_some(peak >> 20), code))
        }
    }
}

#[cfg(not(windows))]
mod run {
    use super::*;
    use std::os::unix::process::CommandExt;

    pub fn installed(_entry: &str) -> Option<PathBuf> {
        None
    }

    /// The last of the cores that this app may use.
    #[cfg(target_os = "linux")]
    fn last_core() -> Option<libc::cpu_set_t> {
        unsafe {
            let (mut all, mut one): (libc::cpu_set_t, libc::cpu_set_t) = (std::mem::zeroed(), std::mem::zeroed());
            let size = std::mem::size_of::<libc::cpu_set_t>();
            (libc::sched_getaffinity(0, size, &mut all) == 0).then_some(())?;
            libc::CPU_SET((0..libc::CPU_SETSIZE as usize).rev().find(|i| libc::CPU_ISSET(*i, &all))?, &mut one);
            Some(one)
        }
    }

    /// Memory in bytes of a program and of all that it has started: what it has now, and the most that each has had.
    fn used(id: u32, depth: usize) -> (u64, u64) {
        let text = fs::read_to_string(format!("/proc/{id}/status")).unwrap_or_default();
        let kb = |k: &str| text.lines().find_map(|l| l.strip_prefix(k)?.split_whitespace().next()?.parse::<u64>().ok()).unwrap_or(0);
        let mut sum = ((kb("VmRSS:") + kb("VmSwap:")) << 10, kb("VmHWM:") << 10);
        if depth > 0 {
            for thread in fs::read_dir(format!("/proc/{id}/task")).into_iter().flatten().flatten() {
                for child in fs::read_to_string(thread.path().join("children")).unwrap_or_default().split_whitespace().filter_map(|n| n.parse().ok()) {
                    let more = used(child, depth - 1);
                    sum = (sum.0 + more.0, sum.1 + more.1);
                }
            }
        }
        sum
    }

    pub fn quietly(name: &str, c: &mut Command, stop: &dyn Fn() -> bool) -> Result<(Option<u64>, i32), String> {
        // A group of its own, so that everything that it starts ends with it.
        c.process_group(0);
        #[cfg(target_os = "linux")]
        {
            let (core, me) = (last_core(), std::process::id() as libc::pid_t);
            // Between fork and exec: only calls into the system, nothing that needs memory or a lock.
            unsafe {
                c.pre_exec(move || {
                    libc::setpriority(libc::PRIO_PROCESS, 0, 10);
                    if let Some(core) = &core {
                        libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), core);
                    }
                    // It ends when the app ends, also when that is not by choice.
                    libc::prctl(libc::PR_SET_PDEATHSIG, libc::SIGKILL);
                    if libc::getppid() != me { libc::_exit(1) }
                    Ok(())
                });
            }
        }
        let mut child = c.spawn().map_err(|x| format!("{name} did not start: {x}"))?;
        let (id, mut peak) = (child.id(), 0);
        let code = wait(name, &mut child, stop, &mut || {
            let (now, most) = used(id, 8);
            peak = peak.max(now).max(most);
            now > MAX_MEMORY
        });
        // Also what it left behind.
        unsafe { libc::kill(-(id as libc::pid_t), libc::SIGKILL) };
        Ok(((peak > 0).then_some(peak >> 20), code?))
    }
}

fn wait(name: &str, child: &mut std::process::Child, stop: &dyn Fn() -> bool, full: &mut dyn FnMut() -> bool) -> Result<i32, String> {
    let began = Instant::now();
    loop {
        if let Some(end) = child.try_wait().map_err(|x| x.to_string())? {
            return Ok(end.code().unwrap_or(-1));
        }
        let (late, big) = (began.elapsed() > PATIENCE, full());
        if late || big || stop() {
            let _ = child.kill();
            let _ = child.wait();
            return Err(if big { format!("{name} needed more than {} GB of memory for this file.", MAX_MEMORY >> 30) } else if late { format!("{name} needed more than {} minutes for this file.", PATIENCE.as_secs() / 60) } else { STOPPED.into() });
        }
        std::thread::sleep(Duration::from_millis(100));
    }
}

/// Said when the app closes in the middle; it is not a fault of the file.
pub const STOPPED: &str = "Stopped";

#[cfg(all(test, target_os = "linux"))]
mod tests {
    use super::*;

    fn shell(text: &str) -> Command {
        let mut c = Command::new("sh");
        c.args(["-c", text]);
        c
    }

    #[test]
    fn a_slicer_is_kept_within_its_limits() {
        let d = tempfile::tempdir().unwrap();
        let note = |name: &str| fs::read_to_string(d.path().join(name)).unwrap();
        // One core, a low priority, and the code at the end is passed on.
        let c = &mut shell("nproc > cores; nice > nice; exit 7");
        assert_eq!(run::quietly("It", c.current_dir(&d), &|| false).unwrap().1, 7);
        assert_eq!((note("cores").trim(), note("nice").trim()), ("1", "10"));
        // What it started ends with it, also in the background and when it is stopped.
        for (text, stop) in [("sleep 60 & echo $! > child", false), ("sleep 60 & echo $! > child; wait", true)] {
            let _ = fs::remove_file(d.path().join("child"));
            let done = run::quietly("It", shell(text).current_dir(&d), &|| stop && fs::read_to_string(d.path().join("child")).is_ok_and(|t| t.ends_with('\n')));
            assert_eq!(done.is_err(), stop);
            std::thread::sleep(Duration::from_millis(200));
            let state = fs::read_to_string(format!("/proc/{}/stat", note("child").trim())).unwrap_or_default();
            assert!(state.is_empty() || state.contains(") Z "), "{state}");
        }
        // The memory of a program that it starts counts too.
        let big = "sh -c 'tail -c 300M /dev/zero | tail -n 1 > /dev/null'; true";
        let peak = run::quietly("It", &mut shell(big), &|| false).unwrap().0.unwrap();
        assert!(peak > 200, "{peak} MB");
    }
}
