//! Cura works in another way than the other slicers. Its engine cannot work out its own settings: the window
//! does that, with formulas that refer to each other, for the printer and for each of its nozzles. So the app
//! does the same. It reads what is chosen in Cura as a pile of layers for each nozzle: the user's changes, the
//! profile, the material, the nozzle and the printer, each with a few values. The first layer with a value
//! counts. The engine then gets the finished values.
use crate::formula::{self, Expr, Wrong, V};
use crate::slicer::{key, Filament, Make, Profile, Slicer, Tune, Usual, MAX_BED, MAX_NOZZLE};
use serde_json::{json, Map, Value};
use std::cell::{Cell, OnceCell, RefCell};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::rc::Rc;
use std::sync::{Arc, LazyLock, Mutex};

/// The layers of a pile from the top. The printer's own definition lies under them.
const LAYERS: usize = 7;
const USER: usize = 0;
const CHANGES: usize = 1;
const INTENT: usize = 2;
const QUALITY: usize = 3;
const MATERIAL: usize = 4;
const VARIANT: usize = 5;
/// What belongs to this one printer, such as its start code.
const HOUSE: usize = 6;

/// A file as Cura writes it: sections with lines, where a text can go on in lines that begin with a tab.
type Parts = HashMap<String, Vec<(String, String)>>;

fn parts(t: &str) -> Parts {
    use regex::Regex;
    static HEAD: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^\[(\w+)\]\n").expect("is one"));
    static LINE: LazyLock<Regex> = LazyLock::new(|| Regex::new(r"(?m)^([^=\n\t !<>\[]+)[ \t]*=[ \t]*[^=]").expect("is one"));
    let t = t.replace("\r\n", "\n");
    let heads: Vec<_> = HEAD.captures_iter(&t).filter_map(|c| Some((c.get(0)?, c.get(1)?.as_str()))).collect();
    let mut all = Parts::new();
    for (i, (head, name)) in heads.iter().enumerate() {
        let end = heads.get(i + 1).map_or(t.len(), |n| n.0.start());
        let body = t[head.end()..end].trim_end();
        let keys: Vec<_> = LINE.captures_iter(body).filter_map(|c| c.get(1)).collect();
        let lines = keys.iter().enumerate().filter_map(|(i, k)| {
            let end = keys.get(i + 1).map_or(body.len(), |n| n.start());
            let v = body[k.end()..end].trim_start_matches([' ', '\t']).strip_prefix('=')?.trim_start_matches([' ', '\t']).trim_end();
            Some((k.as_str().to_string(), v.replace("\n\t", "\n")))
        });
        all.insert(name.to_string(), lines.collect());
    }
    all
}

fn at<'a>(p: &'a Parts, part: &str, key: &str) -> Option<&'a str> {
    p.get(part)?.iter().rev().find(|x| x.0 == key).map(|x| x.1.as_str())
}

