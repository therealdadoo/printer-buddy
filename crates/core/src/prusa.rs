//! PrusaSlicer is of another family than ELEGOO Slicer and Orca Slicer. Its settings are lines of text
//! with other names, many of them together in one file for each maker of printers. Which filaments and
//! print settings suit a printer is given as a condition. This file reads them, and gives the shared
//! part in `slicer.rs` what it needs. In a `Profile` they are kept as the slicer writes them.
use crate::slicer::{copy, key, short, Filament, Profile, Slicer, Tune, Usual, MAX_BED, MAX_NOZZLE};
use serde_json::{json, Map, Value};
use std::collections::HashMap;
use std::fs;
use std::io::Write;
use std::path::Path;

type Lines<'a> = Vec<(&'a str, &'a str)>;

/// Vendor files are 2 MB at most today.
const MAX_FILE: u64 = 32 << 20;
/// Where a project keeps its settings.
pub const PART: &str = "Metadata/Slic3r_PE.config";
pub const SCRIPT: &str = "post_process";

fn read(p: &Path) -> Option<String> {
    let small = fs::metadata(p).ok()?.len() <= MAX_FILE;
    small.then(|| fs::read(p).ok()).flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
}

/// The sections of a file, each with its lines. Lines before the first section are in one without a name.
fn sections(t: &str) -> Vec<(&str, Lines<'_>)> {
    let mut all = vec![("", Vec::new())];
    for l in t.trim_start_matches('\u{feff}').lines().map(str::trim) {
        if let Some(name) = l.strip_prefix('[').and_then(|l| l.strip_suffix(']')) {
            all.push((name, Vec::new()));
        } else if let Some((k, v)) = l.split_once('=').filter(|_| !l.starts_with(['#', ';'])) {
            all.last_mut().expect("there is a first").1.push((k.trim(), v.trim()));
        }
    }
    all
}

fn bare(v: &str) -> &str {
    v.strip_prefix('"').and_then(|v| v.strip_suffix('"')).unwrap_or(v)
}

/// The names in a list such as `"One";"Two"`.
fn names(v: &str) -> impl Iterator<Item = &str> {
    v.split(';').map(|n| bare(n.trim())).filter(|n| !n.is_empty())
}

/// All files with settings, read once.
struct Files { notes: String, vendors: Vec<String>, own: Vec<(&'static str, String, String)> }

const KINDS: [&str; 3] = ["printer", "print", "filament"];

impl Files {
    fn read(s: &Slicer) -> Option<Files> {
        let notes = read(&s.notes_file())?;
        let list = |dir: &str| {
            let mut all: Vec<_> = fs::read_dir(s.data.join(dir)).into_iter().flatten().flatten().map(|x| x.path()).filter(|p| p.extension().is_some_and(|e| e == "ini")).collect();
            all.sort();
            all
        };
        let own = |kind: &'static str| list(kind).into_iter().filter_map(move |p| Some((kind, p.file_stem()?.to_string_lossy().into_owned(), read(&p)?)));
        Some(Files { notes, vendors: list("vendor").iter().filter_map(|p| read(p)).collect(), own: KINDS.into_iter().flat_map(own).collect() })
    }
}

/// All settings by kind and name.
struct Book<'a> {
    notes: HashMap<&'a str, Lines<'a>>,
    system: HashMap<(&'a str, &'a str), Lines<'a>>,
    own: HashMap<(&'a str, &'a str), Lines<'a>>,
}

impl<'a> Book<'a> {
    fn new(f: &'a Files) -> Book<'a> {
        let vendors = f.vendors.iter().flat_map(|t| sections(t));
        Book {
            notes: sections(&f.notes).into_iter().collect(),
            system: vendors.filter_map(|(n, l)| Some((n.split_once(':').filter(|(k, _)| KINDS.contains(k) || *k == "printer_model")?, l))).collect(),
            own: f.own.iter().map(|(k, n, t)| ((*k, n.as_str()), sections(t).swap_remove(0).1)).collect(),
        }
    }

    fn at(&self, kind: &'a str, name: &'a str) -> Option<&Lines<'a>> {
        self.own.get(&(kind, name)).or_else(|| self.system.get(&(kind, name)))
    }

