//! Draws a sliced file layer by layer. Only the place where each layer begins is kept; the lines of a
//! layer are read from the file when they are asked for.
use crate::bgcode;
use crate::gcode::next_line;
use serde::Serialize;
use std::io::{self, BufRead, Seek, SeekFrom};

/// What a line is printed for, in the order in which the names of the slicers are looked up.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    #[default]
    Other,
    Outer,
    Inner,
    Overhang,
    Infill,
    Solid,
    Top,
    Bottom,
    Bridge,
    Gap,
    Support,
    SupportFace,
    Edge,
    Tower,
    Ironing,
    Travel,
}

/// The names that ELEGOO Slicer, Orca Slicer, Bambu Studio, PrusaSlicer and Cura give the lines.
fn kind(name: &str) -> Kind {
    let n = name.trim().to_ascii_lowercase();
    let has = |k: &str| n.contains(k);
    match n.as_str() {
        _ if has("interface") => Kind::SupportFace,
        _ if has("support") => Kind::Support,
        _ if has("overhang") => Kind::Overhang,
        _ if has("bridge") => Kind::Bridge,
        _ if has("ironing") => Kind::Ironing,
        _ if has("gap") => Kind::Gap,
        "outer wall" | "external perimeter" | "wall-outer" => Kind::Outer,
        "inner wall" | "perimeter" | "wall-inner" => Kind::Inner,
        "top surface" | "top solid infill" => Kind::Top,
        "bottom surface" => Kind::Bottom,
        "internal solid infill" | "solid infill" | "skin" => Kind::Solid,
        "sparse infill" | "internal infill" | "fill" => Kind::Infill,
        _ if has("skirt") || has("brim") => Kind::Edge,
        _ if has("tower") => Kind::Tower,
        _ => Kind::Other,
    }
}

/// Where the nozzle is and how the numbers of the file are meant.
#[derive(Debug, Clone, Copy)]
struct State {
    at: [f64; 3],
    e: f64,
    relative: bool,
    relative_e: bool,
    kind: Kind,
    /// How wide the slicer says that the line is, or 0.
    width: f64,
}

impl State {
    fn new() -> State {
        State { at: [f64::NAN; 3], e: 0.0, relative: false, relative_e: false, kind: Kind::Other, width: 0.0 }
    }
}

#[derive(Debug, Clone, Copy)]
struct Mark { byte: u64, z: f64, state: State }

/// The layers of one file.
#[derive(Debug, Clone, Default)]
pub struct Index {
    marks: Vec<Mark>,
    /// From where to where the printed lines reach in X and Y.
    pub reach: Option<[[f64; 2]; 2]>,
    /// How wide the lines are on average, where the file tells it.
    pub width: Option<f64>,
}

/// The whole print as few points as possible, laid out as a graphics card reads them.
#[derive(Debug, Clone, Default)]
pub struct Shape {
    /// X, Y and Z in steps of `unit` from `from`; then the kind, whether a line ends here, and its height in hundredths of a mm.
    pub points: Vec<[u16; 4]>,
    /// Where each layer begins in `points`, and at last where the end is.
    pub starts: Vec<u32>,
    pub from: [f64; 3],
    pub unit: f64,
    /// Only every so many-th layer is there, drawn as thick as those that it stands for.
    pub step: usize,
}

/// One layer, ready to be drawn.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Layer {
    pub z: f64,
    /// Lines of one kind that hang together: X and Y in turn, in hundredths of a millimetre.
    pub lines: Vec<(Kind, Vec<i32>)>,
    /// There is more in this layer than is shown.
    pub cut: bool,
}

const MAX_LAYERS: usize = 100_000;
/// A layer with more corners than this is cut off, so that no file can fill the memory.
const MAX_POINTS: usize = 300_000;
const MAX_BYTES: u64 = 8 << 30;
/// So far from the real line, in mm, the points of a `Shape` may take a short cut.
const SHORT_CUT: f64 = 0.03;
const ENDS: u16 = 16;

impl Index {
    pub fn len(&self) -> usize {
        self.marks.len()
    }

    pub fn is_empty(&self) -> bool {
        self.marks.is_empty()
    }

    /// The height of each layer in mm.
    pub fn heights(&self) -> Vec<f64> {
        self.marks.iter().map(|m| (m.z * 1000.0).round() / 1000.0).collect()
    }