/// In file names everything but letters, numbers and a few signs is written as in an address.
fn plain(name: &str) -> String {
    let (b, mut out, mut i) = (name.as_bytes(), Vec::new(), 0);
    while i < b.len() {
        let hex = (b[i] == b'%').then(|| u8::from_str_radix(name.get(i + 1..i + 3)?, 16).ok()).flatten();
        out.push(match (hex, b[i]) { (Some(x), _) => { i += 2; x } (_, b'+') => b' ', (_, x) => x });
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

/// Files of 10 MB are far more than any that Cura has.
fn read(p: &Path) -> Option<String> {
    let small = fs::metadata(p).ok()?.len() <= 10 << 20;
    small.then(|| fs::read(p).ok()).flatten().map(|b| String::from_utf8_lossy(&b).into_owned())
}

const PROFILE: &str = ".inst.cfg";
const FILAMENT: &str = ".xml.fdm_material";

/// Everything that Cura has, by name: the user's own folder first, then what came with the program.
pub struct Files { own: PathBuf, house: PathBuf, all: HashMap<String, PathBuf>, defs: RefCell<HashMap<String, Option<Rc<Definition>>>>, listed: OnceCell<HashMap<String, String>>, held: HashMap<PathBuf, String>, shelves: OnceCell<[Arc<Shelf>; 2]> }

impl Files {
    pub fn new(own: &Path, house: &Path) -> Files {
        fn walk(dir: &Path, all: &mut HashMap<String, PathBuf>, depth: usize) {
            for x in fs::read_dir(dir).into_iter().flatten().flatten() {
                let p = x.path();
                if x.file_type().is_ok_and(|t| t.is_dir()) {
                    if depth < 5 {
                        walk(&p, all, depth + 1);
                    }
                } else if let Some(n) = p.file_name().and_then(|n| n.to_str()).and_then(|n| n.strip_suffix(PROFILE).or(n.strip_suffix(FILAMENT))) {
                    all.entry(plain(n)).or_insert(p);
                }
            }
        }
        let mut all = HashMap::new();
        for d in ["user", "quality_changes", "definition_changes", "quality", "intent", "variants", "materials"] {
            walk(&own.join(d), &mut all, 0);
        }
        for d in ["quality", "intent", "variants", "materials"] {
            walk(&house.join(d), &mut all, 0);
        }
        Files { own: own.into(), house: house.into(), all, defs: RefCell::default(), listed: OnceCell::new(), held: HashMap::new(), shelves: OnceCell::new() }
    }

    /// The text of one of the files, or of what a project brings along.
    fn text(&self, p: &Path) -> Option<String> {
        self.held.get(p).cloned().or_else(|| read(p))
    }

    /// Adds what a project brings along. It comes before the user's own, but not before what belongs to Cura.
    fn with(mut self, parts: &[(String, String)]) -> Files {
        for (name, text) in parts {
            let p = PathBuf::from("project:").join(name);
            if let Some(n) = name.strip_suffix(PROFILE).or(name.strip_suffix(FILAMENT)) {
                if !self.all.get(n).is_some_and(|is| is.starts_with(&self.house)) {
                    self.all.insert(n.into(), p.clone());
                }
            }
            self.held.insert(p, text.clone());
        }
        self
    }

    fn raw(&self, id: &str, depth: usize) -> Option<Value> {
        // Names are file names here; one with a path in it is not a name.
        if id.contains(['/', '\\', ':']) || depth > 20 {
            return None;
        }
        let places = [&self.own, &self.house].into_iter().flat_map(|d| ["definitions", "extruders"].map(|k| d.join(k))).flat_map(|d| ["json", "JSON"].map(|e| d.join(format!("{id}.def.{e}"))));
        let v: Value = places.into_iter().find_map(|p| serde_json::from_str(read(&p)?.trim_start_matches('\u{feff}')).ok())?;
        let Some(up) = v["inherits"].as_str() else { return Some(v) };
        let mut all = self.raw(up, depth + 1)?;
        merge(&mut all, v);
        Some(all)
    }

    /// A printer or a nozzle with everything that it takes over from others.
    fn definition(&self, id: &str) -> Option<Rc<Definition>> {
        if let Some(d) = self.defs.borrow().get(id) {
            return d.clone();
        }
        let d = self.raw(id, 0).map(|v| Rc::new(Definition::new(v)));
        self.defs.borrow_mut().insert(id.into(), d.clone());
        d
    }

    fn profile(&self, id: &str) -> Option<Parts> {
        let p = self.all.get(id).filter(|p| p.to_string_lossy().ends_with(PROFILE))?;
        Some(parts(&self.text(p)?))
    }

    /// The material's file for the name of a layer, such as `generic_pla_ultimaker_s5_aa_0.4`, and the rest of that.
    fn material<'a>(&self, id: &'a str) -> Option<(Material, &'a str)> {
        let ends = std::iter::once(id.len()).chain(id.rmatch_indices('_').map(|x| x.0));
        let (base, p) = ends.map(|n| &id[..n]).find_map(|b| Some((b, self.all.get(b).filter(|p| p.to_string_lossy().ends_with(FILAMENT))?)))?;
        Some((Material::read(&self.text(p)?)?, id[base.len()..].trim_start_matches('_')))
    }

    /// The values of a layer by its name.
    fn layer(&self, id: &str) -> Option<Map<String, Value>> {
        if id.starts_with("empty") {
            return Some(Map::new());
        }
        if let Some(mut p) = self.profile(id) {
            return Some(p.remove("values").unwrap_or_default().into_iter().map(|(k, v)| (k, json!(v))).collect());
        }
        let (m, rest) = self.material(id)?;
        m.values(self, rest)
    }
}

/// Puts the second over the first, part by part.
fn merge(a: &mut Value, b: Value) {
    match (a, b) {
        (Value::Object(a), Value::Object(b)) => for (k, v) in b {
            match a.get_mut(&k) { Some(x) => merge(x, v), None => { a.insert(k, v); } }
        },
        (a, b) => *a = b,
    }
}

/// One setting as the printer's definition has it. Formulas are kept as texts.
#[derive(Debug)]
struct Setting { kind: Rc<str>, value: Option<Rc<str>>, usual: V, each: bool, limit: Option<Rc<str>>, settle: Option<Rc<str>> }

pub struct Definition { all: HashMap<Rc<str>, Setting>, about: Value, name: String }

impl Definition {
    fn new(mut v: Value) -> Definition {
        fn gather(v: Value, into: &mut HashMap<Rc<str>, Map<String, Value>>) {
            let Value::Object(all) = v else { return };
            for (k, v) in all {
                let Value::Object(mut one) = v else { continue };
                let under = one.remove("children");
                into.insert(k.as_str().into(), one);
                gather(under.unwrap_or_default(), into);
            }
        }
        let mut all = HashMap::new();
        gather(v["settings"].take(), &mut all);
        if let Value::Object(over) = v["overrides"].take() {
            for (k, o) in over {
                if let (Some(s), Value::Object(o)) = (all.get_mut(k.as_str()), o) {
                    s.extend(o);
                }
            }
        }
        let text = |s: &Map<String, Value>, k: &str| s.get(k).map(|v| Rc::from(V::from_json(v).to_string()));
        // Groups of settings count as well: some start codes name one, and then Cura writes a zero.
        let all = all.into_iter().filter(|(_, s)| s.contains_key("type")).map(|(k, s)| (k, Setting {
            kind: text(&s, "type").unwrap_or_default(),
            value: text(&s, "value"),
            usual: s.get("default_value").map_or(V::Int(0), V::from_json),
            each: s.get("settable_per_extruder").is_none_or(|v| V::from_json(v).yes()),
            limit: text(&s, "limit_to_extruder"),
            settle: text(&s, "resolve"),
        })).collect();
        Definition { all, about: v["metadata"].take(), name: v["name"].as_str().unwrap_or("").into() }
    }
}

/// A material's file.
struct Node { tag: String, with: Vec<(String, String)>, text: String, under: Vec<Node> }

impl Node {
    fn is(&self, k: &str) -> Option<&str> {
        self.with.iter().find(|x| x.0 == k).map(|x| x.1.as_str())
    }
    fn all<'a>(&'a self, tag: &'a str) -> impl Iterator<Item = &'a Node> {
        self.under.iter().filter(move |n| n.tag == tag)
    }
    fn one(&self, tag: &str) -> Option<&Node> {
        self.under.iter().find(|n| n.tag == tag)
    }
}

struct Material(Node);

/// What a material's file calls its settings, and what they are in Cura.
const NAMES: [(&str, &str); 24] = [
    ("print temperature", "default_material_print_temperature"), ("heated bed temperature", "default_material_bed_temperature"), ("standby temperature", "material_standby_temperature"),
    ("processing temperature graph", "material_flow_temp_graph"), ("print cooling", "cool_fan_speed"), ("retraction amount", "retraction_amount"), ("retraction speed", "retraction_speed"),
    ("adhesion tendency", "material_adhesion_tendency"), ("surface energy", "material_surface_energy"), ("build volume temperature", "build_volume_temperature"),
    ("anti ooze retract position", "material_anti_ooze_retracted_position"), ("anti ooze retract speed", "material_anti_ooze_retraction_speed"),
    ("break preparation position", "material_break_preparation_retracted_position"), ("break preparation speed", "material_break_preparation_speed"), ("break preparation temperature", "material_break_preparation_temperature"),
    ("break position", "material_break_retracted_position"), ("break speed", "material_break_speed"), ("break temperature", "material_break_temperature"),
    ("flush purge speed", "material_flush_purge_speed"), ("flush purge length", "material_flush_purge_length"), ("end of filament purge speed", "material_end_of_filament_purge_speed"), ("end of filament purge length", "material_end_of_filament_purge_length"),
    ("maximum park duration", "material_maximum_park_duration"), ("no load move factor", "material_no_load_move_factor"),
];

impl Material {
    fn read(t: &str) -> Option<Material> {
        use quick_xml::events::Event;
        let mut r = quick_xml::Reader::from_str(t.trim_start_matches('\u{feff}'));
        let new = |e: &quick_xml::events::BytesStart| Node {
            tag: e.name().as_ref().to_string(),
            with: e.attributes().flatten().map(|a| (a.key.as_ref().to_string(), a.normalized_value(quick_xml::XmlVersion::Implicit1_0).unwrap_or_default().into_owned())).collect(),
            text: String::new(),
            under: Vec::new(),
        };
        let mut open = vec![Node { tag: String::new(), with: Vec::new(), text: String::new(), under: Vec::new() }];
        loop {
            match r.read_event().ok()? {
                Event::Start(e) if open.len() < 20 => open.push(new(&e)),
                Event::Start(_) => return None,
                Event::Empty(e) => open.last_mut()?.under.push(new(&e)),
                Event::End(_) => { let n = open.pop()?; open.last_mut()?.under.push(n); }
                // What comes after the first part inside is not the text of this one.
                Event::Text(e) => if let Some(n) = open.last_mut().filter(|n| n.under.is_empty()) { n.text += &e.xml_content(quick_xml::XmlVersion::Implicit1_0); },
                Event::GeneralRef(e) => if let Some(n) = open.last_mut().filter(|n| n.under.is_empty()) { n.text += &quick_xml::escape::unescape(&format!("&{};", &*e)).ok()?; },
                Event::CData(e) => if let Some(n) = open.last_mut() { n.text += &e; },
                Event::Eof => break,
                _ => {}
            }
        }
        // One that builds on another does not come with Cura, and is not made by it.
        let root = open.pop()?.under.into_iter().find(|n| n.tag == "fdmmaterial")?;
        root.one("inherits").is_none().then_some(Material(root))
    }

    fn about(&self, k: &str) -> Option<&str> {
        let m = self.0.one("metadata")?;
        let n = match k { "brand" | "material" | "color" | "label" => m.one("name")?.one(k), _ => m.one(k) }?;
        Some(n.text.as_str()).filter(|t| !t.is_empty())
    }

    fn property(&self, k: &str) -> Option<f64> {
        self.0.one("properties")?.one(k)?.text.trim().parse().ok()
    }

    fn name(&self) -> String {
        match (self.about("label"), self.about("material"), self.about("color")) {
            (Some(l), _, _) => l.into(),
            (_, Some(m), Some("Generic")) => m.into(),
            (_, Some(m), c) => format!("{} {m}", c.unwrap_or("None")),
            _ => "Unknown Material".into(),
        }
    }

    fn card(&self, id: &str) -> Value {
        let text = |k: &str, or: &str| json!(self.about(k).unwrap_or(or));
        let property = |k: &str| self.0.one("properties").and_then(|p| p.one(k)).map_or(json!(0), |n| json!(n.text));
        json!({"id": id, "name": self.name(), "guid": text("GUID", ""), "type": text("material", "Unknown Type"), "brand": text("brand", "Unknown Brand"), "density": property("density"), "weight": property("weight"), "diameter": property("diameter")})
    }

    fn settings(n: &Node, into: &mut Map<String, Value>) {
        for s in n.all("setting") {
            let Some((name, k)) = NAMES.iter().find(|x| Some(x.0) == s.is("key")) else { continue };
            let v = if name.ends_with("graph") {
                let points = s.all("point").filter_map(|p| { let n = |k| Some(V::Float(p.is(k)?.trim().parse().ok()?)); Some(V::List(vec![n("flow")?, n("temperature")?].into())) });
                V::List(points.collect::<Vec<_>>().into()).to_string()
            } else { s.text.clone() };
            into.insert(k.to_string(), json!(v));
        }
        for s in n.all("cura:setting") {
            let Some(k) = s.is("key") else { continue };
            into.insert(k.into(), match s.text.to_lowercase().as_str() { "yes" => json!(true), "no" => json!(false), _ => json!(s.text) });
        }
    }

    /// The printers that a part of the file is for, as Cura names them.
    fn printers(f: &Files, part: &Node) -> Vec<String> {
        part.all("machine_identifier").filter_map(|i| {
            let name = i.is("product")?;
            let listed = f.listed.get_or_init(|| listed(&f.house)).get(name).cloned();
            listed.into_iter().chain(ids(name)).find(|id| [&f.own, &f.house].iter().any(|d| d.join("definitions").join(format!("{id}.def.json")).is_file()))
        }).collect()
    }

    /// Everything that it says for a printer and nozzle; `rest` is their name.
    fn values(&self, f: &Files, rest: &str) -> Option<Map<String, Value>> {
        let mut all = Map::new();
        for (from, to) in [("GUID", "material_guid"), ("material", "material_type"), ("brand", "material_brand")] {
            let missing = match from { "material" => Some("Unknown Type"), "brand" => Some("Unknown Brand"), _ => None };
            all.extend(self.about(from).or(missing).map(|v| (to.to_string(), json!(v))));
        }
        all.extend(self.0.one("properties").and_then(|p| p.one("diameter")).map(|d| ("material_diameter".to_string(), json!(d.text))));
        let s = self.0.one("settings");
        s.iter().for_each(|s| Material::settings(s, &mut all));
        if rest.is_empty() {
            return Some(all);
        }
        let (m, hotend) = self.part(f, rest)?;
        Material::settings(m, &mut all);
        hotend.iter().for_each(|h| Material::settings(h, &mut all));
        Some(all)
    }

    /// What it says about a printer, and about one of its nozzles if `rest` names that too.
    fn part(&self, f: &Files, rest: &str) -> Option<(&Node, Option<&Node>)> {
        for m in self.0.one("settings")?.all("machine") {
            for id in Material::printers(f, m) {
                let Some(nozzle) = rest.strip_prefix(&id).filter(|n| n.is_empty() || n.starts_with('_')) else { continue };
                let hotend = m.all("hotend").find(|h| h.is("id").is_some_and(|i| i.replace(' ', "_") == nozzle.trim_start_matches('_')));
                if nozzle.is_empty() || hotend.is_some() {
                    return Some((m, hotend.filter(|_| !nozzle.is_empty())));
                }
            }
        }
        None
    }

    /// The name of the layer that fits best to a printer and its nozzle, and whether the maker says that they can use it.
    fn best(&self, f: &Files, base: &str, printer: &str, nozzle: &str) -> Option<(String, bool)> {
        let s = self.0.one("settings");
        let says = |n: &Node| n.all("setting").find(|x| x.is("key") == Some("hardware compatible")).map(|x| ["yes", "unknown"].contains(&x.text.as_str()));
        let common = s.and_then(says);
        for rest in [format!("{printer}_{}", nozzle.replace(' ', "_")), printer.to_string()] {
            if let Some((m, hotend)) = self.part(f, &rest) {
                return Some((format!("{base}_{rest}"), hotend.and_then(says).or_else(|| says(m)).or(common).unwrap_or(true)));
            }
        }
        Some((base.to_string(), common.unwrap_or(true)))
    }
}

/// What a printer that a material's file names can be called in Cura.
fn ids(name: &str) -> Vec<String> {
    let low = name.to_lowercase();
    let mut words: Vec<String> = Vec::new();
    for w in low.split(' ').filter(|w| !w.is_empty()) {
        match words.last_mut().filter(|_| w.bytes().all(|b| b.is_ascii_digit())) { Some(l) => *l += w, None => words.push(w.into()) }
    }
    vec![low.replace(' ', "_"), low.replace(' ', ""), words.join("_"), name.replace(' ', ""), name.replace(' ', "_")]
}

/// Cura's own list of such names. A line with `#` stands for the numbers from 1 to 11.
fn listed(house: &Path) -> HashMap<String, String> {
    let t = read(&house.join("texts").join("product_to_id.json")).unwrap_or_default();
    let all: String = t.lines().map(|l| if l.contains('#') { (1..12).map(|n| l.replace('#', &n.to_string()) + "\n").collect() } else { format!("{l}\n") }).collect();
    serde_json::from_str(&all).unwrap_or_default()
}

#[derive(Debug, Clone)]
enum Given { Formula(Rc<str>), Plain(V) }

/// Reads a value as it stands in a file, by the kind of the setting.
fn given(kind: &str, v: &Value) -> Given {
    let Some(t) = v.as_str() else { return Given::Plain(V::from_json(v)) };
    if t.trim_start().starts_with('=') {
        return Given::Formula(t.trim_start()[1..].into());
    }
    let text = || V::Text(t.into());
    Given::Plain(match kind {
        "int" | "extruder" | "optional_extruder" => V::literal(t).map_or(V::Int(0), |v| v.unwrap_or_else(|_| text())),
        "bool" | "polygon" | "polygons" => V::literal(t).and_then(Result::ok).unwrap_or_else(text),
        "float" => {
            // People write "02" and "0,2".
            let t = t.trim().replace(',', ".");
            let zeros = t.bytes().take_while(|b| *b == b'0').count();
            let t = if t[zeros..].starts_with(|c: char| c.is_ascii_digit()) { &t[zeros..] } else { &t };
            V::literal(t).and_then(Result::ok).unwrap_or(V::Int(0))
        }
        _ => text(),
    })
}

/// The layers of the printer or of one of its nozzles.
struct Pile { on: bool, place: String, layers: Vec<HashMap<Rc<str>, Given>>, ground: Rc<Definition> }

/// Which nozzle a value is asked for from, and from which layer on. Cura hands this from formula to formula.
struct Way { root: usize, place: RefCell<Option<String>>, from: usize }

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
enum What { Value, Each, Limit }

type Ask = (usize, Rc<str>, What, Option<(usize, String, usize)>);
/// Which settings a value depends on that are being settled between the nozzles, a bit for each.
type Bits = [u64; 8];

/// A printer with its nozzles, ready to tell the value of each setting. The first pile is the printer's.
pub struct Machine {
    piles: Vec<Pile>,
    settled: HashMap<Rc<str>, usize>,
    read: RefCell<HashMap<Rc<str>, Option<Rc<Expr>>>>,
    done: RefCell<HashMap<Ask, (V, Bits, Bits)>>,
    settling: Cell<Bits>,
    met: Cell<Bits>,
    depth: Cell<usize>,
    work: Cell<usize>,
    /// Something in a formula that the app does not know. Then no value can be relied on.
    strange: RefCell<Option<String>>,
}

/// Formulas refer to others, but not as deeply as this.
const MAX_DEPTH: usize = 150;
/// How many formulas may be worked out for a printer. A project that needs more than this was made to cause harm.
const MAX_WORK: usize = 2_000_000;

impl Machine {
    /// From the piles as `Profile` keeps them.
    fn new(f: &Files, piles: &Value) -> Result<Machine, String> {
        let mut all: Vec<Pile> = Vec::new();
        for p in piles.as_array().into_iter().flatten() {
            let id = p["definition"].as_str().unwrap_or("");
            let ground = f.definition(id).ok_or_else(|| format!("The printer \"{id}\" of Cura cannot be read."))?;
            let main = all.first().map(|p| p.ground.clone());
            let layers = (0..LAYERS).map(|i| p["layers"][i].as_object().into_iter().flatten().filter_map(|(k, v)| {
                let (k, s) = main.as_ref().and_then(|m| m.all.get_key_value(k.as_str())).or_else(|| ground.all.get_key_value(k.as_str()))?;
                Some((k.clone(), given(&s.kind, v)))
            }).collect()).collect();
            all.push(Pile { on: p["on"] != json!(false), place: p["place"].as_str().unwrap_or("").into(), layers, ground });
        }
        if all.len() > 65 {
            return Err("The settings in this project cannot be read.".into());
        }
        if all.len() < 2 {
            return Err("This printer of Cura has no nozzle.".into());
        }
        let mut names: Vec<_> = all[0].ground.all.iter().filter(|s| s.1.settle.is_some()).map(|s| s.0.clone()).collect();
        names.sort();
        let settled = names.into_iter().enumerate().map(|(i, k)| (k, i.min(511))).collect();
        Ok(Machine { piles: all, settled, read: RefCell::default(), done: RefCell::default(), settling: Cell::default(), met: Cell::default(), depth: Cell::new(0), work: Cell::new(0), strange: RefCell::default() })
    }

    /// What one holds, without working out a formula.
    fn raw(&self, pile: usize, k: &str, what: What, from: usize) -> Option<Given> {
        let p = &self.piles[pile];
        if what == What::Value {
            if let Some(v) = p.layers[from.min(LAYERS)..].iter().find_map(|l| l.get(k)) {
                return Some(v.clone());
            }
        }
        let own = p.ground.all.get(k).and_then(|s| Some(match what {
            What::Value => s.value.clone().map_or_else(|| Given::Plain(s.usual.clone()), Given::Formula),
            What::Each => Given::Plain(V::Is(s.each)),
            What::Limit => s.limit.clone().map_or_else(|| Given::Plain(V::Int(-1)), Given::Formula),
        })).filter(|g| !matches!(g, Given::Plain(V::None)));
        own.or_else(|| (pile > 0).then(|| self.raw(0, k, what, from)).flatten())
    }

    fn formula(&self, f: &Rc<str>, pile: usize, way: Option<&Way>) -> V {
        // After the first one that cannot be worked out nothing counts any more. Without this, two that name each other would take forever.
        if self.strange.borrow().is_some() {
            return V::Int(0);
        }
        self.work.set(self.work.get() + 1);
        let known = self.read.borrow().get(f).cloned();
        let e = known.unwrap_or_else(|| {
            let e = formula::read(f).map(Rc::new);
            self.read.borrow_mut().insert(f.clone(), e.clone());
            e
        });
        let fail = |why: &str| { self.strange.borrow_mut().get_or_insert_with(|| why.to_string()); V::Int(0) };
        let Some(e) = e else { return fail(f) };
        if self.depth.get() > MAX_DEPTH || self.work.get() > MAX_WORK {
            return fail(f);
        }
        self.depth.set(self.depth.get() + 1);
        let v = formula::work(&e, &View { m: self, root: way.map_or(pile, |w| w.root), way });
        self.depth.set(self.depth.get() - 1);
        match v {
            Ok(v) => v,
            Err(Wrong::Error) => V::Int(0),
            Err(Wrong::Strange(x)) => fail(&x),
        }
    }

    fn worked(&self, g: Option<Given>, pile: usize, way: Option<&Way>) -> V {
        match g { None => V::None, Some(Given::Plain(v)) => v, Some(Given::Formula(f)) => self.formula(&f, pile, way) }
    }

    fn base(&self, pile: usize, k: &str, what: What, way: Option<&Way>) -> V {
        self.worked(self.raw(pile, k, what, way.map_or(0, |w| w.from)), pile, way)
    }

    /// The nozzles that the printer has now.
    fn nozzles(&self) -> Vec<usize> {
        let n = self.get(0, "machine_extruder_count", What::Value, None).number().unwrap_or(1.0) as usize;
        (1..self.piles.len()).take(n).collect()
    }

    fn in_use(&self, way: Option<&Way>) -> Vec<usize> {
        let n = self.get(0, "machine_extruder_count", What::Value, way).number().unwrap_or(1.0);
        self.nozzles().into_iter().filter(|i| self.piles[*i].on && self.piles[*i].place.parse::<f64>().is_ok_and(|p| p < n)).collect()
    }

    /// The nozzle that is used where nothing else is said: the first one that is switched on.
    fn usual(&self) -> String {
        self.nozzles().into_iter().find(|i| self.piles[*i].on).map_or("0".into(), |i| self.piles[i].place.clone())
    }

    fn get(&self, pile: usize, k: &str, what: What, way: Option<&Way>) -> V {
        let Some((key, _)) = self.piles[0].ground.all.get_key_value(k).or_else(|| self.piles[pile].ground.all.get_key_value(k)) else { return V::None };
        let sign = match way { None => Some(None), Some(w) => w.place.borrow().clone().map(|p| Some((w.root, p, w.from))) };
        let ask: Option<Ask> = sign.map(|s| (pile, key.clone(), what, s));
        let now = self.settling.get();
        let and = |a: Bits, b: Bits| -> Bits { std::array::from_fn(|i| a[i] & b[i]) };
        let or = |a: Bits, b: Bits| -> Bits { std::array::from_fn(|i| a[i] | b[i]) };
        if let Some((v, met, then)) = ask.as_ref().and_then(|a| self.done.borrow().get(a).cloned()) {
            if and(now, met) == then {
                self.met.set(or(self.met.get(), met));
                return v;
            }
        }
        let before = self.met.replace([0; 8]);
        let v = if pile == 0 { self.of_printer(key, what, way) } else { self.of_nozzle(pile, key, what, way) };
        let met = self.met.get();
        if let Some(a) = ask {
            self.done.borrow_mut().insert(a, (v.clone(), met, and(now, met)));
        }
        self.met.set(or(before, met));
        v
    }

    fn of_nozzle(&self, pile: usize, k: &Rc<str>, what: What, way: Option<&Way>) -> V {
        if !self.base(pile, k, What::Each, way).yes() {
            return self.get(0, k, what, way);
        }
        let new = Way { root: pile, place: RefCell::new(None), from: 0 };
        let way = way.unwrap_or(&new);
        if way.place.borrow().is_none() {
            let to = self.base(pile, k, What::Limit, Some(way));
            *way.place.borrow_mut() = Some(to.to_string());
        }
        let to = way.place.borrow().clone().unwrap_or_default();
        if to != "-1" && to != "None" && to != self.piles[pile].place {
            let other = to.parse::<usize>().ok().and_then(|i| self.nozzles().get(i).copied());
            let v = other.map_or(V::None, |o| self.get(o, k, what, Some(way)));
            if !matches!(v, V::None) {
                return v;
            }
        }
        self.base(pile, k, what, Some(way))
    }

    fn of_printer(&self, k: &Rc<str>, what: What, way: Option<&Way>) -> V {
        let Some(s) = self.piles[0].ground.all.get(k) else { return V::None };
        if let (What::Value, Some(f), Some(i)) = (what, &s.settle, self.settled.get(k)) {
            let bit = |mut b: Bits| { b[i / 64] |= 1 << (i % 64); b };
            self.met.set(bit(self.met.get()));
            let now = self.settling.get();
            let busy = now[i / 64] >> (i % 64) & 1 == 1;
            if !busy && !self.piles[0].layers[..=CHANGES].iter().any(|l| l.contains_key(k)) {
                self.settling.set(bit(now));
                let v = self.formula(f, 0, way);
                self.settling.set(now);
                if !matches!(v, V::None) {
                    return v;
                }
            }
        }
        let to = self.base(0, k, What::Limit, way).to_string();
        if to != "-1" && s.each {
            if let Some(i) = self.piles.iter().skip(1).position(|p| p.place == to) {
                let v = self.get(i + 1, k, what, way);
                if !matches!(v, V::None) {
                    return v;
                }
            }
        }
        self.base(0, k, what, way)
    }

    /// The value of a setting for the printer as a whole, or for the nozzle in this pile.
    pub fn value(&self, pile: usize, k: &str) -> V {
        self.get(pile, k, What::Value, None)
    }

    /// The formulas cannot all be worked out.
    fn check(&self) -> Result<(), String> {
        match &*self.strange.borrow() {
            Some(x) => Err(format!("Cura's settings have a formula that the app does not know: {}", x.chars().take(100).collect::<String>())),
            None => Ok(()),
        }
    }
}

/// What a formula sees.
struct View<'a> { m: &'a Machine, root: usize, way: Option<&'a Way> }

impl View<'_> {
    /// The pile of a nozzle by its number. -1 is the usual one, but as a text it is the last one, because that is
    /// how Python counts.
    fn pile(&self, place: &V) -> Option<usize> {
        let all = self.m.nozzles();
        let at = match place {
            V::Text(t) => t.trim().parse::<i64>().ok().map(|n| if n < 0 { n + all.len() as i64 } else { n }),
            v => v.number().map(|n| if n == -1.0 { self.m.usual().parse().unwrap_or(0) } else { n as i64 }),
        };
        all.get(usize::try_from(at?).ok()?).copied()
    }

    /// A value of another nozzle. If there is no such nozzle, the first counts.
    fn of(&self, place: &V, k: &str, way: Option<&Way>) -> V {
        let Some(pile) = self.pile(place).or(self.m.nozzles().first().copied()) else { return V::None };
        let g = self.m.raw(pile, k, What::Value, way.map_or(0, |w| w.from));
        match self.m.worked(g, pile, way) { V::Text(t) => V::Text(t.to_lowercase().into()), v => v }
    }

    fn of_all(&self, k: &str, way: Option<&Way>) -> V {
        let m = self.m;
        let mut all: Vec<V> = m.in_use(way).into_iter().filter_map(|p| Some(m.worked(Some(m.raw(p, k, What::Value, way.map_or(0, |w| w.from))?), p, way))).collect();
        if all.is_empty() {
            all.push(m.get(0, k, What::Value, way));
        }
        V::List(all.into())
    }
}

