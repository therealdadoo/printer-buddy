//! Reads the shape in a print file: a picture of it, and about how much filament and time it takes.
//! The numbers are estimates. Only a slicer knows the real ones.
use buddy_recorder::{bgcode, gcode::next_line};
use base64::{engine::general_purpose::STANDARD as BASE64, Engine as _};
use quick_xml::events::{BytesStart, Event};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::cell::Cell;
use std::collections::{HashMap, HashSet};
use std::fs::File;
use std::io::{BufRead, BufReader, Read, Seek, Write};
use std::path::Path;

pub(crate) type P3 = [f32; 3];
pub(crate) type Tri = [P3; 3];

/// Larger models would need more memory than a preview is worth.
const MAX_TRIANGLES: usize = 6_000_000;
/// Said when a file is locked; it is tried again later.
pub const CLOSED: &str = "This file cannot be opened";
const MAX_BYTES: u64 = 1_500_000_000;
// A file can also be made to fill the memory, or to keep the app busy for hours. Real files stay far below these.
const MAX_POINTS: usize = 2 * MAX_TRIANGLES;
const MAX_PIECES: usize = 50_000;
/// One mark in a 3MF file, or the text between two.
const MAX_MARK: usize = 2 << 20;
pub(crate) const MAX_SETTINGS: u64 = 8 << 20;
const MAX_PICTURE: u64 = 4 << 20;
/// Small squares to be painted, in all triangles together: about two seconds.
pub(crate) const MAX_CELLS: u64 = 600_000_000;
const MANY: &str = "This model is too detailed to preview";

/// How a slicer would fill the shape. The defaults are ELEGOO's and Orca's "0.20 mm Standard".
#[derive(Debug, Clone, Copy, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Fill {
    pub walls: f64,
    /// Percent.
    pub infill: f64,
    pub layer: f64,
    pub top: f64,
    pub bottom: f64,
    pub supports: bool,
}

impl Default for Fill {
    fn default() -> Self {
        Fill { walls: 2.0, infill: 15.0, layer: 0.2, top: 5.0, bottom: 3.0, supports: false }
    }
}

// Fitted to 53 results of PrusaSlicer with a Centauri Carbon 2 profile, for 17 shapes from a small
// label to a large box with many walls: typical error 5% for grams (14% at worst) and 18% for time (41%).
const LINE: f64 = 0.351;
/// Infill lines turn along the walls; in narrow places that is most of the filament.
const TURN: f64 = 0.632;
const SKIN: f64 = 1.346;
/// Gaps narrower than this are filled completely.
const NARROW: f64 = 0.896;

/// What is remembered about a file, so that it is read only once.
#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
#[serde(default)]
pub struct Facts {
    /// Width, depth and height in millimetres.
    pub size: Option<[f64; 3]>,
    /// The same for each part that can be put on the plate by itself, if there are several.
    pub parts: Vec<[f64; 3]>,
    /// Filament in cubic centimetres. The density depends on the material.
    pub cm3: Option<f64>,
    pub time_s: Option<f64>,
    pub fill: Option<Fill>,
    /// The slicer's own grams and seconds, left in the project when it was last sliced there.
    pub sliced: Option<(f64, f64)>,
    /// The settings in `fill` come from the file.
    pub own: bool,
    pub material: Option<String>,
    pub problem: Option<String>,
}

pub struct Part {
    pub tris: Vec<Tri>,
    pub fill: Fill,
}

#[derive(Default)]
pub struct Model {
    pub parts: Vec<Part>,
    /// A picture that the slicer stored in the file, as a data address.
    pub picture: Option<String>,
    pub own: bool,
    pub sliced: Option<(f64, f64)>,
    pub material: Option<String>,
}

fn data_url(kind: &str, bytes: &[u8]) -> String {
    format!("data:image/{kind};base64,{}", BASE64.encode(bytes))
}

pub fn load(path: &Path, plate: &str, usual: Fill) -> Result<Model, String> {
    let kind = path.extension().and_then(|x| x.to_str()).unwrap_or("").to_ascii_lowercase();
    let open = || File::open(path).map_err(|_| CLOSED.to_string());
    if open()?.metadata().map_or(0, |m| m.len()) > MAX_BYTES {
        return Err("This file is too large to preview".into());
    }
    let tris = match kind.as_str() {
        "stl" => stl(open()?)?,
        "obj" => obj(BufReader::new(open()?))?,
        "3mf" => return threemf(open()?, plate, usual),
        "gcode" | "gco" | "g" | "bgcode" => {
            let text = bgcode::open(BufReader::new(open()?)).map_err(|_| "This file cannot be read")?;
            return Ok(Model { picture: gcode_picture(text), ..Default::default() });
        }
        _ => return Err("No preview for this kind of file".into()),
    };
    if tris.is_empty() {
        return Err("There is no shape in this file".into());
    }
    Ok(Model { parts: vec![Part { tris, fill: usual }], ..Default::default() })
}