    /// One setting, also when it is taken over from other settings. The last of those counts.
    fn get(&self, kind: &'a str, name: &'a str, k: &str, depth: usize) -> Option<&'a str> {
        let l = self.at(kind, name)?;
        let of = |k: &str| l.iter().rev().find(|x| x.0 == k).map(|x| x.1);
        of(k).or_else(|| {
            let up: Vec<&str> = names(of("inherits")?).collect();
            up.into_iter().rev().filter(|u| depth < 20 && *u != name).find_map(|u| self.get(kind, u, k, depth + 1))
        })
    }

    fn collect(&self, kind: &'a str, name: &'a str, into: &mut Map<String, Value>, depth: usize) {
        let Some(l) = self.at(kind, name) else { return };
        for u in l.iter().filter(|x| x.0 == "inherits" && depth < 20).flat_map(|x| names(x.1)).filter(|u| *u != name) {
            self.collect(kind, u, into, depth + 1);
        }
        into.extend(l.iter().map(|(k, v)| (k.to_string(), json!(v))));
    }

    /// Complete settings, under the name that they have in the slicer.
    fn whole(&self, kind: &'a str, name: &'a str) -> Option<Map<String, Value>> {
        // Vendors rename their settings now and then.
        let name = if self.at(kind, name).is_some() { name } else {
            self.system.iter().find(|((k, _), l)| *k == kind && l.iter().any(|(k, v)| *k == "renamed_from" && names(v).any(|n| n == name)))?.0.1
        };
        let mut all = Map::new();
        self.collect(kind, name, &mut all, 0);
        // Nothing given for a number is the usual value for the slicer, but only in its own files.
        let words = |k: &str| k.ends_with("gcode") || k.ends_with("notes") || k == SCRIPT;
        all.retain(|k, v| v != "" || words(k));
        // Those are about the settings, not about the print.
        for k in ["inherits", "renamed_from", "alias"] {
            all.remove(k);
        }
        all.insert(format!("{kind}_settings_id"), json!(name));
        all.insert("name".into(), json!(name));
        Some(all)
    }

    fn note(&self, part: &str, k: &str) -> Option<&'a str> {
        self.notes.get(part)?.iter().find(|x| x.0 == k).map(|x| bare(x.1)).filter(|v| !v.is_empty())
    }

    /// Whether settings suit a printer, or a filament suits the print settings.
    fn fits(&self, kind: &'a str, name: &'a str, to: &str, with: &Value) -> bool {
        let (list, rule) = (format!("compatible_{to}s"), format!("compatible_{to}s_condition"));
        let mut named = names(self.get(kind, name, &list, 0).unwrap_or("")).peekable();
        if named.peek().is_some() {
            return named.any(|n| with["name"] == n);
        }
        let rule = self.get(kind, name, &rule, 0).unwrap_or("");
        // In the user's own files it is a text with quotes escaped.
        let rule = if rule.starts_with('"') { bare(rule).replace("\\\"", "\"").replace("\\\\", "\\") } else { rule.to_string() };
        rule.trim().is_empty() || holds(&rule, with).unwrap_or(false)
    }

    /// Everything of a kind that is for use, and not only for others to build on. The user's own come first.
    fn usable(&self, kind: &str) -> Vec<(&'a str, bool)> {
        let of = |all: &HashMap<(&'a str, &'a str), Lines<'a>>, own: bool| {
            let mut v: Vec<_> = all.keys().filter(|(k, n)| *k == kind && !(n.starts_with('*') && n.ends_with('*'))).map(|x| (x.1, own)).collect();
            v.sort();
            v
        };
        let mut all = of(&self.own, true);
        let system = of(&self.system, false);
        all.extend(system.into_iter().filter(|(n, _)| !self.own.contains_key(&(kind, *n))));
        all
    }

    /// The printers that are set up in the slicer, and the user's own.
    fn ready_printers(&self) -> Vec<(&'a str, bool)> {
        let set_up = |n: &'a str| {
            let (id, size) = (self.get("printer", n, "printer_model", 0).unwrap_or(""), self.get("printer", n, "printer_variant", 0).unwrap_or(""));
            let models = self.notes.iter().filter(|x| x.0.starts_with("vendor:")).flat_map(|x| x.1);
            models.filter(|(k, _)| k.strip_prefix("model:") == Some(id)).any(|(_, v)| names(v).any(|x| x == size))
        };
        let resin = |n: &'a str| self.get("printer", n, "printer_technology", 0) == Some("SLA");
        self.usable("printer").into_iter().filter(|(n, own)| !resin(n) && (*own || set_up(n))).collect()
    }
}