impl formula::World for View<'_> {
    fn name(&self, k: &str) -> Option<V> {
        Some(self.m.get(self.root, k, What::Value, self.way)).filter(|v| !matches!(v, V::None))
    }

    fn call(&self, name: &str, with: &[V]) -> Option<Result<V, Wrong>> {
        let way = |root: usize, from: usize| Way { root, place: RefCell::new(None), from };
        // Inside of values without the user's changes, these leave them out as well.
        let skips = self.way.is_some_and(|w| w.from > 0);
        Some(Ok(match (name, with) {
            ("extruderValue", [at, V::Text(k)]) => if skips {
                let Some(p) = self.pile(at) else { return Some(Ok(V::None)) };
                self.of(at, k, Some(&way(p, 1)))
            } else { self.of(at, k, None) },
            ("extruderValues", [V::Text(k)]) => if skips { self.of_all(k, Some(&way(0, 1))) } else { self.of_all(k, None) },
            ("resolveOrValue", [V::Text(k)]) => if skips { self.m.get(0, k, What::Value, Some(&way(0, 1))) } else { self.m.get(0, k, What::Value, None) },
            ("defaultExtruderPosition", []) => V::Text(self.m.usual().into()),
            ("anyExtruderNrWithOrDefault", [V::Text(k)]) => {
                let yes = |p: &usize| match self.m.raw(*p, k, What::Value, 0) { Some(Given::Plain(v)) => v.yes(), g => g.is_some() };
                self.m.in_use(None).into_iter().find(yes).map_or(V::None, |p| V::Text(self.m.piles[p].place.as_str().into()))
            }
            ("anyExtruderWithMaterial", [V::Text(k)]) => {
                let has = |p: &usize| self.m.piles[*p].layers[MATERIAL].contains_key(&**k);
                V::Text(self.m.in_use(None).into_iter().find(has).map_or(self.m.usual(), |p| self.m.piles[p].place.clone()).into())
            }
            ("valueFromContainer", [V::Text(k), V::Int(from)]) => self.m.get(0, k, What::Value, Some(&way(0, *from as usize))),
            ("extruderValueFromContainer", [at, V::Text(k), V::Int(from)]) => {
                let Some(p) = self.pile(at) else { return Some(Ok(V::None)) };
                self.of(at, k, Some(&way(p, *from as usize)))
            }
            ("extruderValue" | "extruderValues" | "resolveOrValue" | "defaultExtruderPosition" | "anyExtruderNrWithOrDefault" | "anyExtruderWithMaterial" | "valueFromContainer" | "extruderValueFromContainer", _) => return Some(Err(Wrong::Error)),
            _ => return None,
        }))
    }
}