fn stl(f: File) -> Result<Vec<Tri>, String> {
    const BAD: &str = "This file cannot be read";
    let len = f.metadata().map_err(|_| BAD)?.len();
    let mut r = BufReader::with_capacity(1 << 16, f);
    let mut head = Vec::new();
    r.by_ref().take(2000).read_to_end(&mut head).map_err(|_| BAD)?;
    r.rewind().map_err(|_| BAD)?;
    let n = head.get(80..84).map_or(0, |x| u32::from_le_bytes(x.try_into().expect("four bytes"))) as u64;
    // Some programs start a binary file with "solid" too.
    let written = head.starts_with(b"solid") && head.windows(5).any(|w| w == b"facet");
    // Read piece by piece, so that a large file is never in memory as a whole.
    if len >= 84 && (len == 84 + n * 50 || !written) {
        let whole = n.min((len - 84) / 50) as usize;
        if whole > MAX_TRIANGLES {
            return Err(MANY.into());
        }
        r.seek_relative(84).map_err(|_| BAD)?;
        let mut out = Vec::with_capacity(whole);
        let mut b = [0u8; 50];
        for _ in 0..whole {
            r.read_exact(&mut b).map_err(|_| BAD)?;
            let num = |at: usize| f32::from_le_bytes(b[at..at + 4].try_into().expect("four bytes"));
            let t: Tri = std::array::from_fn(|v| std::array::from_fn(|k| num(12 + v * 12 + k * 4)));
            if sound(&t) {
                out.push(t);
            }
        }
        return Ok(out);
    }
    let (mut points, mut out): (Vec<P3>, Vec<Tri>) = (Vec::new(), Vec::new());
    let mut line = Vec::new();
    loop {
        line.clear();
        if r.by_ref().take(10_000).read_until(b'\n', &mut line).map_err(|_| BAD)? == 0 {
            break;
        }
        if let Some(rest) = String::from_utf8_lossy(&line).trim_start().strip_prefix("vertex") {
            points.push(three(rest).ok_or("This STL file is damaged")?);
        }
        if let [a, b, c] = points[..] {
            out.extend(Some([a, b, c]).filter(sound));
            points.clear();
            if out.len() > MAX_TRIANGLES {
                return Err(MANY.into());
            }
        }
    }
    Ok(out)
}

fn three(s: &str) -> Option<P3> {
    let mut n = s.split_ascii_whitespace().map(|x| x.parse().ok());
    Some([n.next()??, n.next()??, n.next()??])
}

fn sound(t: &Tri) -> bool {
    t.iter().flatten().all(|x| x.is_finite() && x.abs() < 1e6)
}

fn obj(mut r: impl BufRead) -> Result<Vec<Tri>, String> {
    let (mut points, mut out): (Vec<P3>, Vec<Tri>) = (Vec::new(), Vec::new());
    let mut line = Vec::new();
    while next_line(&mut r, &mut line).map_err(|_| "This file cannot be read")? > 0 {
        let line = String::from_utf8_lossy(&line);
        if let Some(rest) = line.strip_prefix("v ") {
            points.push(three(rest).ok_or("This OBJ file is damaged")?);
            if points.len() > MAX_POINTS {
                return Err(MANY.into());
            }
        } else if let Some(rest) = line.strip_prefix("f ") {
            let at: Vec<P3> = rest
                .split_ascii_whitespace()
                .filter_map(|x| x.split('/').next()?.parse::<i64>().ok())
                .filter_map(|i| points.get(if i < 0 { points.len() as i64 + i } else { i - 1 } as usize).copied())
                .collect();
            out.extend((2..at.len()).map(|i| [at[0], at[i - 1], at[i]]).filter(sound));
            if out.len() > MAX_TRIANGLES {
                return Err(MANY.into());
            }
        }
    }
    Ok(out)
}

/// The largest picture in the first part of a G-code file.
fn gcode_picture(mut r: impl BufRead) -> Option<String> {
    let (mut best, mut now): (Option<(u32, String)>, Option<(u32, &str, String)>) = (None, None);
    let mut read = 0;
    let mut line = Vec::new();
    loop {
        let n = next_line(&mut r, &mut line).ok()?;
        read += n;
        if n == 0 || read > MAX_PICTURE {
            break;
        }
        let line = String::from_utf8_lossy(&line);
        let Some(text) = line.trim().strip_prefix(';').map(str::trim) else {
            if best.is_some() { break } else { continue }
        };
        if let Some(rest) = text.strip_prefix("thumbnail") {
            let kind = if rest.starts_with("_JPG") { "jpeg" } else if rest.starts_with("_QOI") { "" } else { "png" };
            if rest.contains(" begin ") {
                let wide = rest.split(" begin ").nth(1).and_then(|s| s.split(['x', ' ']).next()?.parse().ok()).unwrap_or(0);
                now = Some((wide, kind, String::new()));
            } else if let Some((w, k, b)) = now.take() {
                if !k.is_empty() && best.as_ref().is_none_or(|x| x.0 < w) && BASE64.decode(&b).is_ok() {
                    best = Some((w, format!("data:image/{k};base64,{b}")));
                }
            }
        } else if let Some((_, _, b)) = &mut now {
            b.push_str(text);
        }
    }
    best.map(|b| b.1)
}