/// A value in a condition. Whether it is a number or a text shows when it is compared.
#[derive(Debug, Clone, PartialEq)]
enum Term { Text(String), Is(bool), None }

impl Term {
    fn number(&self) -> Option<f64> {
        match self { Term::Text(t) => t.parse().ok(), Term::Is(b) => Some(f64::from(*b)), Term::None => Some(0.0) }
    }
    fn yes(&self) -> bool {
        self.number().is_some_and(|n| n != 0.0)
    }
    fn text(&self) -> &str {
        match self { Term::Text(t) => t, _ => "" }
    }
}

struct Rule<'a> { left: &'a str, with: &'a Value }

/// Works out a condition such as `printer_model=~/(MK4|MK4S)/ and nozzle_diameter[0]!=0.6`.
fn holds(rule: &str, with: &Value) -> Option<bool> {
    let mut r = Rule { left: rule, with };
    let v = r.any(0)?;
    r.left.trim().is_empty().then(|| v.yes())
}

impl<'a> Rule<'a> {
    fn take(&mut self, one: &str) -> bool {
        self.left = self.left.trim_start();
        let Some(rest) = self.left.strip_prefix(one) else { return false };
        // "or" is not the beginning of "orange".
        if one.ends_with(|c: char| c.is_alphabetic()) && rest.starts_with(|c: char| c.is_alphanumeric() || c == '_') {
            return false;
        }
        self.left = rest;
        true
    }

    fn any(&mut self, depth: usize) -> Option<Term> {
        let mut v = self.all(depth)?;
        while self.take("or") || self.take("||") {
            let other = self.all(depth)?;
            v = Term::Is(v.yes() || other.yes());
        }
        Some(v)
    }

    fn all(&mut self, depth: usize) -> Option<Term> {
        let mut v = self.equal(depth)?;
        while self.take("and") || self.take("&&") {
            let other = self.equal(depth)?;
            v = Term::Is(v.yes() && other.yes());
        }
        Some(v)
    }

    fn equal(&mut self, depth: usize) -> Option<Term> {
        let a = self.one(depth)?;
        for no in [false, true] {
            if self.take(if no { "!~" } else { "=~" }) {
                let found = self.pattern()?.is_match(a.text());
                return Some(Term::Is(found != no));
            }
        }
        let Some(op) = ["==", "!=", "<>", "<=", ">=", "<", ">"].into_iter().find(|o| self.take(o)) else { return Some(a) };
        let b = self.one(depth)?;
        let order = match (a.number(), b.number()) {
            (Some(x), Some(y)) if (x - y).abs() < 1e-9 => std::cmp::Ordering::Equal,
            (Some(x), Some(y)) => x.partial_cmp(&y)?,
            _ => a.text().cmp(b.text()),
        };
        Some(Term::Is(match op { "==" => order.is_eq(), "<=" => order.is_le(), ">=" => order.is_ge(), "<" => order.is_lt(), ">" => order.is_gt(), _ => order.is_ne() }))
    }