/// The piles of a printer that is set up in Cura, by its name there.
fn piles(f: &Files, id: &str) -> Option<Value> {
    let list = |dir: &str, end: &str| -> Vec<Parts> { fs::read_dir(f.own.join(dir)).into_iter().flatten().flatten().map(|x| x.path()).filter(|p| p.to_string_lossy().ends_with(end)).filter_map(|p| Some(parts(&read(&p)?))).collect() };
    heap(f, id, list("machine_instances", PRINTER), list("extruders", NOZZLE))
}

const PRINTER: &str = ".global.cfg";
const NOZZLE: &str = ".extruder.cfg";

fn heap(f: &Files, id: &str, printers: Vec<Parts>, nozzles: Vec<Parts>) -> Option<Value> {
    let printer = printers.into_iter().find(|p| at(p, "general", "id") == Some(id))?;
    let mut nozzles: Vec<Parts> = nozzles.into_iter().filter(|p| at(p, "metadata", "machine") == Some(id)).collect();
    nozzles.sort_by_key(|p| at(p, "metadata", "position").and_then(|v| v.parse::<u32>().ok()));
    std::iter::once(&printer).chain(&nozzles).map(|p| {
        let names: Vec<&str> = (0..=LAYERS).map(|i| at(p, "containers", &i.to_string()).unwrap_or("empty")).collect();
        pile(f, &names[..LAYERS], json!({"definition": names[LAYERS], "on": at(p, "metadata", "enabled") != Some("False"), "place": at(p, "metadata", "position").unwrap_or(""), "scripts": at(p, "metadata", "post_processing_scripts").filter(|t| !t.trim().is_empty())}))
    }).collect::<Option<Vec<_>>>().map(Value::from)
}

/// Fills a pile with the layers of these names. `p` tells the rest about it.
fn pile(f: &Files, names: &[impl AsRef<str>], mut p: Value) -> Option<Value> {
    let names: Vec<&str> = names.iter().map(AsRef::as_ref).collect();
    let title = |i: usize| f.profile(names[i]).and_then(|p| at(&p, "general", "name").map(str::to_string)).unwrap_or("empty".into());
    p["layers"] = json!(names.iter().map(|n| f.layer(n)).collect::<Option<Vec<_>>>()?);
    p["material"] = json!(f.material(names[MATERIAL]).map(|(m, rest)| m.card(names[MATERIAL][..names[MATERIAL].len() - rest.len()].trim_end_matches('_'))));
    (p["quality"], p["changes"], p["variant"]) = (json!(title(QUALITY)), json!(title(CHANGES)), json!(title(VARIANT)));
    p["names"] = json!(names);
    Some(p)
}

/// What `{names}` in the start code can stand for besides the settings.
fn words(piles: &Value, pile: usize, job: &str) -> Vec<(&'static str, V)> {
    let p = &piles[pile];
    if pile == 0 {
        let now = |f: &str| V::Text(chrono::Local::now().format(f).to_string().into());
        return vec![("quality_name", V::from_json(&p["quality"])), ("quality_changes_name", V::from_json(&p["changes"])), ("time", now("%H:%M:%S")), ("date", now("%d-%m-%Y")), ("day", now("%a")), ("jobname", V::Text(job.into()))];
    }
    let m = &p["material"];
    let or = |k: &str, v: V| m.get(k).map_or(v, V::from_json);
    let text = || V::Text("".into());
    vec![("material_guid", or("guid", text())), ("material_id", or("id", text())), ("material_type", or("type", text())), ("material_name", or("name", text())), ("material_brand", or("brand", text())), ("material_density", or("density", V::Int(0))), ("material_spool_weight", or("weight", V::Int(0))), ("material_spool_cost", V::Float(0.0))]
}

/// Whether the start code sets a temperature itself. Then the engine must not add a command for it.
fn sets(code: &str, names: &[&str]) -> bool {
    let code: String = code.lines().map(|l| l.split(';').next().unwrap_or("").to_string() + "\n").collect();
    code.split('{').skip(1).filter_map(|t| t.split_once('}')).any(|(t, _)| {
        let (k, place) = t.split_once(',').map_or((t, None), |(k, p)| (k, Some(p.trim())));
        names.contains(&k) && place.is_none_or(|p| !p.is_empty() && p.chars().all(|c| c.is_alphanumeric() || c == '_'))
    })
}

/// Everything that the engine has to know, the way Cura's window tells it.
fn finished(m: &Machine, piles: &Value, job: &str) -> Result<Value, String> {
    let main = &m.piles[0].ground;
    let mut all = Map::new();
    for (i, p) in m.piles.iter().enumerate() {
        let keys = main.all.keys().chain(p.ground.all.keys().filter(|k| !main.all.contains_key(*k)));
        let keys = keys.filter(|k| i == 0 || main.all.get(*k).is_some_and(|s| s.each) || p.ground.all.get(*k).is_some_and(|s| s.each));
        let mut one: Map<String, Value> = keys.map(|k| (k.to_string(), json!(m.value(i, k).to_string()))).collect();
        one.extend(words(piles, i, job).into_iter().map(|(k, v)| (k.to_string(), json!(v.to_string()))));
        for (new, k) in if i == 0 { &[("print_bed_temperature", "material_bed_temperature")][..] } else { &[("print_temperature", "material_print_temperature"), ("travel_speed", "speed_travel")][..] } {
            one.insert(new.to_string(), json!(m.value(i, k).to_string()));
        }
        if i == 0 {
            let start = m.value(0, "machine_start_gcode").to_string();
            let heat = ["material_print_temperature", "material_print_temperature_layer_0", "default_material_print_temperature", "material_initial_print_temperature", "material_final_print_temperature", "material_standby_temperature", "print_temperature"];
            for (k, names) in [("material_bed_temp_prepend", &["material_bed_temperature", "material_bed_temperature_layer_0"][..]), ("material_print_temp_prepend", &heat)] {
                if m.value(0, k).yes() {
                    one.insert(k.into(), json!(if sets(&start, names) { "False" } else { "True" }));
                }
            }
            one.insert("nozzle_offsetting_for_disallowed_areas".into(), json!(main.about.get("nozzle_offsetting_for_disallowed_areas").map_or(V::Is(true), V::from_json).to_string()));
            all.insert("global".into(), one.into());
        } else if m.nozzles().contains(&i) {
            all.insert(format!("extruder.{}", p.place), one.into());
        }
    }
    let limits = main.all.iter().filter(|s| s.1.limit.is_some()).filter_map(|(k, _)| {
        let to = m.get(0, k, What::Limit, None);
        let to = match &to { V::Text(t) => t.trim().parse().ok()?, v => v.number()? }.round_ties_even();
        (to >= 0.0).then(|| (k.to_string(), json!(format!("extruder.{to}"))))
    });
    all.insert("limit_to_extruder".into(), limits.collect::<Map<_, _>>().into());
    m.check()?;
    Ok(all.into())
}

/// Where Cura has its things on this computer.
struct Home { own: PathBuf, notes: PathBuf, engine: PathBuf, house: PathBuf }

fn engine(root: &Path) -> PathBuf {
    root.join(if cfg!(windows) { "CuraEngine.exe" } else { "CuraEngine" })
}

fn house(root: &Path) -> PathBuf {
    root.join("share").join("cura").join("resources")
}

/// Whether a program has everything beside it that the app needs. What is packed in one file shows that later.
pub fn is_whole(exe: &Path) -> bool {
    packed(exe) || exe.parent().is_some_and(|d| engine(d).is_file() && house(d).join("definitions").is_dir())
}