type Zip = zip::ZipArchive<BufReader<File>>;
/// Row by row as in the file: three axes, then the shift.
type Move = [f32; 12];
const STAY: Move = [1., 0., 0., 0., 1., 0., 0., 0., 1., 0., 0., 0.];

fn apply(m: &Move, p: P3) -> P3 {
    std::array::from_fn(|k| p[0] * m[k] + p[1] * m[3 + k] + p[2] * m[6 + k] + m[9 + k])
}

/// First `a`, then `b`.
fn join(a: &Move, b: &Move) -> Move {
    let turn = |x: f32, y: f32, z: f32, k: usize| x * b[k] + y * b[3 + k] + z * b[6 + k];
    std::array::from_fn(|i| turn(a[i / 3 * 3], a[i / 3 * 3 + 1], a[i / 3 * 3 + 2], i % 3) + if i >= 9 { b[i] } else { 0.0 })
}

struct Piece { file: String, id: String, at: Move }
#[derive(Default)]
struct Object { points: Vec<P3>, faces: Vec<[u32; 3]>, pieces: Vec<Piece>, support: bool }

fn text(z: &mut Zip, name: &str) -> Option<String> {
    let mut s = String::new();
    z.by_name(name).ok()?.take(MAX_SETTINGS + 1).read_to_string(&mut s).ok()?;
    (s.len() as u64 <= MAX_SETTINGS).then_some(s)
}

/// Reads on until one mark has become too long, or all parts together.
struct Within<'a, R> { r: R, mark: &'a Cell<usize>, left: &'a Cell<u64> }

impl<R: Read> Read for Within<'_, R> {
    fn read(&mut self, to: &mut [u8]) -> std::io::Result<usize> {
        let n = self.r.read(to)?;
        self.mark.set(self.mark.get() + n);
        self.left.set(self.left.get().saturating_sub(n as u64));
        if self.mark.get() > MAX_MARK || self.left.get() == 0 {
            return Err(std::io::ErrorKind::InvalidData.into());
        }
        Ok(n)
    }
}

fn attr(b: &BytesStart, name: &str) -> Option<String> {
    b.attributes().flatten().find(|a| a.key.local_name().as_ref() == name).and_then(|a| a.normalized_value(quick_xml::XmlVersion::Implicit1_0).ok()).map(|v| v.into_owned())
}

/// Triangles, points and pieces.
type Count = [usize; 3];

/// Reads one model part. Returns what lies on the build plate. `mark` is set back after each mark.
fn model_part(r: impl BufRead, mark: &Cell<usize>, file: &str, all: &mut HashMap<(String, String), Object>, count: &mut Count) -> Result<Vec<Piece>, String> {
    const BAD: &str = "This 3MF file is damaged";
    let mut x = quick_xml::Reader::from_reader(r);
    let (mut buf, mut build, mut now, mut id) = (Vec::new(), Vec::new(), Object::default(), String::new());
    let mut unit = 1.0f32;
    loop {
        let ev = x.read_event_into(&mut buf).map_err(|_| BAD)?;
        mark.set(0);
        if count[0] > MAX_TRIANGLES || count[1] > MAX_POINTS || count[2] > MAX_PIECES {
            return Err(MANY.into());
        }
        match &ev {
            Event::Start(b) | Event::Empty(b) => {
                // A plain loop, because models have millions of these.
                let numbers = |names: [&str; 3]| -> Option<[f64; 3]> {
                    let mut out = [f64::NAN; 3];
                    for a in b.attributes().with_checks(false).flatten() {
                        if let Some(i) = names.iter().position(|n| *n == a.key.as_ref()) {
                            out[i] = a.value.trim().parse().ok()?;
                        }
                    }
                    out.iter().all(|v| v.is_finite()).then_some(out)
                };
                let place = |b: &BytesStart| Piece {
                    file: attr(b, "path").map_or_else(|| file.to_string(), |p| p.trim_start_matches('/').to_string()),
                    id: attr(b, "objectid").unwrap_or_default(),
                    at: attr(b, "transform")
                        .and_then(|t| t.split_ascii_whitespace().map(|n| n.parse().ok()).collect::<Option<Vec<f32>>>()?.try_into().ok())
                        .unwrap_or(STAY),
                };
                match b.local_name().as_ref() {
                    "vertex" => {
                        now.points.push(numbers(["x", "y", "z"]).ok_or(BAD)?.map(|v| v as f32 * unit));
                        count[1] += 1;
                    }
                    "triangle" => {
                        now.faces.push(numbers(["v1", "v2", "v3"]).ok_or(BAD)?.map(|v| v as u32));
                        count[0] += 1;
                    }
                    "component" => {
                        now.pieces.push(place(b));
                        count[2] += 1;
                    }
                    "item" if attr(b, "printable").as_deref() != Some("0") => {
                        build.push(place(b));
                        count[2] += 1;
                    }
                    "object" => {
                        count[2] += 1;
                        id = attr(b, "id").unwrap_or_default();
                        now = Object { support: attr(b, "type").is_some_and(|t| t == "support" || t == "other"), ..Default::default() };
                    }
                    "model" => {
                        unit = match attr(b, "unit").as_deref() {
                            Some("micron") => 0.001,
                            Some("centimeter") => 10.0,
                            Some("inch") => 25.4,
                            Some("foot") => 304.8,
                            Some("meter") => 1000.0,
                            _ => 1.0,
                        }
                    }
                    _ => {}
                }
            }
            Event::End(b) if b.local_name().as_ref() == "object" => {
                all.insert((file.to_string(), id.clone()), std::mem::take(&mut now));
            }
            Event::Eof => return Ok(build),
            _ => {}
        }
        buf.clear();
    }
}