    /// The whole text has to match.
    fn pattern(&mut self) -> Option<regex::Regex> {
        let rest = self.left.trim_start().strip_prefix('/')?;
        let mut end = None;
        let mut skip = false;
        for (i, c) in rest.char_indices() {
            match c { _ if skip => skip = false, '\\' => skip = true, '/' => { end = Some(i); break } _ => {} }
        }
        let end = end?;
        self.left = &rest[end + 1..];
        regex::RegexBuilder::new(&format!("^(?:{})$", &rest[..end])).dot_matches_new_line(true).size_limit(1 << 20).build().ok()
    }

    fn one(&mut self, depth: usize) -> Option<Term> {
        if depth > 50 {
            return None;
        }
        if self.take("(") {
            let v = self.any(depth + 1)?;
            return self.take(")").then_some(v);
        }
        if self.take("not") || !self.left.starts_with("!=") && !self.left.starts_with("!~") && self.take("!") {
            return Some(Term::Is(!self.one(depth + 1)?.yes()));
        }
        if self.take("\"") {
            let end = self.left.find('"')?;
            let t = &self.left[..end];
            self.left = &self.left[end + 1..];
            return Some(Term::Text(t.into()));
        }
        self.left = self.left.trim_start();
        let end = self.left.find(|c: char| !(c.is_alphanumeric() || c == '_' || c == '.' || c == '-')).unwrap_or(self.left.len());
        let word = &self.left[..end];
        self.left = &self.left[end..];
        if word.is_empty() {
            return None;
        }
        if word.parse::<f64>().is_ok() {
            return Some(Term::Text(word.into()));
        }
        let mut at = None;
        if self.take("[") {
            let end = self.left.find(']')?;
            at = Some(self.left[..end].trim().parse::<usize>().ok()?);
            self.left = &self.left[end + 1..];
        }
        if word == "num_extruders" {
            return Some(Term::Text(extruders(self.with).to_string()));
        }
        // What is not given has its usual value, which is none or 0 for nearly all that are asked for.
        let usual = match word { "nozzle_diameter" => Some("0.4"), "layer_height" => Some("0.3"), _ => None };
        let Some(v) = self.with[word].as_str().or(usual) else { return Some(Term::None) };
        let v = match at { Some(i) => v.split([',', ';']).nth(i).or(v.split([',', ';']).next()).unwrap_or(""), None => v };
        Some(Term::Text(bare(v.trim()).into()))
    }
}

fn extruders(printer: &Value) -> usize {
    printer["nozzle_diameter"].as_str().map_or(1, |v| v.split(',').count())
}

/// The first of several values, one for each nozzle.
pub(crate) fn first<'a>(v: &'a Value, k: &str) -> Option<&'a str> {
    let v = v[k].as_str()?;
    let one = match v.strip_prefix('"') { Some(v) => v.split('"').next()?, None => v.split([',', ';']).next()? };
    Some(one.trim()).filter(|v| !v.is_empty())
}

fn number(v: &Value, k: &str) -> Option<f64> {
    first(v, k)?.trim_end_matches('%').parse().ok()
}

/// Puts one value in the place of one or of several.
fn put(all: &mut Value, k: &str, v: &str) {
    let n = all[k].as_str().filter(|x| !x.contains('"')).map_or(1, |x| x.split(',').count());
    all[k] = json!(vec![v; n].join(","));
}