    pub fn read(r: impl BufRead + Send) -> io::Result<Index> {
        let mut r = bgcode::open(r)?;
        // The printer's own layer command counts where there is one, as in the rest of the app.
        let (mut own, mut noted): (Vec<Mark>, Vec<Mark>) = (Vec::new(), Vec::new());
        let mut pen = Pen::new(State::new());
        let mut wide = [0.0; 2];
        let mut reach = [[f64::INFINITY, f64::NEG_INFINITY]; 2];
        let (mut buf, mut byte) = (Vec::with_capacity(256), 0);
        loop {
            let length = next_line(&mut r, &mut buf)?;
            if length == 0 || byte > MAX_BYTES {
                break;
            }
            byte += length;
            let text = String::from_utf8_lossy(&buf);
            let line = text.trim();
            let mark = Mark { byte, z: f64::NAN, state: pen.now };
            if let Some(c) = line.strip_prefix(';').map(str::trim) {
                if (matches!(c, "LAYER_CHANGE" | "CHANGE_LAYER") || c.strip_prefix("LAYER:").is_some_and(|n| n.parse::<i32>().is_ok())) && noted.len() < MAX_LAYERS {
                    noted.push(mark);
                }
            } else if let Some(n) = line.strip_prefix("SET_PRINT_STATS_INFO").and_then(|l| l.split_ascii_whitespace().find_map(|w| w.strip_prefix("CURRENT_LAYER=")?.parse::<usize>().ok())) {
                while own.len() < n.min(MAX_LAYERS) {
                    own.push(mark);
                }
            }
            let begun = !own.is_empty() || !noted.is_empty();
            let width = pen.now.width;
            pen.line(line, &mut |kind, from, to| {
                if kind == Kind::Travel || !begun {
                    return;
                }
                for (r, (a, b)) in reach.iter_mut().zip(from.iter().zip(to)) {
                    *r = [r[0].min(*a).min(*b), r[1].max(*a).max(*b)];
                }
                if width > 0.0 {
                    let long = (to[0] - from[0]).hypot(to[1] - from[1]);
                    wide = [wide[0] + long * width, wide[1] + long];
                }
                // The height is that of the first line which is printed.
                for all in [&mut own, &mut noted] {
                    for m in all.iter_mut().rev().take_while(|m| m.z.is_nan()) {
                        m.z = to[2];
                    }
                }
            });
        }
        let mut marks = if own.is_empty() { noted } else { own };
        // Nothing is printed after the last one.
        while marks.last().is_some_and(|m| m.z.is_nan()) {
            marks.pop();
        }
        Ok(Index { marks, reach: Some(reach).filter(|r| r.iter().flatten().all(|v| v.is_finite())), width: Some(wide[0] / wide[1]).filter(|w| (0.05..5.0).contains(w)) })
    }

    /// Reads one layer, counted from 0.
    pub fn layer(&self, mut r: impl BufRead + Seek + Send, n: usize) -> io::Result<Layer> {
        let Some(m) = self.marks.get(n) else { return Ok(Layer::default()) };
        let end = self.marks.get(n + 1).map_or(MAX_BYTES, |m| m.byte);
        let mut first = [0; 4];
        let binary = r.read_exact(&mut first).is_ok() && &first == bgcode::MARK;
        r.seek(SeekFrom::Start(if binary { 0 } else { m.byte }))?;
        let mut r: Box<dyn BufRead + Send> = if binary { bgcode::open(r)? } else { Box::new(r) };
        if binary {
            // Packed: everything before it has to be unpacked.
            io::copy(&mut io::Read::take(&mut r, m.byte), &mut io::sink())?;
        }
        let mut pen = Pen::new(m.state);
        let mut layer = Layer { z: (m.z * 1000.0).round() / 1000.0, ..Default::default() };
        let (mut buf, mut byte, mut points, mut end_of) = (Vec::with_capacity(256), m.byte, 0, None);
        let whole = |v: f64| (v * 100.0).round().clamp(-1e8, 1e8) as i32;
        while byte < end {
            let length = next_line(&mut r, &mut buf)?;
            if length == 0 {
                break;
            }
            byte += length;
            let text = String::from_utf8_lossy(&buf);
            pen.line(text.trim(), &mut |kind, from, to| {
                if points >= MAX_POINTS {
                    layer.cut = true;
                    return;
                }
                if end_of != Some((kind, *from)) || layer.lines.is_empty() {
                    layer.lines.push((kind, vec![whole(from[0]), whole(from[1])]));
                    points += 1;
                }
                if let Some(l) = layer.lines.last_mut() {
                    l.1.extend([whole(to[0]), whole(to[1])]);
                }
                points += 1;
                end_of = Some((kind, *to));
            });
        }
        Ok(layer)
    }