/// Settings and roles that Orca, ELEGOO and Bambu slicers keep for each object.
#[derive(Default)]
struct Notes { own: HashMap<String, HashMap<String, String>>, skip: HashSet<(String, String)> }

fn notes(xml: &str) -> Notes {
    let mut out = Notes::default();
    let mut x = quick_xml::Reader::from_str(xml);
    let (mut object, mut part) = (String::new(), false);
    while let Ok(ev) = x.read_event() {
        match &ev {
            Event::Start(b) | Event::Empty(b) => match b.local_name().as_ref() {
                "object" => object = attr(b, "id").unwrap_or_default(),
                "part" => {
                    part = matches!(ev, Event::Start(_));
                    if attr(b, "subtype").is_some_and(|t| t != "normal_part") {
                        out.skip.insert((object.clone(), attr(b, "id").unwrap_or_default()));
                    }
                }
                "metadata" if !part && !object.is_empty() => {
                    if let (Some(k), Some(v)) = (attr(b, "key"), attr(b, "value")) {
                        out.own.entry(object.clone()).or_default().insert(k, v);
                    }
                }
                _ => {}
            },
            Event::End(b) if b.local_name().as_ref() == "part" => part = false,
            Event::End(b) if b.local_name().as_ref() == "object" => object.clear(),
            Event::Eof => break,
            _ => {}
        }
    }
    out
}

fn set_fill(f: &mut Fill, get: impl Fn(&str) -> Option<String>) {
    let num = |names: [&str; 2]| names.iter().find_map(|n| get(n)?.trim().trim_end_matches('%').parse::<f64>().ok()).filter(|v| v.is_finite() && *v >= 0.0);
    if let Some(v) = num(["wall_loops", "perimeters"]) { f.walls = v.min(50.0) }
    if let Some(v) = num(["sparse_infill_density", "fill_density"]) { f.infill = v.min(100.0) }
    if let Some(v) = num(["layer_height", "layer_height"]).filter(|v| *v >= 0.04) { f.layer = v }
    if let Some(v) = num(["top_shell_layers", "top_solid_layers"]) { f.top = v.min(1000.0) }
    if let Some(v) = num(["bottom_shell_layers", "bottom_solid_layers"]) { f.bottom = v.min(1000.0) }
    if let Some(v) = num(["enable_support", "support_material"]) { f.supports = v > 0.0 }
}

fn threemf(f: File, plate: &str, usual: Fill) -> Result<Model, String> {
    let mut z = zip::ZipArchive::new(BufReader::new(f)).map_err(|_| "This 3MF file cannot be read")?;
    let mut m = Model::default();
    let mut fill = usual;
    if let Some(v) = text(&mut z, "Metadata/project_settings.config").and_then(|t| serde_json::from_str::<Value>(&t).ok()) {
        let get = |k: &str| {
            let v = &v[k];
            v.as_str().or_else(|| v[0].as_str()).map(String::from)
        };
        set_fill(&mut fill, get);
        m.own = true;
        m.material = get("filament_type").filter(|s| !s.is_empty());
    }
    if let Some(t) = text(&mut z, "Metadata/Slic3r_PE.config") {
        let map: HashMap<_, _> = t.lines().filter_map(|l| l.trim_start_matches(';').split_once('=')).map(|(k, v)| (k.trim().to_string(), v.trim().to_string())).collect();
        set_fill(&mut fill, |k| map.get(k).cloned());
        m.own = true;
        m.material = map.get("filament_type").and_then(|s| s.split(';').next()).filter(|s| !s.is_empty()).map(String::from);
    }
    m.sliced = text(&mut z, "Metadata/slice_info.config").and_then(|t| slice_info(&t));
    let notes = text(&mut z, "Metadata/model_settings.config").map(|t| notes(&t)).unwrap_or_default();

    let mut names: Vec<String> = z.file_names().flatten().map(|n| n.into_owned()).filter(|n| n.to_ascii_lowercase().ends_with(".model")).collect();
    // The main part names the build plate; it is the one directly in 3D/.
    names.sort_by_key(|n| (n.matches('/').count(), n.clone()));
    let (mut all, mut build, mut count) = (HashMap::new(), Vec::new(), [0; 3]);
    let (mark, left) = (Cell::new(0), Cell::new(MAX_BYTES));
    for (i, n) in names.iter().enumerate() {
        let r = z.by_name(n).map_err(|_| "This 3MF file cannot be read")?;
        mark.set(0);
        let b = model_part(BufReader::with_capacity(1 << 16, Within { r, mark: &mark, left: &left }), &mark, n, &mut all, &mut count)?;
        if i == 0 {
            build = b;
        }
    }
    let mut total = 0;
    for item in &build {
        let mut own = fill;
        if let Some(s) = notes.own.get(&item.id) {
            set_fill(&mut own, |k| s.get(k).cloned());
            m.own |= own != fill;
        }
        let mut tris = Vec::new();
        gather(&all, &notes, item, &item.at, 0, &mut tris, &mut total)?;
        if !tris.is_empty() {
            m.parts.push(Part { tris, fill: own });
        }
    }
    let picture = |z: &mut Zip, n: &str| {
        let mut b = Vec::new();
        z.by_name(n).ok()?.take(MAX_PICTURE + 1).read_to_end(&mut b).ok()?;
        (!b.is_empty() && b.len() as u64 <= MAX_PICTURE).then(|| data_url("png", &b))
    };
    // A sliced export often holds pictures but no shape.
    let own = format!("Metadata/plate_{}.png", if plate.is_empty() { "1" } else { plate });
    if m.parts.is_empty() || !plate.is_empty() {
        m.picture = [own.as_str(), "Metadata/thumbnail.png", "Metadata/plate_1.png"].iter().find_map(|n| picture(&mut z, n));
    }
    if m.parts.is_empty() && m.picture.is_none() {
        return Err("There is no shape in this file".into());
    }
    Ok(m)
}