/// What is chosen in the slicer now, for a printer of `models` if there are any.
/// Tells as well whether it is for one of them.
pub fn choose(s: &Slicer, models: &[String], machine: Option<&str>) -> Result<(Profile, bool), String> {
    let missing = || format!("Open {} once and choose your printer, so that its settings exist.", s.make.name());
    let files = Files::read(s).ok_or_else(missing)?;
    let b = Book::new(&files);
    let resin = |n| b.get("printer", n, "printer_technology", 0) == Some("SLA");
    let ours = |n| {
        let id = b.get("printer", n, "printer_model", 0).unwrap_or("");
        let name = b.system.get(&("printer_model", id)).and_then(|l| l.iter().find(|x| x.0 == "name")).map_or("", |x| x.1);
        let is = [id, name.trim_end_matches(" Input Shaper")].map(str::to_lowercase);
        models.iter().map(|m| m.to_lowercase()).any(|m| !m.is_empty() && is.iter().any(|i| i.ends_with(&m)))
    };
    let chosen = b.note("presets", "printer").filter(|n| !resin(n));
    let (machine, sure) = match (machine, chosen) {
        (Some(n), _) => (n, true),
        (None, Some(n)) if models.is_empty() || ours(n) => (n, true),
        (None, other) => {
            let known = b.ready_printers().into_iter().filter(|(n, _)| ours(n));
            match known.min_by_key(|(n, own)| (b.get("printer", n, "nozzle_diameter", 0).and_then(|d| d.split(',').next()) != Some("0.4"), !own)) {
                Some(x) => (x.0, true),
                None => (other.ok_or_else(missing)?, false),
            }
        }
    };
    let lost = |n: &str| format!("The settings \"{n}\" of {} cannot be found.", s.make.name());
    let printer: Value = b.whole("printer", machine).ok_or_else(|| lost(machine))?.into();
    // What is chosen counts if it suits this printer, or else what the printer's maker gives.
    let get = |kind: &'static str, on: Option<&Value>| {
        let fits = |n: &str| {
            let n = b.at(kind, n).and_then(|_| b.own.keys().chain(b.system.keys()).find(|x| x.0 == kind && x.1 == n))?.1;
            (b.fits(kind, n, "printer", &printer) && on.is_none_or(|p| b.fits(kind, n, "print", p))).then_some(n)
        };
        let usual = first(&printer, &format!("default_{kind}_profile"));
        if let Some(n) = b.note("presets", kind).filter(|_| chosen == Some(machine)) {
            // Chosen together, so they belong together.
            if let Some(v) = b.whole(kind, n) {
                return Ok(Value::from(v));
            }
            if usual.is_none() {
                return Err(lost(n));
            }
        }
        let n = b.note("presets", kind).and_then(fits).or_else(|| usual.and_then(fits)).or_else(|| b.usable(kind).into_iter().find_map(|x| fits(x.0)));
        // Some makers give settings that suit none of their own conditions.
        n.and_then(|n| b.whole(kind, n)).or_else(|| b.whole(kind, usual?)).map(Value::from).ok_or_else(missing)
    };
    let process = get("print", None)?;
    let filament = get("filament", Some(&process))?;
    let key = key([&printer, &process, &filament]);
    Ok((Profile { machine: printer, process, filament, key }, sure))
}

/// The names of the printers that are set up in the slicer, with the user's own.
pub fn machines(s: &Slicer) -> Vec<String> {
    let Some(files) = Files::read(s) else { return Vec::new() };
    let b = Book::new(&files);
    let mut all: Vec<&str> = b.ready_printers().into_iter().map(|x| x.0).collect();
    all.extend(b.note("presets", "printer").filter(|n| b.at("printer", n).is_some() && b.get("printer", n, "printer_technology", 0) != Some("SLA")));
    all.sort_unstable();
    all.dedup();
    all.into_iter().map(Into::into).collect()
}

/// All filaments that suit the printer and the print settings of a profile.
pub fn filaments(s: &Slicer, p: &Profile) -> Vec<Filament> {
    let Some(files) = Files::read(s) else { return Vec::new() };
    let b = Book::new(&files);
    b.usable("filament").into_iter().filter(|(n, _)| b.fits("filament", n, "printer", &p.machine) && b.fits("filament", n, "print", &p.process)).map(|(n, own)| {
        let get = |k: &str| b.get("filament", n, k, 0).map(|v| bare(v.split([',', ';']).next().unwrap_or("").trim())).filter(|v| !v.is_empty());
        let num = |k: &str| get(k).and_then(|v| v.parse::<f64>().ok());
        let warm = |k: &str| num(k).filter(|v| *v > 0.0);
        Filament { name: n.into(), short: short(n).into(), material: get("filament_type").unwrap_or("PLA").into(), own, density: num("filament_density").filter(|d| (0.5..5.0).contains(d)), nozzle: warm("temperature"), bed: warm("bed_temperature") }
    }).collect()
}