    /// How thick a layer is that stands for `step` of them.
    fn thick(&self, n: usize, step: usize) -> f64 {
        let z = |n: usize| self.marks[n].z;
        let low = n.checked_sub(step).map_or(0.0, z);
        // Prints that are made one after the other begin again at the bottom.
        if z(n) > low + 0.01 { z(n) - low } else { z(0).min(0.3) * step as f64 }.clamp(0.04, 20.0)
    }

    /// Reads the whole print. Without `all`, the lines are left out that lie inside. If there are more points than `most`, layers are left out.
    pub fn shape(&self, r: impl BufRead + Send, all: bool, most: usize) -> io::Result<Shape> {
        let mut r = bgcode::open(r)?;
        let Some([x, y]) = self.reach.filter(|_| !self.marks.is_empty()) else { return Ok(Shape { starts: vec![0; self.marks.len() + 1], unit: 0.01, step: 1, ..Default::default() }) };
        let top = self.marks.iter().map(|m| m.z).fold(0.0, f64::max);
        let from = [x[0], y[0], 0.0];
        let unit = ((x[1] - x[0]).max(y[1] - y[0]).max(top) / 65_000.0).max(0.01);
        let mut to = Shape { from, unit, step: 1, ..Default::default() };
        let mut pen = Pen::new(State::new());
        let mut line: Option<Trace> = None;
        // The layer that is read. Nothing before the first one counts.
        let mut n: Option<usize> = None;
        let (mut buf, mut byte) = (Vec::with_capacity(256), 0);
        loop {
            while self.marks.get(n.map_or(0, |n| n + 1)).is_some_and(|m| m.byte <= byte) {
                if let Some(l) = line.take() { l.end(&mut to.points) }
                let next = n.map_or(0, |n| n + 1);
                n = Some(next);
                while to.points.len() > most && to.step < self.marks.len() {
                    self.halve(&mut to);
                }
                to.starts.push(to.points.len() as u32);
            }
            let length = next_line(&mut r, &mut buf)?;
            if length == 0 || byte > MAX_BYTES {
                break;
            }
            byte += length;
            let text = String::from_utf8_lossy(&buf);
            let (n, step) = (n.unwrap_or(0), to.step);
            let skip = to.starts.is_empty() || n % step != step - 1;
            pen.line(text.trim(), &mut |kind, a, b| {
                if skip || kind == Kind::Travel || !all && matches!(kind, Kind::Inner | Kind::Infill | Kind::Solid | Kind::Gap) {
                    return;
                }
                let place = |p: &[f64; 3]| std::array::from_fn::<u16, 3, _>(|k| ((p[k] - from[k]) / unit).round().clamp(0.0, 65_535.0) as u16);
                if let Some(l) = line.as_mut().filter(|l| l.kind == kind && l.last == *a) {
                    l.go(b, &mut to.points, &place);
                    return;
                }
                if let Some(l) = line.take() { l.end(&mut to.points) }
                line = Some(Trace::new(kind, a, b, ((self.thick(n, step) * 100.0).round() as u16) << 5 | kind as u16, &mut to.points, &place));
            });
        }
        if let Some(l) = line.take() { l.end(&mut to.points) }
        to.starts.push(to.points.len() as u32);
        Ok(to)
    }

    /// Leaves out every other layer of those that are there.
    fn halve(&self, s: &mut Shape) {
        s.step *= 2;
        let mut kept = 0;
        let old = std::mem::take(&mut s.starts);
        for n in 0..old.len() {
            s.starts.push(kept as u32);
            if n % s.step != s.step - 1 {
                continue;
            }
            let thick = ((self.thick(n, s.step) * 100.0).round() as u16) << 5;
            let to = old.get(n + 1).map_or(s.points.len(), |v| *v as usize);
            for k in old[n] as usize..to {
                let p = s.points[k];
                s.points[kept] = [p[0], p[1], p[2], p[3] & 31 | thick];
                kept += 1;
            }
        }
        s.points.truncate(kept);
    }
}