/// On Windows each version has a folder of its own, such as `UltiMaker Cura 5.14.1`. The newest comes first.
pub fn installed(roots: &[PathBuf]) -> Vec<PathBuf> {
    let dirs = roots.iter().flat_map(|r| fs::read_dir(r).into_iter().flatten().flatten());
    let mut all: Vec<_> = dirs.filter_map(|x| {
        let name = x.file_name().to_str()?.to_lowercase();
        (name.starts_with("ultimaker cura") || name.starts_with("cura")).then(|| (version(&name), x.path().join("UltiMaker-Cura.exe")))
    }).collect();
    all.sort_by(|a, b| b.cmp(a));
    all.into_iter().map(|x| x.1).collect()
}

fn packed(exe: &Path) -> bool {
    !cfg!(windows) && exe.extension().is_some_and(|x| x.eq_ignore_ascii_case("appimage"))
}

/// The version in a name such as `5.14` or `UltiMaker Cura 5.14.1`.
pub fn version(name: &str) -> Option<Vec<u32>> {
    let from = name.find(|c: char| c.is_ascii_digit())?;
    let n = name[from..].split(|c: char| !(c.is_ascii_digit() || c == '.')).next()?;
    let all: Vec<u32> = n.split('.').map_while(|p| p.parse().ok()).collect();
    (all.len() > 1).then_some(all)
}

impl Home {
    /// Each version of Cura has its own folder of settings. The newest one that the program understands counts.
    fn find(s: &Slicer) -> Result<Home, String> {
        let root = if packed(&s.exe) { unpacked(&s.exe)? } else { s.exe.parent().unwrap_or(&s.exe).to_path_buf() };
        let (engine, house) = (engine(&root), house(&root));
        if !engine.is_file() || !house.is_dir() {
            return Err("The engine of Cura was not found beside the program.".into());
        }
        let mut all: Vec<_> = fs::read_dir(&s.data).into_iter().flatten().flatten().filter_map(|x| Some((version(x.file_name().to_str()?)?, x.path()))).collect();
        all.sort();
        let of = |p: &Path| at(&parts(&read(p)?), "metadata", "setting_version")?.trim().parse::<u32>().ok();
        let program = first_profile(&house.join("variants"), 0).or_else(|| first_profile(&house.join("quality"), 0)).and_then(|p| of(&p));
        let found = all.into_iter().rev().filter_map(|(_, own)| {
            let notes = notes(&own)?;
            Some((of(&notes) == program, own, notes))
        }).collect::<Vec<_>>();
        if found.is_empty() {
            return Err(MISSING.into());
        }
        let (_, own, notes) = found.into_iter().find(|x| x.0).ok_or("The settings of Cura are from another version than the program. Open Cura once, so that it takes them over.")?;
        Ok(Home { own, notes, engine, house })
    }
}

const MISSING: &str = "Open Cura once and add your printer, so that its settings exist.";

fn first_profile(dir: &Path, depth: usize) -> Option<PathBuf> {
    let all: Vec<PathBuf> = fs::read_dir(dir).ok()?.flatten().map(|x| x.path()).collect();
    let direct = all.iter().find(|p| p.to_string_lossy().ends_with(PROFILE)).cloned();
    direct.or_else(|| all.iter().filter(|p| depth < 3 && p.is_dir()).find_map(|p| first_profile(p, depth + 1)))
}

/// What is chosen in Cura is noted in this file. On Linux it is not with the settings.
fn notes(own: &Path) -> Option<PathBuf> {
    const FILE: &str = "cura.cfg";
    let direct = own.join(FILE);
    if direct.is_file() {
        return Some(direct);
    }
    let (version, cura) = (own.file_name()?, own.parent()?);
    let up = cura.parent()?;
    let places = [std::env::var_os("XDG_CONFIG_HOME").map(PathBuf::from), up.parent().and_then(Path::parent).map(|h| h.join(".config")), up.parent().map(|h| h.join("config"))];
    places.into_iter().flatten().map(|p| p.join("cura").join(version).join(FILE)).find(|p| p.is_file())
}

/// Whether Cura was ever opened here.
pub fn used(data: &Path) -> bool {
    fs::read_dir(data).into_iter().flatten().flatten().any(|x| x.file_name().to_str().and_then(version).is_some() && notes(&x.path()).is_some())
}

/// An AppImage is one large file. The app takes out the engine and the settings that come with it, about
/// 100 MB, and keeps them in a folder for things that can be made again.
fn unpacked(exe: &Path) -> Result<PathBuf, String> {
    static ONE: Mutex<()> = Mutex::new(());
    let _one = ONE.lock().unwrap_or_else(|p| p.into_inner());
    let m = fs::metadata(exe).map_err(|x| format!("Cura cannot be read: {x}"))?;
    let stamp = m.modified().ok().and_then(|t| t.duration_since(std::time::UNIX_EPOCH).ok()).map_or(0, |t| t.as_secs());
    let cache = std::env::var_os("XDG_CACHE_HOME").map(PathBuf::from).or_else(|| Some(PathBuf::from(std::env::var_os("HOME")?).join(".cache"))).ok_or("There is no folder for the engine of Cura.")?.join("printer-buddy");
    let name = format!("cura-{}-{stamp}", m.len());
    let to = cache.join(&name);
    if engine(&to).is_file() && house(&to).is_dir() {
        return Ok(to);
    }
    let (fail, part) = (|x: std::io::Error| format!("The engine of Cura cannot be taken out of its file: {x}"), cache.join("unpacking"));
    let _ = fs::remove_dir_all(&part);
    fs::create_dir_all(&part).map_err(fail)?;
    // That folder is the app's own. Engines of former versions are not needed any more.
    for x in fs::read_dir(&cache).into_iter().flatten().flatten().filter(|x| x.file_name().to_str().is_some_and(|n| n.starts_with("cura-"))) {
        let _ = fs::remove_dir_all(x.path());
    }
    let take = |what: &str| crate::slicer::program(exe).args(["--appimage-extract", what]).current_dir(&part).stdin(std::process::Stdio::null()).output().map_err(fail);
    let root = part.join("squashfs-root");
    take("CuraEngine")?;
    for d in ["definitions", "extruders", "quality", "intent", "variants", "materials", "texts"] {
        take(&format!("share/cura/resources/{d}"))?;
    }
    if !engine(&root).is_file() || !house(&root).is_dir() {
        return Err("The engine of Cura cannot be taken out of its file. This needs Cura 5.14 or newer.".into());
    }
    // It names the libraries that it lacks one after another.
    for _ in 0..40 {
        let said = ready(&root).arg("help").output().map_err(fail)?;
        let said = String::from_utf8_lossy(&said.stderr).into_owned();
        let Some(lacks) = said.split_once("shared libraries: ").and_then(|x| x.1.split_once(": ")).map(|x| x.0.to_string()).or_else(|| said.split_once("(required by").and_then(|_| said.rsplit('/').find_map(|w| w.split_once(": version")).map(|w| w.0.to_string()))) else { break };
        let before = root.join(&lacks).exists();
        take(&format!("{}*", lacks.split(".so").next().unwrap_or(&lacks)))?;
        if before || !root.join(&lacks).exists() {
            break;
        }
    }
    fs::rename(&root, &to).map_err(fail)?;
    let _ = fs::remove_dir_all(&part);
    Ok(to)
}

/// The engine, ready for its orders. On Linux it has to be told where its libraries are, and it looks for the
/// system's loader in the folder that it is started in.
fn ready(root: &Path) -> Command {
    let mut c = crate::slicer::program(&engine(root));
    if !cfg!(windows) {
        c.env("LD_LIBRARY_PATH", root).current_dir("/");
    }
    c.stdin(std::process::Stdio::null());
    c
}

/// What the app has to know of each profile and material to find those that belong together.
#[derive(Debug, Default)]
struct Shelf { profiles: Vec<Note>, materials: Vec<Spool> }

#[derive(Debug, Clone, Default)]
struct Note { id: String, intent: bool, definition: String, variant: String, material: String, quality: String, global: bool, category: String }

#[derive(Debug, Clone)]
struct Spool { id: String, title: String, guid: String, kind: String, brand: String, wide: i64, density: Option<f64>, shown: bool }

impl Note {
    fn read(id: &str, t: &str) -> Option<Note> {
        let mut n = Note { id: id.into(), category: "default".into(), ..Note::default() };
        let mut kind = "";
        for (k, v) in t.lines().take_while(|l| l.trim() != "[values]").filter_map(|l| l.split_once('=')) {
            let v = v.trim();
            match k.trim() {
                "type" => kind = v,
                "definition" => n.definition = v.into(),
                "variant" => n.variant = v.into(),
                "material" => n.material = v.into(),
                "quality_type" => n.quality = v.into(),
                "intent_category" => n.category = v.into(),
                "global_quality" => n.global = v != "False",
                _ => {}
            }
        }
        n.intent = kind == "intent";
        (n.intent || kind == "quality").then_some(n)
    }
}

impl Shelf {
    fn read(f: &Files, wanted: impl Fn(&Path) -> bool) -> Shelf {
        let mut s = Shelf::default();
        for (id, p) in f.all.iter().filter(|x| wanted(x.1)) {
            if p.to_string_lossy().ends_with(PROFILE) {
                s.profiles.extend(f.text(p).and_then(|t| Note::read(id, &t)));
            } else if let Some(m) = f.text(p).and_then(|t| Material::read(&t)) {
                let text = |k: &str| m.about(k).unwrap_or("").to_string();
                let (name, brand) = (m.name(), text("brand"));
                // Those without a colour are only offered for a cloud printer, but profiles name them.
                let shown = !m.0.one("metadata").and_then(|d| d.one("abstract_color")).is_some_and(|a| a.text.eq_ignore_ascii_case("true"));
                let title = if name.to_lowercase().starts_with(&brand.to_lowercase()) { name } else { format!("{brand} {name}") };
                s.materials.push(Spool { id: id.clone(), title, guid: text("GUID"), kind: text("material"), brand, wide: m.property("diameter").unwrap_or(2.85).round_ties_even() as i64, density: m.property("density"), shown });
            }
        }
        s.profiles.sort_by(|a, b| a.id.cmp(&b.id));
        s.materials.sort_by(|a, b| (a.title.to_lowercase(), &a.id).cmp(&(b.title.to_lowercase(), &b.id)));
        s
    }
}

impl Files {
    /// The user's own things, and those of the program. There are thousands of those, so they are read only once.
    fn shelves(&self) -> &[Arc<Shelf>; 2] {
        static KEPT: LazyLock<Mutex<HashMap<PathBuf, Arc<Shelf>>>> = LazyLock::new(Mutex::default);
        self.shelves.get_or_init(|| {
            let mut kept = KEPT.lock().unwrap_or_else(|p| p.into_inner());
            let house = kept.entry(self.house.clone()).or_insert_with(|| Arc::new(Shelf::read(self, |p| p.starts_with(&self.house)))).clone();
            [Arc::new(Shelf::read(self, |p| !p.starts_with(&self.house))), house]
        })
    }

    fn profiles(&self) -> impl Iterator<Item = &Note> {
        self.shelves().iter().flat_map(|s| &s.profiles)
    }