pub fn filament(s: &Slicer, name: &str) -> Result<Value, String> {
    let lost = || format!("The settings \"{name}\" of {} cannot be found.", s.make.name());
    let files = Files::read(s).ok_or_else(lost)?;
    let r = Book::new(&files).whole("filament", name).ok_or_else(lost);
    r.map(Into::into)
}

/// The settings that a file is sliced with, all in one.
pub struct Plan { pub all: Value, pub own: bool, pub mixed: bool }

const SHAPE: [&str; 9] = ["layer_height", "perimeters", "fill_density", "fill_pattern", "support_material", "support_material_auto", "support_material_buildplate_only", "brim_type", "brim_width"];

fn about(k: &str) -> bool {
    k == "name" || k.starts_with("compatible_") || k.starts_with("default_") && k.ends_with("_profile")
}

pub fn settle(p: &Profile, project: Option<Value>, filament: Option<&Value>) -> Plan {
    let own = project.as_ref().is_some_and(|v| is_for(p, v));
    let mut mixed = false;
    let mut all = match &project {
        Some(v) if own => v.clone(),
        _ => {
            let mut all = Map::new();
            for part in [&p.machine, &p.process, filament.unwrap_or(&p.filament)] {
                all.extend(part.as_object().into_iter().flatten().filter(|(k, _)| !about(k)).map(|(k, v)| (k.clone(), v.clone())));
            }
            // From a project for another printer comes what makes the part, but not the speeds.
            for (k, v) in SHAPE.iter().filter_map(|k| Some((*k, project.as_ref()?.get(*k)?))) {
                mixed |= all.insert(k.into(), v.clone()).as_ref() != Some(v);
            }
            all.into()
        }
    };
    if let (true, Some(f)) = (own, filament.and_then(Value::as_object)) {
        for (k, v) in f.iter().filter(|(k, _)| !about(k)) {
            all[k] = v.clone();
        }
    }
    // Without a word about it, the program takes another value here than its window does.
    if !own && all.get("filament_seam_gap_distance").is_none() {
        all["filament_seam_gap_distance"] = json!("nil");
    }
    // Only the user's own program may run after slicing, never one that a file brings.
    all[SCRIPT] = p.process.get(SCRIPT).cloned().unwrap_or_else(|| json!(""));
    Plan { all, own, mixed }
}

pub fn is_for(p: &Profile, project: &Value) -> bool {
    first(project, "printer_model").is_some() && first(project, "printer_model") == first(&p.machine, "printer_model")
}

/// The settings in a project of PrusaSlicer.
pub fn project(text: &str) -> Value {
    let all: Map<String, Value> = text.lines().filter_map(|l| l.trim_start_matches([';', ' ']).split_once('=')).map(|(k, v)| (k.trim().to_string(), json!(v.trim()))).collect();
    all.into()
}

/// The settings as the slicer reads them.
pub fn lines(all: &Value, before: &str) -> String {
    let all = all.as_object().into_iter().flatten();
    all.filter_map(|(k, v)| Some(format!("{before}{k} = {}\n", v.as_str()?))).collect()
}