/// Points in a row, of which only those are kept that the line needs.
struct Trace { kind: Kind, mark: u16, from: [f64; 3], held: Vec<[f64; 3]>, last: [f64; 3], end: [u16; 3] }

type Place<'a> = &'a dyn Fn(&[f64; 3]) -> [u16; 3];

impl Trace {
    fn new(kind: Kind, from: &[f64; 3], to: &[f64; 3], mark: u16, out: &mut Vec<[u16; 4]>, place: Place) -> Trace {
        let mut t = Trace { kind, mark, from: *from, held: Vec::new(), last: *to, end: place(to) };
        t.put(place(from), out);
        t
    }

    fn put(&mut self, [x, y, z]: [u16; 3], out: &mut Vec<[u16; 4]>) {
        out.push([x, y, z, self.mark]);
    }

    fn go(&mut self, to: &[f64; 3], out: &mut Vec<[u16; 4]>, place: Place) {
        self.held.push(self.last);
        let d: [f64; 3] = std::array::from_fn(|k| to[k] - self.from[k]);
        let long = d.iter().map(|v| v * v).sum::<f64>();
        // All points in between lie on the way there, and in their order.
        let near = self.held.len() <= 32 && self.held.iter().try_fold(0.0, |before, p| {
            let q: [f64; 3] = std::array::from_fn(|k| p[k] - self.from[k]);
            let part = if long > 0.0 { q.iter().zip(&d).map(|(a, b)| a * b).sum::<f64>() / long } else { return None };
            let off = (0..3).map(|k| (q[k] - d[k] * part).powi(2)).sum::<f64>();
            (part >= before && part <= 1.0 && off <= SHORT_CUT * SHORT_CUT).then_some(part)
        }).is_some();
        if !near {
            self.from = self.last;
            self.held.clear();
            self.put(self.end, out);
        }
        self.last = *to;
        self.end = place(to);
    }

    fn end(mut self, out: &mut Vec<[u16; 4]>) {
        self.mark |= ENDS;
        self.put(self.end, out);
    }
}

struct Pen { now: State }

impl Pen {
    fn new(now: State) -> Pen {
        Pen { now }
    }

    /// Follows one line of the file, and tells the lines that the nozzle draws.
    fn line(&mut self, line: &str, draw: &mut dyn FnMut(Kind, &[f64; 3], &[f64; 3])) {
        let s = &mut self.now;
        if let Some(c) = line.strip_prefix(';') {
            let c = c.trim_start();
            if let Some(w) = c.strip_prefix("WIDTH:").or_else(|| c.strip_prefix("LINE_WIDTH:")).and_then(|w| w.trim().parse::<f64>().ok()) {
                s.width = if w.is_finite() { w } else { 0.0 };
            }
            if let Some(k) = c.strip_prefix("TYPE:").or_else(|| c.strip_prefix("FEATURE:")) {
                s.kind = kind(k);
            }
            return;
        }
        let code = line.split(';').next().unwrap_or("");
        let mut words = code.split_ascii_whitespace();
        let first = words.next().unwrap_or("");
        match first {
            "G0" | "G1" | "G2" | "G3" => {
                let (from, mut fed, mut centre) = (s.at, 0.0, [0.0; 2]);
                for w in words {
                    let Some(v) = w.get(1..).and_then(|v| v.parse::<f64>().ok()).filter(|v| v.is_finite()) else { continue };
                    match w.as_bytes()[0] {
                        b'E' => {
                            fed = if s.relative_e { v } else { v - s.e };
                            s.e = if s.relative_e { s.e + v } else { v };
                        }
                        k @ b'X'..=b'Z' => {
                            let a = &mut s.at[usize::from(k - b'X')];
                            *a = if s.relative { *a + v } else { v };
                        }
                        k @ (b'I' | b'J') => centre[usize::from(k - b'I')] = v,
                        _ => {}
                    }
                }
                if from[..2] == s.at[..2] && (first < "G2" || fed <= 0.0) || from[..2].iter().chain(&s.at[..2]).any(|v| v.is_nan()) {
                    return;
                }
                let kind = if fed > 0.0 { s.kind } else { Kind::Travel };
                if first < "G2" {
                    draw(kind, &from, &s.at);
                    return;
                }
                arc(&from, &s.at, centre, first == "G2", &mut |a, b| draw(kind, a, b));
            }
            "G92" => {
                for w in words {
                    if let Some(v) = w.strip_prefix('E').and_then(|v| v.parse().ok()) {
                        s.e = v;
                    }
                }
            }
            "G90" => s.relative = false,
            "G91" => s.relative = true,
            "M82" => s.relative_e = false,
            "M83" => s.relative_e = true,
            _ => {}
        }
    }
}