    /// The user's own materials first. One that the user has changed stands for the one that came with Cura.
    fn materials(&self) -> impl Iterator<Item = &Spool> {
        let own: HashSet<&str> = self.shelves()[0].materials.iter().map(|m| m.id.as_str()).collect();
        self.shelves().iter().enumerate().flat_map(|(i, s)| s.materials.iter().map(move |m| (i, m))).filter(move |(i, m)| *i == 0 || !own.contains(m.id.as_str())).map(|x| x.1)
    }

    /// The names of all materials. Where two are called the same, more is added.
    fn titles(&self) -> Vec<(&Spool, String)> {
        let mut same: HashMap<(&str, i64), usize> = HashMap::new();
        self.materials().filter(|m| m.shown).for_each(|m| *same.entry((&m.title, m.wide)).or_default() += 1);
        self.materials().filter(|m| m.shown).map(|m| (m, if same[&(m.title.as_str(), m.wide)] > 1 { format!("{} ({})", m.title, m.id) } else { m.title.clone() })).collect()
    }
}

fn yes(d: &Definition, k: &str, usual: bool) -> bool {
    d.about.get(k).map_or(usual, |v| matches!(V::from_json(v).to_string().to_lowercase().as_str(), "true" | "yes" | "1"))
}

/// Where the profiles for a printer come from.
fn profiles_of<'a>(d: &'a Definition, id: &'a str) -> &'a str {
    if yes(d, "has_machine_quality", false) { d.about["quality_definition"].as_str().unwrap_or(id) } else { "fdmprinter" }
}

fn place<'a>(p: &'a Value, layer: usize) -> &'a str {
    p["names"][layer].as_str().unwrap_or("empty")
}

/// The profiles that Cura offers for the nozzle and material of a pile, by their kind.
fn offered<'a>(f: &'a Files, d: &Definition, id: &str, p: &Value) -> HashMap<&'a str, &'a Note> {
    let (from, variant) = (profiles_of(d, id), p["variant"].as_str().unwrap_or(""));
    let base = p["material"]["id"].as_str().unwrap_or("");
    let all: Vec<&Note> = f.profiles().filter(|n| !n.intent && n.definition == from && (!yes(d, "has_variants", false) || from == "fdmprinter" || n.variant == variant)).collect();
    let pick = |fits: &dyn Fn(&Note) -> bool| -> Vec<&Note> { all.iter().copied().filter(|n| fits(n)).collect() };
    let found = if !yes(d, "has_machine_quality", false) || !yes(d, "has_materials", true) { all.clone() } else {
        let me = f.materials().find(|m| m.id == base);
        let like = |same: &dyn Fn(&Spool, &Spool) -> bool| {
            let ids: HashSet<&str> = f.materials().filter(|m| me.is_some_and(|me| same(m, me))).map(|m| m.id.as_str()).collect();
            pick(&|n| ids.contains(n.material.as_str()))
        };
        // From the closest to the loosest.
        let mut found = pick(&|n| n.material == base);
        if found.is_empty() { found = like(&|a, b| a.kind == b.kind && a.brand == b.brand); }
        if found.is_empty() { found = like(&|a, b| a.kind == b.kind); }
        if found.is_empty() { found = like(&|a, b| a.guid == b.guid); }
        if found.is_empty() { found = pick(&|n| n.global); }
        found
    };
    // Some printers have several of one kind. The one that is chosen now then stays.
    let now = place(p, QUALITY);
    found.iter().chain(found.iter().filter(|n| n.id == now)).map(|n| (n.quality.as_str(), *n)).collect()
}

/// Puts another material into a nozzle, and changes the profiles as Cura does then.
fn change(f: &Files, piles: &Value, nozzle: usize, base: &str) -> Result<Value, String> {
    let lost = || format!("The material \"{base}\" of Cura cannot be found.");
    let mut all = piles.as_array().cloned().unwrap_or_default();
    let id = all[0]["definition"].as_str().unwrap_or("").to_string();
    let d = f.definition(&id).ok_or_else(lost)?;
    let (name, good) = f.material(base).and_then(|(m, _)| m.best(f, base, &id, all[nozzle]["variant"].as_str().unwrap_or(""))).ok_or_else(lost)?;
    let put = |p: &mut Value, layer: usize, name: &str| p["names"][layer] = json!(name);
    put(&mut all[nozzle], MATERIAL, &name);
    all[nozzle]["material"] = json!(f.material(base).map(|(m, _)| m.card(base)));
    let note = |name: &str| f.profiles().find(|n| n.id == name);
    let now = note(place(&all[0], QUALITY)).map_or("not_supported", |n| n.quality.as_str());
    let in_use: Vec<usize> = (1..all.len()).filter(|i| all[*i]["on"] != json!(false)).collect();
    let category = in_use.iter().filter_map(|i| note(place(&all[*i], INTENT))).map(|n| n.category.as_str()).find(|c| *c != "default").unwrap_or("default");
    let global = |from: &str| -> HashMap<&str, &Note> { f.profiles().filter(|n| !n.intent && n.global && n.definition == from).map(|n| (n.quality.as_str(), n)).collect() };
    let from = profiles_of(&d, &id);
    let globals = Some(global(from)).filter(|g| !g.is_empty()).unwrap_or_else(|| global("fdmprinter"));
    let each: Vec<HashMap<&str, &Note>> = all.iter().map(|p| if p["place"] == "" { HashMap::new() } else { offered(f, &d, &id, p) }).collect();
    let mut kinds: Vec<&str> = globals.keys().copied().filter(|k| good && in_use.iter().all(|i| each[*i].contains_key(k))).collect();
    kinds.sort_unstable();
    let prefers = d.about["preferred_quality_type"].as_str().unwrap_or("");
    let new = [now, prefers].into_iter().find(|k| kinds.contains(k)).or(kinds.first().copied());
    for (i, p) in all.iter_mut().enumerate() {
        let to = new.and_then(|k| if i == 0 { globals.get(k) } else { each[i].get(k) }).copied();
        if if i == 0 { new != Some(now) } else { to.is_some() || new.is_none() } {
            put(p, QUALITY, to.map_or("empty_quality", |n| n.id.as_str()));
        }
        // The user's own profile belongs to the kind of profile that it was made from.
        if new != Some(now) {
            put(p, CHANGES, "empty_quality_changes");
        }
        let variant = p["variant"].as_str().unwrap_or("");
        let intent = to.filter(|_| i > 0).and_then(|q| f.profiles().find(|n| n.intent && n.definition == from && n.variant == variant && n.material == q.material && n.quality == q.quality && n.category == category));
        put(p, INTENT, intent.map_or("empty_intent", |n| n.id.as_str()));
    }
    for (i, p) in all.iter_mut().enumerate() {
        let names: Vec<String> = (0..LAYERS).map(|i| place(p, i).to_string()).collect();
        *p = pile(f, &names, json!({"definition": p["definition"], "on": p["on"], "place": p["place"], "scripts": p["scripts"]})).ok_or_else(lost)?;
        // Temperatures that the user has set by hand were for the other material.
        if let Some(l) = p["layers"][USER].as_object_mut().filter(|_| i == 0 || i == nozzle) {
            l.retain(|k, _| !k.starts_with("material_") && !k.starts_with("default_material_"));
        }
    }
    Ok(all.into())
}

impl Machine {
    /// The pile of the nozzle that prints where nothing else is said.
    fn main(&self) -> usize {
        let place = self.usual();
        self.piles.iter().skip(1).position(|p| p.place == place).map_or(1, |i| i + 1)
    }

    fn each(&self, k: &str) -> bool {
        self.base(self.main(), k, What::Each, None).yes()
    }

    /// The value that counts for the print: the nozzle's, or else the printer's.
    fn now(&self, k: &str) -> V {
        self.value(if self.each(k) { self.main() } else { 0 }, k)
    }

    fn number(&self, k: &str) -> Option<f64> {
        self.now(k).number().filter(|v| v.is_finite())
    }

    fn kind(&self, k: &str) -> Option<&str> {
        self.piles.iter().find_map(|p| p.ground.all.get(k)).map(|s| &*s.kind)
    }
}

/// A printer that is set up in Cura: its name, and the definition that it has.
fn printers(f: &Files) -> Vec<(String, String)> {
    let all = fs::read_dir(f.own.join("machine_instances")).into_iter().flatten().flatten().map(|x| x.path()).filter(|p| p.to_string_lossy().ends_with(".global.cfg"));
    let mut all: Vec<_> = all.filter_map(|p| {
        let p = parts(&read(&p)?);
        let off = ["hidden", "is_abstract_machine"].iter().any(|k| at(&p, "metadata", k) == Some("True"));
        Some((at(&p, "general", "id")?.to_string(), at(&p, "containers", &LAYERS.to_string())?.to_string())).filter(|_| !off)
    }).collect();
    all.sort();
    all
}

/// Names are written in many ways, such as "Ender-3 V2" and "Ender 3 V2".
fn bare(name: &str) -> String {
    name.chars().filter(|c| c.is_alphanumeric()).flat_map(char::to_lowercase).collect()
}

fn shelf_of(s: &Slicer) -> Result<(Home, Files), String> {
    let h = Home::find(s)?;
    let f = Files::new(&h.own, &h.house);
    Ok((h, f))
}

/// What is chosen in Cura now, for a printer of `models` if there are any. Tells as well whether it is for one of them.
pub fn choose(s: &Slicer, models: &[String], machine: Option<&str>) -> Result<(Profile, bool), String> {
    let (h, f) = shelf_of(s)?;
    let all = printers(&f);
    let notes = parts(&read(&h.notes).unwrap_or_default());
    let active = at(&notes, "cura", "active_machine").and_then(|n| all.iter().find(|p| p.0 == n));
    let ours = |(id, definition): &&(String, String)| {
        let d = f.definition(definition);
        let names = [Some(id.clone()), d.as_ref().map(|d| d.name.clone()), d.as_ref().and_then(|d| d.all.get("machine_name")).map(|s| s.usual.to_string())].map(|n| bare(&n.unwrap_or_default()));
        models.iter().map(|m| bare(m)).any(|m| !m.is_empty() && names.iter().any(|n| n.ends_with(&m)))
    };
    let (id, sure) = match machine {
        Some(n) => (all.iter().find(|p| p.0 == n).ok_or_else(|| format!("The printer \"{n}\" of Cura cannot be found."))?, true),
        None => match active.filter(|p| models.is_empty() || ours(p)).or_else(|| all.iter().filter(|_| !models.is_empty()).find(ours)) {
            Some(p) => (p, true),
            None => (active.or(all.first()).ok_or(MISSING)?, false),
        },
    };
    let piles = piles(&f, &id.0).ok_or_else(|| format!("The settings of \"{}\" in Cura cannot be read. Close Cura, so that it saves them.", id.0))?;
    profile(&f, &id.0, piles).map(|p| (p, sure))
}

pub fn machines(s: &Slicer) -> Vec<String> {
    shelf_of(s).map(|(_, f)| printers(&f).into_iter().map(|p| p.0).collect()).unwrap_or_default()
}