pub fn usual(p: &Profile, plan: &Plan) -> Usual {
    let all = &plan.all;
    let whole = |k: &str| number(all, k).filter(|v| *v >= 0.0).map(|v| v.round() as u32);
    let on = |k: &str| first(all, k) == Some("1");
    let heat = whole("temperature").filter(|v| *v > 0);
    let size = number(&p.machine, "nozzle_diameter").unwrap_or(0.4);
    let some = |k: &str| number(all, k).filter(|v| *v > 0.0);
    let brim = some("brim_width").is_some() && first(all, "brim_type") != Some("no_brim");
    Usual {
        tune: Tune {
            scale: None,
            turn: None,
            more: Default::default(),
            filament: first(all, "filament_settings_id").map(Into::into),
            nozzle: heat,
            bed: whole("bed_temperature"),
            // Without "auto" they appear only where they were painted. If it is not given, it is on.
            supports: Some(on("support_material") && first(all, "support_material_auto") != Some("0")),
            brim: Some(if brim { "outer_only" } else { "no_brim" }.into()),
            infill: whole("fill_density"),
            walls: whole("perimeters"),
            layer: number(all, "layer_height"),
        },
        plate: None,
        material: first(all, "filament_type").map(Into::into),
        nozzle: [heat.unwrap_or(170).min(170), heat.unwrap_or(300).clamp(300, MAX_NOZZLE)],
        layer: [some("min_layer_height").unwrap_or(0.07), some("max_layer_height").unwrap_or((size * 75.0).round() / 100.0)],
        brims: &["outer_only", "no_brim"],
    }
}

/// Changes the settings. Returns the names of those that a single object must not overrule.
pub fn tune(t: &Tune, all: &mut Value) -> Vec<&'static str> {
    let mut set = Vec::new();
    {
        let mut one = |k: &'static str, v: &str| { put(all, k, v); set.push(k); };
        if let Some(on) = t.supports {
            one("support_material", if on { "1" } else { "0" });
            if on {
                one("support_material_auto", "1");
            }
        }
        if let Some(i) = t.infill {
            one("fill_density", &format!("{i}%"));
            if i == 100 {
                // Other patterns cannot fill everything.
                one("fill_pattern", "rectilinear");
            }
        }
        if let Some(w) = t.walls {
            one("perimeters", &w.to_string());
        }
        if let Some(l) = t.layer {
            one("layer_height", &l.to_string());
        }
    }
    if let Some(b) = &t.brim {
        put(all, "brim_type", b);
        if b != "no_brim" && number(all, "brim_width").is_none_or(|w| w <= 0.0) {
            put(all, "brim_width", "5");
        }
        set.extend(["brim_type", "brim_width"]);
    }
    let mut warm = |k: &str, to: u32, most: u32| {
        // A first layer that is warmer or cooler stays so by as much.
        let start = format!("first_layer_{k}");
        let more = number(all, &start).zip(number(all, k)).filter(|(a, b)| *a > 0.0 && *b > 0.0).map_or(0.0, |(a, b)| a - b);
        put(all, &start, &(to as f64 + more).round().clamp(0.0, most as f64).to_string());
        put(all, k, &to.to_string());
    };
    if let Some(n) = t.nozzle {
        warm("temperature", n, MAX_NOZZLE);
    }
    if let Some(b) = t.bed {
        warm("bed_temperature", b, MAX_BED);
    }
    for (k, v) in &t.more {
        if let Some((_, k)) = crate::options::row(crate::slicer::Make::Prusa, k) {
            put(all, k, v);
            set.push(k);
        }
    }
    set
}

/// A copy of a project with these settings and no others.
pub fn rewrite(from: &Path, to: &Path, all: &Value, without: impl Fn(&str) -> String) -> Result<(), String> {
    let there = std::cell::Cell::new(false);
    copy(from, to, |name, text| {
        there.set(there.get() || name == PART);
        Ok(Some(if name == PART { lines(all, "; ") } else { without(text) }))
    })?;
    if there.get() {
        return Ok(());
    }
    let e = |x: &dyn std::fmt::Display| format!("The settings in this file cannot be changed: {x}");
    let f = fs::File::options().read(true).write(true).open(to).map_err(|x| e(&x))?;
    let mut z = zip::ZipWriter::new_append(f).map_err(|x| e(&x))?;
    z.start_file(PART, zip::write::SimpleFileOptions::default()).map_err(|x| e(&x))?;
    z.write_all(lines(all, "; ").as_bytes()).map_err(|x| e(&x))?;
    z.finish().map_err(|x| e(&x))?;
    Ok(())
}