fn gather(all: &HashMap<(String, String), Object>, notes: &Notes, piece: &Piece, at: &Move, depth: usize, out: &mut Vec<Tri>, total: &mut usize) -> Result<(), String> {
    let Some(o) = all.get(&(piece.file.clone(), piece.id.clone())).filter(|o| !o.support && depth < 8) else { return Ok(()) };
    *total += o.faces.len() + 1;
    if *total > MAX_TRIANGLES {
        return Err(MANY.into());
    }
    let point = |i: u32| o.points.get(i as usize).map(|p| apply(at, *p));
    // A mirrored part would otherwise be turned inside out.
    let mirrored = at[0] * (at[4] * at[8] - at[5] * at[7]) - at[1] * (at[3] * at[8] - at[5] * at[6]) + at[2] * (at[3] * at[7] - at[4] * at[6]) < 0.0;
    let (b, c) = if mirrored { (2, 1) } else { (1, 2) };
    out.extend(o.faces.iter().filter_map(|f| Some([point(f[0])?, point(f[b])?, point(f[c])?])).filter(sound));
    for c in &o.pieces {
        // Modifiers and support blockers are shapes that are not printed.
        if !notes.skip.contains(&(piece.id.clone(), c.id.clone())) {
            gather(all, notes, c, &join(&c.at, at), depth + 1, out, total)?;
        }
    }
    Ok(())
}

/// Grams and seconds of all plates, if every plate has them.
fn slice_info(xml: &str) -> Option<(f64, f64)> {
    let mut x = quick_xml::Reader::from_str(xml);
    let (mut plates, mut g, mut s) = (0, Vec::new(), Vec::new());
    while let Ok(ev) = x.read_event() {
        match &ev {
            Event::Start(b) if b.local_name().as_ref() == "plate" => plates += 1,
            Event::Start(b) | Event::Empty(b) if b.local_name().as_ref() == "metadata" => {
                let v = attr(b, "value").and_then(|v| v.parse::<f64>().ok()).filter(|v| *v > 0.0);
                match attr(b, "key").as_deref() {
                    Some("weight") => g.extend(v),
                    Some("prediction") => s.extend(v),
                    _ => {}
                }
            }
            Event::Eof => break,
            _ => {}
        }
    }
    (plates > 0 && g.len() == plates && s.len() == plates).then(|| (g.iter().sum(), s.iter().sum()))
}

/// A cube on the build plate, as a text STL. The slicer guesses whether a file is binary from its
/// first bytes, and takes a small binary cube for text.
pub fn cube(side: f32) -> String {
    let point = |i: usize| [0, 1, 2].map(|k| if i >> k & 1 == 1 { side } else { 0.0 });
    let quads = [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6]];
    let mut b = String::from("solid cube\n");
    for t in quads.iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).map(|t| t.map(point)) {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0])).map(|v| v / side / side);
        b += &format!("facet normal {} {} {}\nouter loop\n", n[0], n[1], n[2]);
        t.iter().for_each(|p| b += &format!("vertex {} {} {}\n", p[0], p[1], p[2]));
        b += "endloop\nendfacet\n";
    }
    b + "endsolid cube\n"
}