/// Puts everything about a printer in the shape that the rest of the app knows. The names of settings that
/// the app looks at there are those of Orca Slicer.
fn profile(f: &Files, id: &str, piles: Value) -> Result<Profile, String> {
    let m = Machine::new(f, &piles)?;
    let main = &piles[m.main()];
    let size = |k: &str| m.number(k).unwrap_or(0.0);
    let (w, d) = (size("machine_width"), size("machine_depth"));
    let middle = if m.value(0, "machine_center_is_zero").yes() { [0.0, 0.0] } else { [w / 2.0, d / 2.0] };
    let corners: Vec<[f64; 2]> = if m.value(0, "machine_shape").to_string() == "elliptic" {
        (0..36).map(|i| (f64::from(i) * 10.0).to_radians().sin_cos()).map(|(s, c)| [c, s]).collect()
    } else { vec![[-1.0, -1.0], [1.0, -1.0], [1.0, 1.0], [-1.0, 1.0]] };
    let corners: Vec<String> = corners.iter().map(|[x, y]| format!("{}x{}", tidy(middle[0] + x * w / 2.0), tidy(middle[1] + y * d / 2.0))).collect();
    // The engine writes this name into the sliced files.
    let model = Some(m.value(0, "machine_name").to_string()).filter(|n| !n.is_empty() && n != "Unknown").unwrap_or_else(|| m.piles[0].ground.name.clone());
    let base = main["material"]["id"].as_str().unwrap_or("");
    let material = f.titles().into_iter().find(|t| t.0.id == base).map(|t| t.1).or_else(|| f.materials().find(|m| m.id == base).map(|m| m.title.clone())).unwrap_or("–".into());
    let way = [&piles[0]["changes"], &piles[0]["quality"]].into_iter().filter_map(Value::as_str).find(|n| *n != "empty").unwrap_or("–").to_string();
    let after = piles[0]["scripts"].as_str().is_some();
    let on = |k: &str| if m.now(k).yes() { "1" } else { "0" };
    let is_brim = m.value(0, "adhesion_type").to_string() == "brim";
    let process = json!({
        "name": if after { format!("{way} (without scripts)") } else { way },
        "enable_support": on("support_enable"),
        "support_type": if m.now("support_structure").to_string() == "tree" { "tree(auto)" } else { "normal(auto)" },
        "brim_type": if is_brim { "outer_only" } else { "no_brim" },
        "brim_width": tidy(size("brim_width")),
    });
    let filament = json!({"name": material, "id": base, "filament_type": main["material"]["type"]});
    let machine = json!({
        "name": id, "printer_model": model, "printable_area": corners, "printable_height": tidy(size("machine_height")),
        "nozzle_diameter": tidy(size("machine_nozzle_size")), "from": f.house, "piles": piles,
    });
    m.check()?;
    let key = key([&machine, &process, &filament]);
    Ok(Profile { machine, process, filament, key })
}

/// A number without the dust that sums leave.
fn tidy(v: f64) -> String {
    format!("{}", (v * 1e6).round() / 1e6)
}

/// All materials that Cura offers for the nozzle of a profile.
pub fn filaments(s: &Slicer, p: &Profile) -> Vec<Filament> {
    let Ok((_, f)) = shelf_of(s) else { return Vec::new() };
    let piles = &p.machine["piles"];
    let Ok(m) = Machine::new(&f, piles) else { return Vec::new() };
    let (main, d) = (m.main(), &m.piles[0].ground);
    if !yes(d, "has_materials", true) {
        return Vec::new();
    }
    let wide = m.worked(m.raw(main, "material_diameter", What::Value, VARIANT), main, None).number().unwrap_or(1.75).round_ties_even() as i64;
    let out: Vec<String> = d.about["exclude_materials"].as_array().into_iter().flatten().filter_map(|x| x.as_str().map(Into::into)).collect();
    let (id, variant) = (piles[0]["definition"].as_str().unwrap_or(""), piles[main]["variant"].as_str().unwrap_or(""));
    f.titles().into_iter().filter(|(x, _)| x.id == p.filament["id"] || x.wide == wide && !out.iter().any(|o| x.id.contains(o))).filter_map(|(x, name)| {
        let (m, _) = f.material(&x.id)?;
        let (layer, good) = m.best(&f, &x.id, id, variant)?;
        if !good && x.id != p.filament["id"] {
            return None;
        }
        let all = f.layer(&layer)?;
        let warm = |k: &str| all.get(k).and_then(|v| v.as_str()?.trim().parse::<f64>().ok()).filter(|v| *v > 0.0);
        Some(Filament { short: x.title.clone(), name, material: x.kind.clone(), own: !f.all[&x.id].starts_with(&f.house), density: x.density.filter(|d| (0.5..5.0).contains(d)), nozzle: warm("default_material_print_temperature"), bed: warm("default_material_bed_temperature") })
    }).collect()
}

/// The piles of a profile with another material in the nozzle that prints.
fn exchanged(f: &Files, p: &Profile, name: &str) -> Result<Value, String> {
    let piles = &p.machine["piles"];
    if p.filament["name"] == name {
        return Ok(piles.clone());
    }
    let id = f.titles().into_iter().find(|t| t.1 == name).map(|t| t.0.id.clone()).ok_or_else(|| format!("The material \"{name}\" of Cura cannot be found."))?;
    change(f, piles, Machine::new(f, piles)?.main(), &id)
}

pub fn with_filament(s: &Slicer, p: &Profile, name: &str) -> Result<Profile, String> {
    let (_, f) = shelf_of(s)?;
    profile(&f, &p.names()[0], exchanged(&f, p, name)?)
}

/// The parts of a project that hold the settings of Cura, by their names.
fn project(file: &Path) -> Option<Vec<(String, String)>> {
    if !file.extension().is_some_and(|x| x.eq_ignore_ascii_case("3mf")) {
        return None;
    }
    let mut z = zip::ZipArchive::new(BufReader::new(fs::File::open(file).ok()?)).ok()?;
    let names: Vec<String> = z.file_names().filter_map(|n| Some(n.ok()?.to_string())).filter(|n| n.starts_with("Cura/") && [PROFILE, FILAMENT, PRINTER, NOZZLE].iter().any(|e| n.ends_with(e))).collect();
    if !names.iter().any(|n| n.ends_with(PRINTER)) || names.len() > 500 {
        return None;
    }
    Some(names.into_iter().filter_map(|n| { let t = crate::slicer::all_of(z.by_name(&n).ok()?).ok()?; Some((n["Cura/".len()..].to_string(), t)) }).collect())
}

/// The printer in a project, as Cura has noted it.
fn printer_in(parts_of: &[(String, String)]) -> Option<Parts> {
    parts_of.iter().find(|x| x.0.ends_with(PRINTER)).map(|x| parts(&x.1))
}

/// Whether a project was saved for the printer of a profile.
pub fn is_own(p: &Profile, file: &Path) -> bool {
    project(file).as_deref().and_then(printer_in).is_some_and(|x| at(&x, "containers", "7").is_some_and(|d| d == p.machine["piles"][0]["definition"]))
}

/// The files and the settings for a print file: those of the project if it is one for this printer, else those that are
/// chosen in Cura. The last one tells whether start code was left out of a project.
fn for_file(s: &Slicer, p: &Profile, file: &Path) -> Result<(Home, Files, Profile, Option<bool>), String> {
    let (h, f) = shelf_of(s)?;
    let Some((all, there)) = project(file).filter(|_| is_own(p, file)).and_then(|all| { let x = printer_in(&all)?; Some((all, x)) }) else { return Ok((h, f, p.clone(), None)) };
    let made = |p: &Parts| at(p, "metadata", "setting_version").and_then(|v| v.parse::<u32>().ok());
    if made(&there) != read(&h.notes).as_deref().map(parts).as_ref().and_then(made) {
        return Err("This project was saved by another version of Cura. Open it in Cura and save it again.".into());
    }
    let f = f.with(&all);
    let of = |end: &str| all.iter().filter(|x| x.0.ends_with(end)).map(|x| parts(&x.1)).collect();
    let id = at(&there, "general", "id").unwrap_or("").to_string();
    let mut piles = heap(&f, &id, of(PRINTER), of(NOZZLE)).ok_or("The settings in this project cannot be read.")?;
    let mine = &p.machine["piles"];
    if piles.as_array().map(Vec::len) != mine.as_array().map(Vec::len) {
        return Err("This project was saved for another number of nozzles than the printer has in Cura.".into());
    }
    let mut left_out = false;
    for (i, p) in piles.as_array_mut().into_iter().flatten().enumerate() {
        // What belongs to the printer comes from this computer. A file from the internet must not bring commands for it.
        (p["layers"][HOUSE], p["names"][HOUSE], p["scripts"]) = (mine[i]["layers"][HOUSE].clone(), mine[i]["names"][HOUSE].clone(), mine[i]["scripts"].clone());
        for l in p["layers"].as_array_mut().into_iter().flatten().take(HOUSE).filter_map(Value::as_object_mut) {
            let n = l.len();
            l.retain(|k, _| !k.contains("gcode") && !k.ends_with("_code"));
            left_out |= l.len() < n;
        }
    }
    let p = profile(&f, &p.names()[0], piles)?;
    Ok((h, f, p, Some(left_out)))
}

/// Settings of single objects work only in Cura's own window. Without them the numbers would be wrong.
fn plain_objects(file: &Path, nozzle: &str) -> Result<(), String> {
    use std::io::BufRead;
    if !file.extension().is_some_and(|x| x.eq_ignore_ascii_case("3mf")) {
        return Ok(());
    }
    let bad = |x: &dyn std::fmt::Display| format!("This file cannot be read: {x}");
    let mut z = zip::ZipArchive::new(BufReader::new(fs::File::open(file).map_err(|x| bad(&x))?)).map_err(|x| bad(&x))?;
    let names: Vec<String> = z.file_names().filter_map(|n| Some(n.ok()?.to_string())).collect();
    let mut own = names.iter().any(|n| n.starts_with("Cura/")) && names.iter().any(|n| n.starts_with("3D/Textures/"));
    for n in names.iter().filter(|n| n.ends_with(".model")) {
        let mut r = BufReader::new(z.by_name(n).map_err(|x| bad(&x))?);
        let mut b = Vec::new();
        while !own && r.read_until(b'<', &mut b).map_err(|x| bad(&x))? > 0 {
            if b.starts_with(b"metadata") {
                let t = String::from_utf8_lossy(&b);
                if let Some((k, v)) = t.split_once("\"cura:").and_then(|x| x.1.split_once('"')) {
                    let v = v.split_once('>').map_or("", |x| x.1).trim_end_matches('<').trim();
                    own = !(["print_order", "drop_to_buildplate"].contains(&k) || k == "extruder_nr" && v == nozzle);
                }
            }
            b.clear();
        }
    }
    if own { Err("Objects in this project have settings of their own. Only Cura's own window can slice them.".into()) } else { Ok(()) }
}