/// The middle of the bed in mm. Its shape is given as corners, such as `0x0,250x0,250x210,0x210`.
pub fn middle(all: &Value) -> Option<[f64; 2]> {
    let corners: Vec<(f64, f64)> = all["bed_shape"].as_str()?.split(',').filter_map(|c| c.split_once('x')).filter_map(|(x, y)| Some((x.trim().parse().ok()?, y.trim().parse().ok()?))).collect();
    let half = |of: fn(&(f64, f64)) -> f64| corners.iter().map(of).reduce(f64::min).zip(corners.iter().map(of).reduce(f64::max)).map(|(a, b)| (a + b) / 2.0);
    Some([half(|c| c.0)?, half(|c| c.1)?])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn conditions() {
        let p = json!({"name": "A", "printer_model": "MK4S", "printer_notes": "Do not remove.\\nPRINTER_VENDOR_PRUSA3D\\nPRINTER_MODEL_MK4S\\n", "nozzle_diameter": "0.4,0.6", "nozzle_high_flow": "0", "single_extruder_multi_material": "1"});
        for (rule, is) in [
            ("printer_notes=~/.*MK4S.*/ and nozzle_diameter[0]==0.4", true),
            ("printer_model=~/(MK4|MK4IS)/", false),
            ("printer_model=~/(MK4|MK4S)/ and ! nozzle_high_flow[0]", true),
            ("printer_model!~/MK3.*/ and !single_extruder_multi_material", false),
            ("(printer_model==\"MK4S\") and (nozzle_diameter[0]==\"0.6\" or nozzle_diameter[1]==\"0.6\")", true),
            ("nozzle_diameter[0]>=0.4 and nozzle_diameter[0]!=0.8 and num_extruders==2", true),
            ("not (nozzle_diameter[0]<0.4)", true),
            ("unknown_thing", false),
        ] {
            assert_eq!(holds(rule, &p), Some(is), "{rule}");
        }
        for bad in ["", "printer_model==", "(1", "printer_model=~/(/", "1 2"] {
            assert_eq!(holds(bad, &p), None, "{bad}");
        }
        assert_eq!(holds(&"(".repeat(100_000), &p), None);
        assert_eq!(holds(&"!".repeat(100_000), &p), None);
    }

    #[test]
    fn builds_on_others() {
        let f = Files {
            notes: "[presets]\nprinter = One\n".into(),
            vendors: vec!["[filament:*base*]\ntemperature = 200\nbed_temperature = 50\n[filament:*hot*]\ntemperature = 250\n[filament:B]\ninherits = *base*; *hot*\nbed_temperature = 60\n[filament:Loop]\ninherits = Loop2\n[filament:Loop2]\ninherits = Loop\n[filament:New]\nrenamed_from = \"Old\"\ntemperature = 1".into()],
            own: vec![("filament", "Mine".into(), "# generated\ninherits = B\nbed_temperature = 70\n".into())],
        };
        let b = Book::new(&f);
        assert_eq!((b.get("filament", "Mine", "temperature", 0), b.get("filament", "Mine", "bed_temperature", 0)), (Some("250"), Some("70")));
        let m = b.whole("filament", "Mine").unwrap();
        assert_eq!((m["temperature"].as_str(), m["bed_temperature"].as_str(), m["filament_settings_id"].as_str()), (Some("250"), Some("70"), Some("Mine")));
        assert_eq!(b.get("filament", "Loop", "temperature", 0), None);
        assert_eq!(b.whole("filament", "Old").unwrap()["name"], "New");
        assert_eq!(b.usable("filament").first(), Some(&("Mine", true)));
    }
}