fn cross(a: P3, b: P3) -> P3 {
    [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]]
}
fn sub(a: P3, b: P3) -> P3 {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

pub fn bounds(parts: &[Part]) -> Option<(P3, P3)> {
    let mut b = ([f32::MAX; 3], [f32::MIN; 3]);
    for p in parts.iter().flat_map(|p| p.tris.iter().flatten()) {
        for k in 0..3 {
            b.0[k] = b.0[k].min(p[k]);
            b.1[k] = b.1[k].max(p[k]);
        }
    }
    (b.0[0] <= b.1[0]).then_some(b)
}

/// Volumes in cubic millimetres that a slicer would lay down, and the seconds that takes.
#[derive(Debug, Default, Clone, Copy)]
pub struct Work { pub walls: f64, pub skin: f64, pub infill: f64, pub support: f64, pub layers: f64, pub seconds: f64 }

impl Work {
    pub fn volume(&self) -> f64 { self.walls + self.skin + self.infill + self.support }
}

pub fn work(p: &Part) -> Work {
    let f = p.fill;
    let Some((lo, hi)) = bounds(std::slice::from_ref(p)) else { return Work::default() };
    let tall = (hi[2] - lo[2]) as f64;
    if tall <= 0.0 {
        return Work::default();
    }
    let layers = (tall / f.layer).round().max(1.0);
    // Cuts at even heights stand for all layers.
    let cuts = layers.clamp(1.0, 240.0) as usize;
    let step = tall / cuts as f64;
    let mut area = vec![0.0f64; cuts];
    let mut edge = vec![0.0f64; cuts];
    let mut solid = vec![0.0f64; cuts];
    let wall = f.walls * LINE;
    for t in &p.tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0])).map(f64::from);
        let twice = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if twice <= 0.0 {
            continue;
        }
        let z = t.map(|v| (v[2] - lo[2]) as f64);
        // Faces that lie flatter than the walls cover need solid layers below or above them.
        let (flat, steep) = (n[2].abs() / twice, (n[0] * n[0] + n[1] * n[1]).sqrt() / twice);
        let thick = f.layer * if n[2] > 0.0 { f.top } else { f.bottom };
        if flat > 0.02 && thick > 0.0 {
            let cover = n[2].abs() / 2.0 * (1.0 - wall * steep / (thick * flat)).max(0.0);
            let at = (z[0] + z[1] + z[2]) / 3.0;
            let (from, to) = if n[2] > 0.0 { ((at - thick).max(0.0), at) } else { (at, at + thick) };
            if cover > 0.0 {
                for (i, s) in solid.iter_mut().enumerate().skip((from / step) as usize) {
                    let low = i as f64 * step;
                    if low >= to {
                        break;
                    }
                    *s += cover * (to.min(low + step) - from.max(low)).max(0.0) / step;
                }
            }
        }
        let (low, high) = (z[0].min(z[1]).min(z[2]), z[0].max(z[1]).max(z[2]));
        for i in (low / step - 0.5).ceil().max(0.0) as usize..cuts {
            let h = (i as f64 + 0.5) * step;
            if h >= high {
                break;
            }
            let mut ends = [[0.0f64; 2]; 2];
            let mut found = 0;
            for (a, b) in [(0, 1), (1, 2), (2, 0)] {
                if (z[a] <= h) != (z[b] <= h) && found < 2 {
                    let s = (h - z[a]) / (z[b] - z[a]);
                    ends[found] = std::array::from_fn(|k| (t[a][k] - lo[k]) as f64 + s * (t[b][k] - t[a][k]) as f64);
                    found += 1;
                }
            }
            if found == 2 {
                let (a, b) = (ends[0], ends[1]);
                let d = [b[0] - a[0], b[1] - a[1]];
                edge[i] += (d[0] * d[0] + d[1] * d[1]).sqrt();
                // The outside is on the right of the walking direction.
                let way = if d[1] * n[0] - d[0] * n[1] >= 0.0 { 0.5 } else { -0.5 };
                area[i] += way * (a[0] * b[1] - b[0] * a[1]);
            }
        }
    }
    let mut w = Work { layers, ..Default::default() };
    let line = |width: f64| width * f.layer;
    let (mut turns, mut skin_turns) = (0.0, 0.0);
    for i in 0..cuts {
        let a = area[i].abs();
        if a <= 0.0 || edge[i] <= 0.0 {
            continue;
        }
        let walls = a.min(edge[i] * wall);
        let inside = a - walls;
        let width = 2.0 * inside / edge[i];
        let skin = (solid[i] * SKIN * inside / a).min(inside);
        let share = match () {
            _ if width < NARROW => 1.0,
            _ if f.infill <= 0.0 => 0.0,
            _ => (f.infill / 100.0 + TURN / width).min(1.0),
        };
        let infill = (inside - skin) * share;
        w.walls += walls * step;
        w.skin += skin * step;
        w.infill += infill * step;
        turns += infill * step / width.max(0.5) / line(0.45);
        skin_turns += skin * step / width.max(0.5) / line(0.42);
    }
    if f.supports {
        w.support = support(&p.tris, lo, hi) * 0.1;
    }
    w.seconds = 0.0073 * w.walls / line(0.42) + 0.0064 * w.skin / line(0.42) + 0.0053 * w.infill / line(0.45) + 0.0022 * turns + 0.069 * skin_turns + 0.0075 * w.support / line(0.42) + 1.87 * layers;
    w
}