/// What is worked out from others unless a profile gives it. What the user sets for a file must win over that.
const AFTER: [(&str, &str); 6] = [("infill_sparse_density", "infill_line_distance"), ("top_thickness", "top_layers"), ("bottom_thickness", "bottom_layers"), ("brim_width", "brim_line_count"), ("support_infill_rate", "support_line_distance"), ("retraction_speed", "retraction_retract_speed")];

/// The settings for a file, put on top of what is chosen in Cura.
fn tuned(f: &Files, p: &Profile, t: &Tune) -> Result<Value, String> {
    let mut piles = match &t.filament { Some(n) => exchanged(f, p, n)?, None => p.machine["piles"].clone() };
    let m = Machine::new(f, &piles)?;
    let flag = |on: bool| if on { "True" } else { "False" }.to_string();
    let mut set: Vec<(&str, String)> = Vec::new();
    set.extend(t.supports.map(|on| ("support_enable", flag(on))));
    set.extend(t.brim.as_ref().map(|b| ("adhesion_type", if b == "no_brim" { "none" } else { "brim" }.to_string())));
    set.extend(t.infill.map(|v| ("infill_sparse_density", v.to_string())));
    set.extend(t.walls.map(|v| ("wall_line_count", v.to_string())));
    set.extend(t.layer.map(|v| ("layer_height", tidy(v))));
    set.extend(t.nozzle.map(|v| ("material_print_temperature", v.to_string())));
    set.extend(t.bed.map(|v| ("material_bed_temperature", v.to_string())));
    for (k, v) in &t.more {
        if let Some((_, k)) = crate::options::row(Make::Cura, k) {
            set.push((k, if m.kind(k) == Some("bool") { flag(v == "1") } else { v.clone() }));
        }
    }
    if set.is_empty() {
        return Ok(piles);
    }
    let places = |k: &str| if m.each(k) { m.in_use(None) } else { vec![0] };
    let forget = |piles: &mut Value, k: &str| {
        for (i, l) in places(k).into_iter().flat_map(|i| (0..LAYERS).map(move |l| (i, l))) {
            piles[i]["layers"][l].as_object_mut().map(|l| l.remove(k));
        }
    };
    AFTER.iter().filter(|a| set.iter().any(|s| s.0 == a.0)).for_each(|a| forget(&mut piles, a.1));
    if set.iter().any(|s| s.0 == "retraction_speed") {
        forget(&mut piles, "retraction_prime_speed");
    }
    let put = |piles: &mut Value, k: &str, v: &str| places(k).into_iter().for_each(|i| piles[i]["layers"][USER][k] = json!(v));
    set.iter().for_each(|(k, v)| put(&mut piles, k, v));
    // A first layer that is warmer or cooler stays so by as much, also where a profile gives its temperature.
    let new = Machine::new(f, &piles)?;
    for (k, all, most) in [("material_print_temperature", &["material_print_temperature_layer_0", "material_initial_print_temperature", "material_final_print_temperature"][..], MAX_NOZZLE), ("material_bed_temperature", &["material_bed_temperature_layer_0"][..], MAX_BED)] {
        let (Some(was), Some(is)) = (m.number(k), new.number(k)) else { continue };
        for x in all.iter().filter(|x| !set.iter().any(|s| s.0 == **x)) {
            if let (Some(a), Some(b)) = (m.number(x), new.number(x)) {
                if a > 0.0 && a == b && was != is {
                    put(&mut piles, x, &tidy((is + a - was).clamp(0.0, f64::from(most))));
                }
            }
        }
    }
    Ok(piles)
}

/// What a file is sliced with when nothing is set for it but, perhaps, the material.
pub fn usual(s: &Slicer, p: &Profile, file: &Path, filament: Option<&str>) -> Result<Usual, String> {
    let (_, f, p, _) = for_file(s, p, file)?;
    let piles = tuned(&f, &p, &Tune { filament: filament.map(Into::into), ..Tune::default() })?;
    let m = Machine::new(&f, &piles)?;
    let whole = |k: &str| m.number(k).filter(|v| *v >= 0.0).map(|v| v.round() as u32);
    let heat = whole("material_print_temperature").filter(|v| *v > 0);
    let size = m.number("machine_nozzle_size").filter(|d| *d > 0.0).unwrap_or(0.4);
    let u = Usual {
        tune: Tune {
            filament: Some(filament.map_or_else(|| p.names()[2].clone(), Into::into)),
            nozzle: heat,
            bed: whole("material_bed_temperature").filter(|_| m.value(0, "machine_heated_bed").yes()),
            supports: Some(m.now("support_enable").yes()),
            brim: Some(if m.value(0, "adhesion_type").to_string() == "brim" { "outer_only" } else { "no_brim" }.into()),
            infill: whole("infill_sparse_density"),
            walls: whole("wall_line_count"),
            layer: m.number("layer_height"),
            ..Tune::default()
        },
        plate: None,
        material: piles[m.main()]["material"]["type"].as_str().map(Into::into),
        nozzle: [heat.unwrap_or(170).min(170), heat.unwrap_or(300).clamp(300, MAX_NOZZLE)],
        // Beyond these Cura warns.
        layer: [0.04, (size * 80.0).round() / 100.0],
        brims: &["outer_only", "no_brim"],
    };
    m.check().map(|()| u)
}

/// The settings that can be changed for a file, as they are with the main ones.
pub fn options(s: &Slicer, p: &Profile, file: &Path, main: &Tune) -> Result<Vec<crate::options::Opt>, String> {
    let (_, f, p, _) = for_file(s, p, file)?;
    let m = Machine::new(&f, &tuned(&f, &p, main)?)?;
    let all = crate::options::list(Make::Cura, None, &|k, _| {
        let kind = m.kind(k)?;
        let v = m.now(k);
        Some(match kind { "bool" => if v.yes() { "1" } else { "0" }.into(), "int" | "float" => tidy(v.number()?), _ => v.to_string() })
    });
    m.check().map(|()| all)
}

/// What the app adds to a sliced file, because the engine does not know it or does not say it.
pub struct Extra { pub own: bool, pub left_out: bool, pub density: Option<f64>, pub diameter: Option<f64>, pub material: Option<String>, pub nozzle: Option<f64> }

/// Writes what the engine has to know for a file, and how to start it.
pub fn prepare(s: &Slicer, p: &Profile, file: &Path, tune: &Tune, work: &Path) -> Result<(Command, Extra), String> {
    let (h, f, p, own) = for_file(s, p, file)?;
    let piles = tuned(&f, &p, tune)?;
    let m = Machine::new(&f, &piles)?;
    plain_objects(file, piles[m.main()]["place"].as_str().unwrap_or("0"))?;
    let said = |x: std::io::Error| x.to_string();
    shape(&m, file, own.is_some(), &work.join("model.stl"))?;
    let name = file.file_stem().unwrap_or_default().to_string_lossy();
    fs::write(work.join("settings.json"), finished(&m, &piles, &name)?.to_string()).map_err(said)?;
    fs::create_dir_all(work.join("out")).map_err(said)?;
    let mut c = ready(h.engine.parent().unwrap_or(&h.engine));
    c.args(["slice", "-v", "-p", "-r"]).arg(work.join("settings.json")).arg("-l").arg(work.join("model.stl")).arg("-o").arg(work.join("out").join("plate.gcode"));
    let card = &piles[m.main()]["material"];
    Ok((c, Extra { own: own.is_some(), left_out: own == Some(true), density: V::from_json(&card["density"]).to_string().trim().parse().ok().filter(|d| *d > 0.0), diameter: m.number("material_diameter"), material: card["type"].as_str().map(Into::into), nozzle: m.number("machine_nozzle_size") }))
}

/// Writes the shapes as the engine takes them, which is seen from the middle of the bed.
fn shape(m: &Machine, file: &Path, own: bool, to: &Path) -> Result<(), String> {
    let model = crate::model::load(file, "", Default::default())?;
    let (low, high) = crate::model::bounds(&model.parts).ok_or("There is no shape in this file")?;
    // A plate of this app or a project of Cura is already as the user wants it. Anything else goes to the middle, as in Cura's window.
    let room = ["machine_width", "machine_depth", "machine_height"].map(|k| m.number(k).unwrap_or(0.0));
    let middle = [0, 1].map(|k| f64::from(low[k] + high[k]) / 2.0);
    let beyond = |by: [f64; 2]| (0..2).any(|k| [low[k], high[k]].iter().any(|v| (f64::from(*v) - by[k]).abs() > room[k] / 2.0 + 0.01));
    let by = crate::layout::made_for(file).or(Some([room[0] / 2.0, room[1] / 2.0]).filter(|by| own && !beyond(*by))).unwrap_or(middle);
    let over = beyond(by) || f64::from(high[2] - low[2]) > room[2] + 0.01;
    if over {
        let size = [0, 1, 2].map(|k| tidy(f64::from(high[k] - low[k]).round()));
        return Err(format!("This does not fit on the plate. It is {} × {} × {} mm, and the printer has room for {} × {} × {} mm.", size[0], size[1], size[2], tidy(room[0]), tidy(room[1]), tidy(room[2])));
    }
    let by = [by[0], by[1], f64::from(low[2])];
    crate::model::save(to, || model.parts.iter().flat_map(|p| &p.tris).map(|t| t.map(|p| std::array::from_fn(|k| (f64::from(p[k]) - by[k]) as f32))))
}

/// Why the engine has written nothing, in its own words.
pub fn reason(log: &str) -> Option<String> {
    if log.contains("-r") && log.contains("Unknown option") {
        return Some("this version of Cura is too old for it. Install the newest one.".into());
    }
    let l = log.lines().rev().find_map(|l| ["[error]", "[critical]"].iter().find_map(|k| l.split_once(k)))?.1.trim();
    Some(l.chars().take(300).collect())
}

/// How much is done after each step of the engine, in percent.
pub fn percent(line: &str) -> Option<f64> {
    if let Some((n, of)) = line.split_once("GcodeWriter processing layer ").and_then(|x| x.1.split_once(" of ")) {
        let (n, of): (f64, f64) = (n.trim().parse().ok()?, of.trim().parse().ok()?);
        return (of > 0.0 && n >= 0.0).then(|| (60.0 + 39.0 * n / of).min(99.0));
    }
    let step = line.split_once("Progress: ")?.1.split_once(" processed in")?.0;
    Some(match step { "slice" => 5.0, "layerparts" => 10.0, "inset+skin" => 45.0, "support" => 60.0, _ => return None })
}

/// Older engines leave the names of settings in the commands. Such a file must not go to a printer.
pub fn unfinished(file: &Path) -> bool {
    use std::io::BufRead;
    let Ok(f) = fs::File::open(file) else { return true };
    static NAME: LazyLock<regex::bytes::Regex> = LazyLock::new(|| regex::bytes::Regex::new(r"^[^;]*\{[a-z_0-9]+(, *[a-z_0-9]+)?\}").expect("is one"));
    BufReader::new(f).split(b'\n').map_while(Result::ok).any(|l| NAME.is_match(&l))
}