/// An arc as short straight lines, no further from it than a hair.
fn arc(from: &[f64; 3], to: &[f64; 3], [i, j]: [f64; 2], clockwise: bool, draw: &mut dyn FnMut(&[f64; 3], &[f64; 3])) {
    use std::f64::consts::TAU;
    let (x, y, r) = (from[0] + i, from[1] + j, i.hypot(j));
    let angle = |p: &[f64; 3]| (p[1] - y).atan2(p[0] - x);
    let (a, mut turn) = (angle(from), angle(to) - angle(from));
    if clockwise { while turn >= -1e-9 { turn -= TAU } } else { while turn <= 1e-9 { turn += TAU } }
    let n = ((r * turn.abs()).sqrt() * 3.0).ceil().clamp(1.0, 200.0) as usize;
    let mut last = *from;
    for k in 1..=n {
        let part = k as f64 / n as f64;
        let next = if k == n { *to } else { [x + r * (a + turn * part).cos(), y + r * (a + turn * part).sin(), from[2] + (to[2] - from[2]) * part] };
        draw(&last, &next);
        last = next;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    const FILE: &str = "M83\nG1 X0 Y0 Z5\nG1 X50 E9\n;LAYER_CHANGE\n;Z:0.2\nG1 Z0.2\nG1 X10 Y10\n;TYPE:Outer wall\nG1 X20 Y10 E1\nG1 X20 Y20 E1\nG1 E-0.8\nG1 X30 Y20\n;TYPE:Sparse infill\nG1 X40 Y20 E1\n;LAYER_CHANGE\nG1 Z0.4\nG1 X10 Y10\n;TYPE:Support interface\nG2 X20 Y10 I5 J0 E1\n;LAYER_CHANGE\nG1 X0 Y0\n";

    #[test]
    fn layers_are_read_one_by_one() {
        let i = Index::read(FILE.as_bytes()).unwrap();
        assert_eq!((i.len(), i.heights()), (2, vec![0.2, 0.4]));
        let l = i.layer(Cursor::new(FILE), 0).unwrap();
        assert_eq!((l.z, l.cut), (0.2, false));
        assert_eq!(l.lines, [
            (Kind::Travel, vec![5000, 0, 1000, 1000]),
            (Kind::Outer, vec![1000, 1000, 2000, 1000, 2000, 2000]),
            (Kind::Travel, vec![2000, 2000, 3000, 2000]),
            (Kind::Infill, vec![3000, 2000, 4000, 2000]),
        ]);
        let l = i.layer(Cursor::new(FILE), 1).unwrap();
        let (k, p) = &l.lines[1];
        assert_eq!((*k, &p[..2], &p[p.len() - 2..]), (Kind::SupportFace, &[1000, 1000][..], &[2000, 1000][..]));
        // Clockwise from the left to the right goes over the top.
        assert!(p.chunks(2).map(|c| c[1]).max() == Some(1500) && p.chunks(2).all(|c| c[1] >= 1000));
        // The line that primes the nozzle is not part of the print.
        let r = i.reach.unwrap();
        assert!(r[0] == [10.0, 40.0] && (r[1][1] - 20.0).abs() < 1e-9);
        assert_eq!(i.layer(Cursor::new(FILE), 9).unwrap(), Layer::default());
    }

    #[test]
    fn the_whole_print_in_few_points() {
        let i = Index::read(FILE.as_bytes()).unwrap();
        let s = i.shape(FILE.as_bytes(), true, 1000).unwrap();
        // From the corner of the print: an outer wall with a corner, then a line of infill.
        assert_eq!((s.from, s.unit, s.step, s.starts[1]), ([10.0, 10.0, 0.0], 0.01, 1, 5));
        let (wall, fill, high) = (Kind::Outer as u16, Kind::Infill as u16, 20 << 5);
        assert_eq!(s.points[..5], [[0, 0, 20, wall | high], [1000, 0, 20, wall | high], [1000, 1000, 20, wall | high | ENDS], [2000, 1000, 20, fill | high], [3000, 1000, 20, fill | high | ENDS]]);
        assert_eq!((s.starts.len(), *s.starts.last().unwrap() as usize), (i.len() + 1, s.points.len()));
        // What lies inside is left out if nobody can see it.
        assert_eq!(i.shape(FILE.as_bytes(), false, 1000).unwrap().starts[1], 3);
        assert!(i.shape(&b"M83\n"[..], true, 1000).unwrap().points.is_empty());
        assert_eq!(Index::default().shape(FILE.as_bytes(), true, 1000).unwrap().starts, [0]);
    }

    #[test]
    fn a_large_print_keeps_every_so_many_layers() {
        let mut f = String::from("M83\nG1 X0 Y0 Z1\n");
        for n in 1..=40 {
            f += &format!(";LAYER_CHANGE\nG1 X0 Y0 Z{:.1}\n;TYPE:Outer wall\n;WIDTH:0.5\n", n as f64 / 5.0);
            // Many points on one line are two; the way back is a corner.
            for x in 1..=20 { f += &format!("G1 X{x} E1\n") }
            f += "G1 X0 E1\n";
        }
        let i = Index::read(f.as_bytes()).unwrap();
        assert!((i.width.unwrap() - 0.5).abs() < 1e-9);
        let s = i.shape(f.as_bytes(), false, 1000).unwrap();
        assert_eq!((s.step, s.points.len(), s.starts.len()), (1, 120, 41));
        let s = i.shape(f.as_bytes(), false, 40).unwrap();
        assert_eq!((s.step, s.starts.len()), (4, 41));
        assert_eq!((s.points.len(), s.points[0][2], s.points[0][3] >> 5, s.points[3][2]), (30, 80, 80, 160));
        assert_eq!((s.starts[3], s.starts[4], s.starts[40]), (0, 3, 30));
    }

    #[test]
    fn binary_files_give_the_same() {
        let b = bgcode::sample("", FILE);
        let (x, y) = (Index::read(FILE.as_bytes()).unwrap(), Index::read(&b[..]).unwrap());
        assert_eq!(x.heights(), y.heights());
        for n in 0..2 {
            assert_eq!(x.layer(Cursor::new(FILE), n).unwrap(), y.layer(Cursor::new(&b), n).unwrap());
        }
    }

    #[test]
    fn the_names_of_all_slicers_are_known() {
        for (n, k) in [("Outer wall", Kind::Outer), ("External perimeter", Kind::Outer), ("WALL-OUTER", Kind::Outer), ("Perimeter", Kind::Inner), ("Overhang perimeter", Kind::Overhang), ("Internal Bridge", Kind::Bridge), ("Top solid infill", Kind::Top), ("Solid infill", Kind::Solid), ("Internal infill", Kind::Infill), ("SKIN", Kind::Solid), ("Support material interface", Kind::SupportFace), ("SUPPORT", Kind::Support), ("Skirt/Brim", Kind::Edge), ("Prime tower", Kind::Tower), ("Custom", Kind::Other), ("Gap infill", Kind::Gap)] {
            assert_eq!(kind(n), k, "{n}");
        }
    }

    #[test]
    fn a_huge_layer_is_cut() {
        let mut f = String::from("M83\nG1 X0 Y0 Z1\n;LAYER_CHANGE\n");
        for n in 0..MAX_POINTS + 50 {
            f += &format!("G1 X{} E1\n", n % 200 + 1);
        }
        let i = Index::read(f.as_bytes()).unwrap();
        let l = i.layer(Cursor::new(&f), 0).unwrap();
        assert!(l.cut && l.lines.iter().map(|l| l.1.len() / 2).sum::<usize>() <= MAX_POINTS + 1);
    }
}