/// The space below faces that hang over, down to what is under them.
fn support(tris: &[Tri], lo: P3, hi: P3) -> f64 {
    let cell = ((hi[0] - lo[0]).max(hi[1] - lo[1]) / 160.0).max(1.0);
    let (w, d) = (((hi[0] - lo[0]) / cell) as usize + 1, ((hi[1] - lo[1]) / cell) as usize + 1);
    let mut columns: Vec<Vec<(f32, f32)>> = vec![Vec::new(); w * d];
    let mut left = MAX_CELLS / 20;
    for t in tris {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        if n[2] == 0.0 {
            continue;
        }
        let up = n[2] / (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        let p = t.map(|v| [(v[0] - lo[0]) / cell, (v[1] - lo[1]) / cell, v[2] - lo[2]]);
        if !fill(&p, w, d, &mut left, |i, z| columns[i].push((z, up))) {
            break;
        }
    }
    let mut out = 0.0;
    for c in &mut columns {
        c.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut floor = 0.0;
        for &(z, up) in c.iter() {
            if up > 0.0 { floor = z } else if up < -0.707 { out += (z - floor).max(0.0) as f64 }
        }
    }
    out * (cell * cell) as f64
}

/// Calls `put` with the depth for every cell centre that the triangle covers. `left` says how many cells may
/// still be looked at; false if that is not enough.
pub(crate) fn fill(p: &[P3; 3], w: usize, h: usize, left: &mut u64, mut put: impl FnMut(usize, f32)) -> bool {
    let (ax, ay, bx, by) = (p[1][0] - p[0][0], p[1][1] - p[0][1], p[2][0] - p[0][0], p[2][1] - p[0][1]);
    let whole = ax * by - ay * bx;
    if whole.abs() < 1e-9 {
        return true;
    }
    let span = |k: usize, n: usize| {
        let (l, m) = (p[0][k].min(p[1][k]).min(p[2][k]), p[0][k].max(p[1][k]).max(p[2][k]));
        ((l - 0.5).ceil().max(0.0) as usize, ((m - 0.5).floor() + 1.0).clamp(0.0, n as f32) as usize)
    };
    let ((x0, x1), (y0, y1)) = (span(0, w), span(1, h));
    let Some(rest) = left.checked_sub((x1.saturating_sub(x0) * y1.saturating_sub(y0)) as u64) else { return false };
    *left = rest;
    for y in y0..y1 {
        let dy = y as f32 + 0.5 - p[0][1];
        for x in x0..x1 {
            let dx = x as f32 + 0.5 - p[0][0];
            let (u, v) = ((dx * by - dy * bx) / whole, (ax * dy - ay * dx) / whole);
            if u >= 0.0 && v >= 0.0 && u + v <= 1.0 {
                put(y * w + x, p[0][2] + u * (p[1][2] - p[0][2]) + v * (p[2][2] - p[0][2]));
            }
        }
    }
    true
}

fn extent((a, b): (P3, P3)) -> [f64; 3] {
    std::array::from_fn(|k| f64::from(b[k] - a[k]))
}

/// Whether the app itself can write the shape in another size. In a project more hangs on the size.
pub fn resizes(file: &Path) -> bool {
    file.extension().is_some_and(|x| x.eq_ignore_ascii_case("stl") || x.eq_ignore_ascii_case("obj"))
}

/// Writes the shape larger or smaller and turned on the plate, as STL.
pub fn resize(file: &Path, percent: f64, degrees: f64, to: &Path) -> Result<(), String> {
    let m = load(file, "", Fill::default())?;
    let ((s, c), k) = ((degrees.to_radians()).sin_cos(), percent / 100.0);
    let turn = |p: P3| {
        let [x, y, z] = p.map(f64::from);
        [((x * c - y * s) * k) as f32, ((x * s + y * c) * k) as f32, (z * k) as f32]
    };
    save(to, || m.parts.iter().flat_map(|p| &p.tris).map(|t| t.map(turn)))
}

/// Writes triangles as STL.
pub fn save<I: Iterator<Item = Tri>>(to: &Path, all: impl Fn() -> I) -> Result<(), String> {
    let e = |x: std::io::Error| x.to_string();
    let mut out = std::io::BufWriter::new(File::create(to).map_err(e)?);
    let n = all().count();
    // The slicer takes a small binary file for text.
    if n < 5000 {
        write_text(&mut out, all()).map_err(e)?;
    } else {
        out.write_all(&[b' '; 80]).and_then(|()| out.write_all(&(n as u32).to_le_bytes())).map_err(e)?;
        for t in all() {
            let mut b = [0u8; 50];
            t.iter().flatten().enumerate().for_each(|(i, v)| b[12 + i * 4..16 + i * 4].copy_from_slice(&v.to_le_bytes()));
            out.write_all(&b).map_err(e)?;
        }
    }
    out.flush().map_err(e)
}

fn write_text(out: &mut impl Write, all: impl Iterator<Item = Tri>) -> std::io::Result<()> {
    writeln!(out, "solid shape")?;
    for t in all {
        let n = cross(sub(t[1], t[0]), sub(t[2], t[0]));
        let long = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt().max(f32::MIN_POSITIVE);
        writeln!(out, "facet normal {} {} {}\nouter loop", n[0] / long, n[1] / long, n[2] / long)?;
        for p in t {
            writeln!(out, "vertex {} {} {}", p[0], p[1], p[2])?;
        }
        writeln!(out, "endloop\nendfacet")?;
    }
    writeln!(out, "endsolid shape")
}

pub fn facts(m: &Model) -> Facts {
    let all: Vec<Work> = m.parts.iter().map(work).collect();
    let cm3 = all.iter().map(Work::volume).sum::<f64>() / 1000.0;
    Facts {
        size: bounds(&m.parts).map(extent),
        parts: if m.parts.len() > 1 { m.parts.iter().filter_map(|p| bounds(std::slice::from_ref(p)).map(extent)).fold(Vec::new(), |mut all, s| { if !all.contains(&s) && all.len() < 200 { all.push(s) } all }) } else { Vec::new() },
        cm3: (cm3 > 0.0).then_some(cm3),
        time_s: (cm3 > 0.0).then(|| all.iter().map(|w| w.seconds).sum()),
        fill: m.parts.first().map(|p| p.fill),
        own: m.own, sliced: m.sliced,
        material: m.material.clone(),
        problem: None,
    }
}

/// Draws the parts as seen from an angle (radians). The background is transparent.
pub fn draw(parts: &[Part], size: usize, yaw: f32, pitch: f32, color: [u8; 3]) -> Vec<u8> {
    let n = size * 2;
    let Some((lo, hi)) = bounds(parts) else { return png(size, &vec![0; size * size * 4]) };
    let mid: P3 = std::array::from_fn(|k| (lo[k] + hi[k]) / 2.0);
    let (sy, cy, sp, cp) = (yaw.sin(), yaw.cos(), pitch.sin(), pitch.cos());
    // x to the right, y down the picture, z towards the viewer.
    let see = |p: P3| {
        let p = sub(p, mid);
        let (x, y) = (p[0] * cy - p[1] * sy, p[0] * sy + p[1] * cy);
        [x, -(p[2] * cp + y * sp), p[2] * sp - y * cp]
    };
    // The whole ball around the model fits, so that it keeps its size while it turns.
    let r = sub(hi, mid).iter().map(|v| v * v).sum::<f32>().sqrt().max(1e-3);
    let scale = n as f32 * 0.48 / r;
    let half = n as f32 / 2.0;
    let mut depth = vec![f32::MIN; n * n];
    let mut light = vec![0f32; n * n];
    let mut left = MAX_CELLS;
    for t in parts.iter().flat_map(|p| &p.tris) {
        let v = t.map(see);
        let m = cross(sub(v[1], v[0]), sub(v[2], v[0]));
        let long = (m[0] * m[0] + m[1] * m[1] + m[2] * m[2]).sqrt();
        if long <= 0.0 {
            continue;
        }
        // Some files have faces inside out, so both sides are lit.
        let side = if m[2] < 0.0 { -1.0 / long } else { 1.0 / long };
        let m = m.map(|x| x * side);
        let l = 0.30 + 0.62 * (-0.40 * m[0] - 0.66 * m[1] + 0.63 * m[2]).max(0.0) + 0.14 * (0.8 * m[0] + 0.6 * m[2]).max(0.0);
        let whole = fill(&v.map(|p| [p[0] * scale + half, p[1] * scale + half, p[2]]), n, n, &mut left, |i, z| {
            if z > depth[i] {
                depth[i] = z;
                light[i] = l;
            }
        });
        if !whole {
            break;
        }
    }
    // A step in depth gets a dark line, which shows edges that the light does not.
    let gap = r * 0.02;
    let mut out = vec![0u8; size * size * 4];
    for y in 0..size {
        for x in 0..size {
            let (mut sum, mut hit) = (0.0, 0);
            for (dx, dy) in [(0, 0), (1, 0), (0, 1), (1, 1)] {
                let (px, py) = (x * 2 + dx, y * 2 + dy);
                let i = py * n + px;
                if depth[i] == f32::MIN {
                    continue;
                }
                let behind = (px + 1 < n && depth[i] + gap < depth[i + 1]) || (px > 0 && depth[i] + gap < depth[i - 1]) || (py + 1 < n && depth[i] + gap < depth[i + n]) || (py > 0 && depth[i] + gap < depth[i - n]);
                sum += if behind { light[i] * 0.45 } else { light[i] };
                hit += 1;
            }
            if hit > 0 {
                let o = (y * size + x) * 4;
                for k in 0..3 {
                    out[o + k] = (color[k] as f32 * sum / hit as f32).clamp(0.0, 255.0) as u8;
                }
                out[o + 3] = (hit * 255 / 4) as u8;
            }
        }
    }
    png(size, &out)
}

fn png(size: usize, rgba: &[u8]) -> Vec<u8> {
    let mut b = Vec::new();
    let mut e = png::Encoder::new(&mut b, size as u32, size as u32);
    e.set_color(png::ColorType::Rgba);
    e.set_depth(png::BitDepth::Eight);
    e.set_compression(png::Compression::Fast);
    let ok = e.write_header().and_then(|mut w| w.write_image_data(rgba));
    debug_assert!(ok.is_ok());
    b
}

/// The view that pictures in the list have.
pub const VIEW: (f32, f32) = (0.6, 0.5);

pub fn picture(m: &Model, size: usize, yaw: f32, pitch: f32, color: [u8; 3]) -> Option<String> {
    if m.picture.is_some() {
        return m.picture.clone();
    }
    (!m.parts.is_empty()).then(|| data_url("png", &draw(&m.parts, size, yaw, pitch, color)))
}
