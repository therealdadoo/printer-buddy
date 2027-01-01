//! Several models or copies together on one plate: where each lies, whether they touch, and the 3MF file
//! that a slicer gets. The file holds only shapes and places, which every slicer reads.
use crate::model::{Model, Tri, P3};
use crate::plate::Room;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::io::{Read, Seek, Write};
use std::path::Path;
use std::sync::Arc;

pub type Pose = [f64; 9];
const AS_IS: Pose = [1., 0., 0., 0., 1., 0., 0., 0., 1.];
pub const MAX_ITEMS: usize = 200;

fn as_is() -> Pose {
    AS_IS
}

/// One model on the plate.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Item {
    pub path: String,
    /// Size and time of the model when it was put here.
    #[serde(default)]
    pub stamp: (u64, i64),
    /// How it is tipped over, row by row. Applied first.
    #[serde(default = "as_is")]
    pub pose: Pose,
    /// Percent.
    pub scale: f64,
    /// Turned on the plate, in degrees.
    pub turn: f64,
    /// Its middle in mm, seen from the middle of the plate. So a plate can also be used on another printer.
    pub at: [f64; 2],
}

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Layout {
    pub items: Vec<Item>,
    /// Room between the parts when they are arranged, in mm.
    pub gap: f64,
    /// From where to where the parts reach, seen from the middle of the plate; at last the height.
    #[serde(default)]
    pub reach: [[f64; 2]; 3],
    #[serde(default)]
    pub touch: bool,
}

impl Layout {
    /// Whether everything lies on the plate of a printer.
    pub fn fits(&self, room: &Room) -> bool {
        let [w, d, h] = room.size();
        on_plate(&[self.reach[0], self.reach[1]], [0.0; 2], [w / 2.0, d / 2.0]) && self.reach[2][1] <= h + 0.05
    }
}

/// How a model looks from above in a certain pose, at 100%. Its middle is the origin.
#[derive(Debug, Clone, Default, Serialize)]
pub struct Foot {
    pub size: [f64; 3],
    /// Outlines of its shadow, also around holes. They are up to half a millimetre too large.
    pub rings: Vec<Vec<[f64; 2]>>,
    /// The exact outer corners.
    pub hull: Vec<[f64; 2]>,
    /// What has to be taken off a point to get the middle, and the lowest point, to the origin.
    #[serde(skip)]
    pub middle: [f64; 3],
}

fn tip(m: &Pose, p: P3) -> [f64; 3] {
    let p = p.map(f64::from);
    std::array::from_fn(|r| m[r * 3] * p[0] + m[r * 3 + 1] * p[1] + m[r * 3 + 2] * p[2])
}

fn spin([x, y]: [f64; 2], degrees: f64) -> [f64; 2] {
    let (s, c) = degrees.to_radians().sin_cos();
    [x * c - y * s, x * s + y * c]
}

/// Whether it only turns, without stretching or mirroring.
fn turns_only(m: &Pose) -> bool {
    let row = |r: usize| [m[r * 3], m[r * 3 + 1], m[r * 3 + 2]];
    let dot = |a: [f64; 3], b: [f64; 3]| a[0] * b[0] + a[1] * b[1] + a[2] * b[2];
    let [a, b, c] = [row(0), row(1), row(2)];
    let cross = [a[1] * b[2] - a[2] * b[1], a[2] * b[0] - a[0] * b[2], a[0] * b[1] - a[1] * b[0]];
    m.iter().all(|v| v.is_finite()) && [dot(a, a), dot(b, b), dot(c, c), dot(cross, c)].iter().all(|v| (v - 1.0).abs() < 1e-3) && dot(a, b).abs() < 1e-3
}

impl Item {
    pub fn check(&self) -> Result<(), String> {
        if !turns_only(&self.pose) || !self.turn.is_finite() || !self.at.iter().all(|v| v.is_finite() && v.abs() < 5000.0) {
            return Err("A part of this plate cannot be placed.".into());
        }
        if !(1.0..=1000.0).contains(&self.scale) {
            return Err("Give a size from 1 to 1000 percent.".into());
        }
        Ok(())
    }

    /// A point of the foot on the plate.
    fn put(&self, p: [f64; 2]) -> [f64; 2] {
        let k = self.scale / 100.0;
        let [x, y] = spin([p[0] * k, p[1] * k], self.turn);
        [x + self.at[0], y + self.at[1]]
    }

    fn rings(&self, f: &Foot) -> Vec<Vec<[f64; 2]>> {
        f.rings.iter().map(|r| r.iter().map(|p| self.put(*p)).collect()).collect()
    }

    /// From where to where it reaches on the plate.
    fn reach(&self, f: &Foot) -> [[f64; 2]; 2] {
        let all: Vec<_> = f.hull.iter().map(|p| self.put(*p)).collect();
        [0, 1].map(|k| [all.iter().map(|p| p[k]).fold(f64::INFINITY, f64::min), all.iter().map(|p| p[k]).fold(f64::NEG_INFINITY, f64::max)])
    }

    pub fn height(&self, f: &Foot) -> f64 {
        f.size[2] * self.scale / 100.0
    }
}

/// The outer corners of a cloud of points, against the clock.
fn hull(mut all: Vec<[f64; 2]>) -> Vec<[f64; 2]> {
    all.sort_by(|a, b| a[0].total_cmp(&b[0]).then(a[1].total_cmp(&b[1])));
    all.dedup();
    if all.len() < 3 {
        return all;
    }
    let left = |o: [f64; 2], a: [f64; 2], b: [f64; 2]| (a[0] - o[0]) * (b[1] - o[1]) - (a[1] - o[1]) * (b[0] - o[0]);
    let half = |it: &mut dyn Iterator<Item = [f64; 2]>| {
        let mut h: Vec<[f64; 2]> = Vec::new();
        for p in it {
            while h.len() >= 2 && left(h[h.len() - 2], h[h.len() - 1], p) <= 1e-9 {
                h.pop();
            }
            h.push(p);
        }
        h.pop();
        h
    };
    let mut low = half(&mut all.iter().copied());
    low.extend(half(&mut all.iter().rev().copied()));
    low
}

/// A field of cells that are taken or free.
#[derive(Clone)]
struct Bits { w: usize, h: usize, row: usize, words: Vec<u64> }

impl Bits {
    fn new(w: usize, h: usize) -> Bits {
        let row = w / 64 + 1;
        Bits { w, h, row, words: vec![0; row * h] }
    }
    fn get(&self, x: i64, y: i64) -> bool {
        x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h && self.words[y as usize * self.row + x as usize / 64] >> (x as usize % 64) & 1 == 1
    }
    fn set(&mut self, x: i64, y: i64) {
        if x >= 0 && y >= 0 && (x as usize) < self.w && (y as usize) < self.h {
            self.words[y as usize * self.row + x as usize / 64] |= 1 << (x as usize % 64);
        }
    }
    /// The 64 cells of a row from `x` on, which may begin before the field.
    fn from(&self, x: i64, y: usize) -> u64 {
        let word = |i: i64| if i >= 0 && (i as usize) < self.row { self.words[y * self.row + i as usize] } else { 0 };
        let (i, s) = (x.div_euclid(64), x.rem_euclid(64));
        if s == 0 { word(i) } else { word(i) >> s | word(i + 1) << (64 - s) }
    }
    /// Whether `o`, with its corner at the place, has a cell that is taken here too.
    fn meets(&self, o: &Bits, x: i64, y: i64) -> bool {
        (0..o.h).any(|r| {
            let to = y + r as i64;
            to >= 0 && (to as usize) < self.h && (0..o.row).any(|i| { let w = o.words[r * o.row + i]; w != 0 && self.from(x + i as i64 * 64, to as usize) & w != 0 })
        })
    }
    fn add(&mut self, o: &Bits, x: i64, y: i64) {
        for r in 0..o.h {
            for c in 0..o.w {
                if o.get(c as i64, r as i64) {
                    self.set(x + c as i64, y + r as i64);
                }
            }
        }
    }
    /// Everything that lies inside the outlines, for cells of `cell` mm beginning at `from`.
    fn draw(&mut self, rings: &[Vec<[f64; 2]>], from: [f64; 2], cell: f64) {
        let mut cuts = Vec::new();
        for y in 0..self.h {
            let at = from[1] + (y as f64 + 0.5) * cell;
            cuts.clear();
            for r in rings {
                for (i, a) in r.iter().enumerate() {
                    let b = r[(i + 1) % r.len()];
                    if (a[1] <= at) != (b[1] <= at) {
                        cuts.push((a[0] + (at - a[1]) / (b[1] - a[1]) * (b[0] - a[0]) - from[0]) / cell - 0.5);
                    }
                }
            }
            cuts.sort_by(f64::total_cmp);
            for c in cuts.chunks_exact(2) {
                for x in c[0].ceil().max(0.0) as i64..=c[1].floor().min(self.w as f64) as i64 {
                    self.set(x, y as i64);
                }
            }
        }
    }
    /// Wider by `n` cells all around; the field grows by as much.
    fn wider(&self, n: i64) -> Bits {
        let mut out = Bits::new(self.w + 2 * n as usize, self.h + 2 * n as usize);
        for dy in -n..=n {
            let dx = ((n * n - dy * dy) as f64).sqrt() as i64;
            for y in 0..self.h as i64 {
                let mut x = 0;
                while x < self.w as i64 {
                    if self.get(x, y) {
                        let begin = x;
                        while self.get(x, y) {
                            x += 1;
                        }
                        (begin - dx..x + dx).for_each(|c| out.set(c + n, y + dy + n));
                    } else {
                        x += 1;
                    }
                }
            }
        }
        out
    }
    /// The lines around the taken cells, in cells.
    fn rings(&self) -> Vec<Vec<[f64; 2]>> {
        // Each side of a cell with a free one beside it, walked with the taken cell on the left.
        let mut next: HashMap<(i64, i64), Vec<(i64, i64)>> = HashMap::new();
        for y in 0..self.h as i64 {
            for x in (0..self.w as i64).filter(|x| self.get(*x, y)) {
                for (free, a, b) in [(!self.get(x, y - 1), (x, y), (x + 1, y)), (!self.get(x + 1, y), (x + 1, y), (x + 1, y + 1)), (!self.get(x, y + 1), (x + 1, y + 1), (x, y + 1)), (!self.get(x - 1, y), (x, y + 1), (x, y))] {
                    if free {
                        next.entry(a).or_default().push(b);
                    }
                }
            }
        }
        let mut begin: Vec<_> = next.keys().copied().collect();
        begin.sort_unstable();
        let mut out = Vec::new();
        for s in begin {
            while next.get(&s).is_some_and(|v| !v.is_empty()) {
                let (mut ring, mut at) = (Vec::new(), s);
                while let Some(b) = next.get_mut(&at).and_then(Vec::pop) {
                    ring.push([at.0 as f64, at.1 as f64]);
                    at = b;
                    if at == s {
                        break;
                    }
                }
                let ring = thin(&ring, 0.75);
                if ring.len() >= 3 {
                    out.push(ring);
                }
            }
        }
        out
    }
}

/// The ring with fewer corners, none of which was further than `near` from the new line.
fn thin(ring: &[[f64; 2]], near: f64) -> Vec<[f64; 2]> {
    if ring.len() < 4 {
        return ring.to_vec();
    }
    // Opened at two corners that lie far apart.
    let far = |a: [f64; 2]| (0..ring.len()).max_by(|i, j| { let d = |k: usize| (ring[k][0] - a[0]).powi(2) + (ring[k][1] - a[1]).powi(2); d(*i).total_cmp(&d(*j)) }).unwrap_or(0);
    let a = far(ring[0]);
    let b = far(ring[a]);
    let (a, b) = (a.min(b), a.max(b));
    let mut keep = vec![false; ring.len() + 1];
    let at = |i: usize| ring[i % ring.len()];
    let mut out = Vec::new();
    let turned: Vec<[f64; 2]> = (0..=ring.len()).map(|i| at(a + i)).collect();
    keep[0] = true;
    let mut todo = vec![(0, b - a), (b - a, ring.len())];
    while let Some((i, j)) = todo.pop() {
        keep[i] = true;
        let (p, q) = (turned[i], turned[j]);
        let long = ((q[0] - p[0]).powi(2) + (q[1] - p[1]).powi(2)).sqrt().max(1e-9);
        let off = |k: usize| ((q[0] - p[0]) * (turned[k][1] - p[1]) - (q[1] - p[1]) * (turned[k][0] - p[0])).abs() / long;
        if let Some(k) = (i + 1..j).max_by(|x, y| off(*x).total_cmp(&off(*y))).filter(|k| off(*k) > near) {
            todo.extend([(i, k), (k, j)]);
        }
    }
    out.extend((0..ring.len()).filter(|i| keep[*i]).map(|i| turned[i]));
    out
}

fn points(m: &Model) -> impl Iterator<Item = &Tri> {
    m.parts.iter().flat_map(|p| &p.tris)
}

pub fn foot(m: &Model, pose: &Pose) -> Result<Foot, String> {
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    // Few of the points are outer corners, so the cloud is thinned out again and again.
    let mut cloud: Vec<[f64; 2]> = Vec::new();
    for t in points(m) {
        for p in t {
            let q = tip(pose, *p);
            for k in 0..3 {
                lo[k] = lo[k].min(q[k]);
                hi[k] = hi[k].max(q[k]);
            }
            cloud.push([q[0], q[1]]);
        }
        if cloud.len() > 200_000 {
            cloud = hull(cloud);
        }
    }
    if lo[0] > hi[0] {
        return Err("There is no shape in this file".into());
    }
    let size: [f64; 3] = std::array::from_fn(|k| hi[k] - lo[k]);
    let middle = [(lo[0] + hi[0]) / 2.0, (lo[1] + hi[1]) / 2.0, lo[2]];
    let cell = (size[0].max(size[1]) / 600.0).max(0.5);
    let n = |k: usize| (size[k] / cell).ceil() as usize + 3;
    let mut b = Bits::new(n(0), n(1));
    let mut left = crate::model::MAX_CELLS;
    for t in points(m) {
        let q = t.map(|p| { let q = tip(pose, p); [((q[0] - lo[0]) / cell + 1.0) as f32, ((q[1] - lo[1]) / cell + 1.0) as f32, 0.0] });
        if !crate::model::fill(&q, b.w, b.h, &mut left, |i, _| b.words[i / b.w * b.row + i % b.w / 64] |= 1 << (i % b.w % 64)) {
            // Too much to look at: the whole rectangle counts as taken.
            (1..b.h - 1).for_each(|y| (1..b.w - 1).for_each(|x| b.set(x as i64, y as i64)));
            break;
        }
        // Thin walls would fall between the middles of the cells.
        for (p, r) in [(q[0], q[1]), (q[1], q[2]), (q[2], q[0])] {
            let steps = ((p[0] - r[0]).abs().max((p[1] - r[1]).abs()) * 2.0).ceil().max(1.0);
            left = left.saturating_sub(steps as u64);
            for s in 0..=steps as usize {
                let f = s as f32 / steps;
                b.set((p[0] + (r[0] - p[0]) * f) as i64, (p[1] + (r[1] - p[1]) * f) as i64);
            }
        }
    }
    let place = |p: [f64; 2]| [(p[0] - 1.0) * cell + lo[0] - middle[0], (p[1] - 1.0) * cell + lo[1] - middle[1]];
    let rings = b.rings().into_iter().map(|r| r.into_iter().map(place).collect()).collect();
    let hull = hull(cloud).into_iter().map(|p| [p[0] - middle[0], p[1] - middle[1]]).collect();
    Ok(Foot { size, rings, hull, middle })
}

/// A model for the 3D view: its triangles, with their corners in steps of `unit`. The middle of its underside is the origin.
pub struct Solid { pub size: [f64; 3], pub unit: f64, pub corners: Vec<u16> }

/// At most about `most` triangles. In a finer model, corners that are close to each other become one.
pub fn solid(m: &Model, pose: Option<Pose>, most: usize) -> Result<Solid, String> {
    let pose = pose.unwrap_or_else(as_is);
    let (mut lo, mut hi) = ([f64::INFINITY; 3], [f64::NEG_INFINITY; 3]);
    for p in points(m).flatten() {
        let q = tip(&pose, *p);
        for k in 0..3 {
            lo[k] = lo[k].min(q[k]);
            hi[k] = hi[k].max(q[k]);
        }
    }
    if lo[0] > hi[0] {
        return Err("There is no shape in this file".into());
    }
    let size: [f64; 3] = std::array::from_fn(|k| hi[k] - lo[k]);
    let long = size.into_iter().fold(1e-3, f64::max);
    let unit = long / 65_535.0;
    let place = |p: &P3| { let q = tip(&pose, *p); std::array::from_fn::<u16, 3, _>(|k| ((q[k] - lo[k]) / unit).round() as u16) };
    let all = points(m).count();
    let mut corners: Vec<u16> = Vec::new();
    if all <= most {
        corners.reserve_exact(all * 9);
        points(m).flatten().for_each(|p| corners.extend(place(p)));
        return Ok(Solid { size, unit, corners });
    }
    let mut cells = 700.0f64;
    loop {
        // The first corner in a cell stands for all of them.
        let wide = 65_536.0 / cells;
        let mut first: HashMap<[u16; 3], [u16; 3]> = HashMap::new();
        corners.clear();
        for t in points(m) {
            let q = [0, 1, 2].map(|k| { let p = place(&t[k]); *first.entry(p.map(|v| (f64::from(v) / wide) as u16)).or_insert(p) });
            if q[0] != q[1] && q[1] != q[2] && q[0] != q[2] {
                q.iter().for_each(|p| corners.extend(p));
                if corners.len() > most * 9 && cells > 8.0 {
                    break;
                }
            }
        }
        if corners.len() <= most * 9 || cells <= 8.0 {
            corners.truncate(most * 9);
            return Ok(Solid { size, unit, corners });
        }
        cells *= 0.7;
    }
}

/// A flat side on which the model can lie.
#[derive(Debug, Clone, Serialize)]
pub struct Side {
    pub pose: Pose,
    /// Square millimetres that touch the plate.
    pub area: f64,
}

/// The sides on which a model can lie, the largest first.
pub fn sides(m: &Model) -> Vec<Side> {
    let mut all: HashMap<([i32; 3], i64), (f64, [f64; 3])> = HashMap::new();
    for t in points(m) {
        let [a, b, c] = t.map(|p| p.map(f64::from));
        let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
        let n = [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]];
        let long = (n[0] * n[0] + n[1] * n[1] + n[2] * n[2]).sqrt();
        if long <= 1e-9 {
            continue;
        }
        let n = n.map(|v| v / long);
        let far = n[0] * a[0] + n[1] * a[1] + n[2] * a[2];
        let x = all.entry((n.map(|v| (v * 200.0).round() as i32), (far * 10.0).round() as i64)).or_insert((0.0, n));
        x.0 += long / 2.0;
    }
    let mut all: Vec<_> = all.into_values().collect();
    all.sort_by(|a, b| b.0.total_cmp(&a.0).then(a.1[2].total_cmp(&b.1[2])).then(a.1[0].total_cmp(&b.1[0])).then(a.1[1].total_cmp(&b.1[1])));
    all.truncate(60);
    // Only what no part of the model stands out beyond can lie on the plate.
    let mut ends = vec![(f64::NEG_INFINITY, 0.0f64); all.len()];
    let far = |n: &[f64; 3], p: &P3| n[0] * f64::from(p[0]) + n[1] * f64::from(p[1]) + n[2] * f64::from(p[2]);
    for t in points(m) {
        for (e, (_, n)) in ends.iter_mut().zip(&all) {
            for p in t {
                e.0 = e.0.max(far(n, p));
            }
        }
    }
    for t in points(m) {
        for (e, (_, n)) in ends.iter_mut().zip(&all) {
            // How much of the model touches the plate, with all faces that lie in it.
            if t.iter().all(|p| e.0 - far(n, p) < 0.05) {
                let [a, b, c] = t.map(|p| p.map(f64::from));
                let (u, v) = ([b[0] - a[0], b[1] - a[1], b[2] - a[2]], [c[0] - a[0], c[1] - a[1], c[2] - a[2]]);
                e.1 += [u[1] * v[2] - u[2] * v[1], u[2] * v[0] - u[0] * v[2], u[0] * v[1] - u[1] * v[0]].iter().map(|v| v * v).sum::<f64>().sqrt() / 2.0;
            }
        }
    }
    let mut out: Vec<(f64, [f64; 3])> = Vec::new();
    for ((_, n), (_, area)) in all.iter().zip(&ends) {
        let near = |o: &[f64; 3]| o[0] * n[0] + o[1] * n[1] + o[2] * n[2] > 0.999;
        if *area > 1.0 && !out.iter().any(|(_, o)| near(o)) {
            out.push((*area, *n));
        }
    }
    out.sort_by(|a, b| b.0.total_cmp(&a.0));
    out.truncate(8);
    out.into_iter().map(|(area, n)| Side { pose: down(n), area }).collect()
}

/// The smallest turn that makes a direction point down.
fn down([x, y, z]: [f64; 3]) -> Pose {
    if z > 0.999_999 {
        return [1., 0., 0., 0., -1., 0., 0., 0., -1.];
    }
    // About the axis across both directions.
    let k = 1.0 / (1.0 - z);
    [1.0 - x * x * k, -x * y * k, x, -x * y * k, 1.0 - y * y * k, y, -x, -y, -z]
}

/// What is wrong with a plate.
#[derive(Debug, Clone, Default, PartialEq, Serialize)]
pub struct Faults {
    /// Parts that touch another one, by their place in the list.
    pub touch: Vec<usize>,
    /// Parts that stand out beyond the plate or lie where it must stay free.
    pub out: Vec<usize>,
    pub tall: Vec<usize>,
}

impl Faults {
    pub fn none(&self) -> bool {
        self.touch.is_empty() && self.out.is_empty() && self.tall.is_empty()
    }
}

/// A slicer refuses what reaches to the very edge.
const RIM: f64 = 0.5;

fn on_plate(r: &[[f64; 2]; 2], by: [f64; 2], half: [f64; 2]) -> bool {
    inside(r, by, half, RIM)
}

fn inside(r: &[[f64; 2]; 2], by: [f64; 2], half: [f64; 2], rim: f64) -> bool {
    (0..2).all(|k| r[k][0] + by[k] >= -half[k] + rim - 0.01 && r[k][1] + by[k] <= half[k] - rim + 0.01)
}

/// The distance that parts should have to the edge of the plate. Skirts, brims and supports need it.
pub fn margin(gap: f64) -> f64 {
    (gap / 2.0).ceil().max(5.0)
}

pub fn faults(items: &[Item], feet: &[Arc<Foot>], room: &Room) -> Faults {
    let mut out = Faults::default();
    let half = [(room.x[1] - room.x[0]) / 2.0, (room.y[1] - room.y[0]) / 2.0];
    let reach: Vec<_> = items.iter().zip(feet).map(|(i, f)| i.reach(f)).collect();
    let blocked = room.blocked();
    let cross = |a: &[[f64; 2]; 2], b: &[[f64; 2]; 2]| (0..2).all(|k| a[k][0] < b[k][1] && b[k][0] < a[k][1]);
    // Only the part that two have in common is looked at closely.
    let meet = |a: &[Vec<[f64; 2]>], b: &[Vec<[f64; 2]>], ra: &[[f64; 2]; 2], rb: &[[f64; 2]; 2]| {
        let from = [0, 1].map(|k| ra[k][0].max(rb[k][0]) - 1.0);
        let to = [0, 1].map(|k| ra[k][1].min(rb[k][1]) + 1.0);
        let cell = 0.4;
        let mut x = Bits::new(((to[0] - from[0]) / cell) as usize + 1, ((to[1] - from[1]) / cell) as usize + 1);
        let mut y = x.clone();
        x.draw(a, from, cell);
        y.draw(b, from, cell);
        x.words.iter().zip(&y.words).any(|(a, b)| a & b != 0)
    };
    let rings: Vec<_> = items.iter().zip(feet).map(|(i, f)| i.rings(f)).collect();
    for (n, i) in items.iter().enumerate() {
        let r = &reach[n];
        let round = room.is_round() && feet[n].hull.iter().any(|p| { let [x, y] = i.put(*p); (x / half[0]).powi(2) + (y / half[1]).powi(2) > 1.0 });
        let taken = blocked.is_some_and(|b| cross(r, &b) && meet(&rings[n], &[vec![[b[0][0], b[1][0]], [b[0][1], b[1][0]], [b[0][1], b[1][1]], [b[0][0], b[1][1]]]], r, &b));
        if round || taken || !on_plate(r, [0.0; 2], half) {
            out.out.push(n);
        }
        if i.height(&feet[n]) > room.height + 0.05 {
            out.tall.push(n);
        }
        if (0..items.len()).any(|o| o != n && cross(r, &reach[o]) && meet(&rings[n], &rings[o], r, &reach[o])) {
            out.touch.push(n);
        }
    }
    out
}

/// The cells that a part takes when its middle is at the origin.
struct Mask { turn: f64, reach: [[f64; 2]; 2], low: [f64; 2], own: Bits, wide: Bits }

impl Mask {
    fn of(i: &Item, f: &Foot, apart: i64) -> Mask {
        let r = i.reach(f);
        let low = [0, 1].map(|k| r[k][0].floor() - 1.0);
        let size = [0, 1].map(|k| (r[k][1].ceil() + 1.0 - low[k]) as usize);
        // Drawn finer, so that a narrow part is not lost between two cells.
        let mut fine = Bits::new(size[0] * 4, size[1] * 4);
        fine.draw(&i.rings(f), low, 0.25);
        let mut own = Bits::new(size[0], size[1]);
        // The outline is a little too large; beyond the real ends there is nothing.
        let inside = |k: usize, v: i64| low[k] + v as f64 + 1.0 > r[k][0] + 0.01 && low[k] + (v as f64) < r[k][1] - 0.01;
        for y in 0..fine.h as i64 {
            for x in (0..fine.w as i64).filter(|x| fine.get(*x, y)) {
                if inside(0, x / 4) && inside(1, y / 4) {
                    own.set(x / 4, y / 4);
                }
            }
        }
        let wide = own.wider(apart);
        Mask { turn: i.turn, reach: r, low, own, wide }
    }
}

/// Puts the parts on the plate beside each other, and the group in the middle, as slicers do. They keep
/// `margin` from the edge, or less if there is no other way. Those in `stay` keep their places. Returns the parts for which there was no room; they lie beside the plate then.
pub fn arrange(items: &mut [Item], feet: &[Arc<Foot>], room: &Room, gap: f64, stay: &[usize]) -> Vec<usize> {
    // Cells of one millimetre. The field is a little larger than the plate, to know what is beyond it.
    const EDGE: i64 = 4;
    let half = [(room.x[1] - room.x[0]) / 2.0, (room.y[1] - room.y[0]) / 2.0];
    let field = [0, 1].map(|k| (2.0 * half[k]).ceil() as usize + 2 * EDGE as usize);
    let from = [0, 1].map(|k| -(field[k] as f64 / 2.0).floor());
    let mut taken = Bits::new(field[0], field[1]);
    let blocked = room.blocked();
    for y in 0..field[1] as i64 {
        for x in 0..field[0] as i64 {
            let (a, b) = ([from[0] + x as f64, from[1] + y as f64], [from[0] + x as f64 + 1.0, from[1] + y as f64 + 1.0]);
            let beyond = (0..2).any(|k| a[k] < -half[k] || b[k] > half[k]);
            let round = room.is_round() && [a, b, [a[0], b[1]], [b[0], a[1]]].iter().any(|p| (p[0] / half[0]).powi(2) + (p[1] / half[1]).powi(2) > 1.0);
            if beyond || round || blocked.is_some_and(|r| a[0] < r[0][1] && b[0] > r[0][0] && a[1] < r[1][1] && b[1] > r[1][0]) {
                taken.set(x, y);
            }
        }
    }
    let mut order: Vec<usize> = (0..items.len()).filter(|n| !stay.contains(n)).collect();
    let area = |n: usize| feet[n].size[0] * feet[n].size[1] * (items[n].scale / 100.0).powi(2);
    order.sort_by(|a, b| area(*b).total_cmp(&area(*a)).then(a.cmp(b)));
    let apart = gap.ceil().clamp(1.0, 50.0) as i64;
    let key = |i: &Item| format!("{} {:?} {} {}", i.path, i.pose, i.scale, i.turn);
    let mut masks: HashMap<String, Vec<Mask>> = HashMap::new();
    for (i, f) in items.iter().zip(feet.iter()) {
        masks.entry(key(i)).or_insert_with(|| [0.0, 90.0].map(|more| Mask::of(&Item { at: [0.0; 2], turn: (i.turn + more) % 360.0, ..i.clone() }, f, apart)).into());
    }
    // What must stay free, with a border around it. The field is wider by as much.
    let want = margin(gap) as i64;
    // Wide ones come first, so that parts do not lie near an edge where they could lie farther away.
    let borders = [3 * want, 2 * want, want, want / 2, 0].map(|m| (m, taken.wider(m)));
    let free = |m: &Mask, [x, y]: [i64; 2], (rim, taken): &(i64, Bits)| {
        let place = [0, 1].map(|k| (m.low[k] - from[k]) as i64 + [x, y][k]);
        let within = place[0] >= 0 && place[1] >= 0 && place[0] as usize + m.own.w <= field[0] && place[1] as usize + m.own.h <= field[1];
        within && inside(&m.reach, [x as f64, y as f64], half, RIM.max(*rim as f64)) && !taken.meets(&m.own, place[0] + rim, place[1] + rim)
    };
    let mut there = Bits::new(field[0], field[1]);
    for n in stay.iter().copied().filter(|n| *n < items.len()) {
        let m = Mask::of(&items[n], &feet[n], 0);
        there.add(&m.own, (m.low[0] - from[0]) as i64, (m.low[1] - from[1]) as i64);
    }
    // Each part goes to the first free place of the list.
    let attempt = |places: &[(i64, i64)], border: &(i64, Bits)| {
        let mut others = there.clone();
        let mut out: Vec<(usize, [i64; 2], &Mask)> = Vec::new();
        // Where the last copy of a shape found its place, no earlier place is free for the next one.
        let mut skip: HashMap<String, usize> = HashMap::new();
        for n in order.iter().copied().filter(|n| items[*n].height(&feet[*n]) <= room.height + 0.05) {
            let key = key(&items[n]);
            let begin = skip.get(&key).copied().unwrap_or(0);
            let found = places.iter().enumerate().skip(begin).find_map(|(at, (x, y))| {
                masks[&key].iter().find(|m| {
                    let place = [0, 1].map(|k| (m.low[k] - from[k]) as i64 + [*x, *y][k]);
                    free(m, [*x, *y], border) && !others.meets(&m.wide, place[0] - apart, place[1] - apart)
                }).map(|m| (at, [*x, *y], m))
            });
            skip.insert(key, found.as_ref().map_or(places.len(), |f| f.0));
            if let Some((_, [x, y], m)) = found {
                others.add(&m.own, (m.low[0] - from[0]) as i64 + x, (m.low[1] - from[1]) as i64 + y);
                out.push((n, [x, y], m));
            }
        }
        out
    };
    let all = |step: i64| {
        let [w, h] = half.map(|v| v as i64);
        (-h..=h).flat_map(move |y| (-w..=w).map(move |x| (x, y))).filter(move |(x, y)| x % step == 0 && y % step == 0)
    };
    let mut near: Vec<_> = all(2).collect();
    near.sort_by_key(|(x, y)| (x * x + y * y, *y, *x));
    // Row by row from the front takes less room than around the middle.
    let rows: Vec<_> = all(1).collect();
    let mut found = Vec::new();
    let mut border = &borders[0];
    for (b, places) in borders.iter().flat_map(|b| [(b, &near), (b, &rows)]) {
        if found.len() < order.len() {
            let more = attempt(places, b);
            if more.len() > found.len() {
                (found, border) = (more, b);
            }
        }
    }
    if stay.is_empty() && !found.is_empty() {
        // The whole group to the middle, or as near to it as what must stay free allows.
        let by = [0, 1].map(|k| {
            let ends = |f: fn(f64, f64) -> f64, side: usize, begin: f64| found.iter().map(|(_, at, m)| at[k] as f64 + m.reach[k][side]).fold(begin, f);
            -((ends(f64::min, 0, f64::INFINITY) + ends(f64::max, 1, f64::NEG_INFINITY)) / 2.0).round() as i64
        });
        let steps = |v: i64| (0..=v.abs()).map(move |s| (s, (v.abs() - s) * v.signum()));
        let mut moves: Vec<_> = steps(by[0]).flat_map(|(a, x)| steps(by[1]).map(move |(b, y)| (a * a + b * b, [x, y]))).collect();
        moves.sort_by_key(|m| m.0);
        if let Some((_, [x, y])) = moves.into_iter().find(|(_, [x, y])| found.iter().all(|(_, at, m)| free(m, [at[0] + x, at[1] + y], border))) {
            found.iter_mut().for_each(|f| f.1 = [f.1[0] + x, f.1[1] + y]);
        }
    }
    let mut left = order.clone();
    for (n, at, m) in found {
        (items[n].at, items[n].turn) = (at.map(|v| v as f64), m.turn);
        left.retain(|x| *x != n);
    }
    left.sort_unstable();
    let (mut x, mut y, mut wide) = (half[0] + 10.0, half[1], 0.0f64);
    for n in &left {
        items[*n].at = [0.0; 2];
        let r = items[*n].reach(&feet[*n]);
        let size = [0, 1].map(|k| r[k][1] - r[k][0]);
        if y < half[1] && y - size[1] < -half[1] {
            (x, y, wide) = (x + wide + 10.0, half[1], 0.0);
        }
        items[*n].at = [x - r[0][0], y - r[1][1]];
        (y, wide) = (y - size[1] - 10.0, wide.max(size[0]));
    }
    left
}

pub fn reach(items: &[Item], feet: &[Arc<Foot>]) -> [[f64; 2]; 3] {
    let mut out = [[f64::INFINITY, f64::NEG_INFINITY]; 3];
    for (i, f) in items.iter().zip(feet) {
        let r = i.reach(f);
        for k in 0..2 {
            out[k] = [out[k][0].min(r[k][0]), out[k][1].max(r[k][1])];
        }
        out[2] = [0.0, out[2][1].max(i.height(f))];
    }
    out
}

const MARK: &str = "PrinterBuddyPlate";
const PART: &str = "3D/3dmodel.model";

fn safe(name: &str) -> String {
    name.chars().filter(|c| !c.is_control()).map(|c| match c { '&' => "&amp;".into(), '<' => "&lt;".into(), '>' => "&gt;".into(), '"' => "&quot;".into(), c => c.to_string() }).collect()
}

/// Writes the plate as 3MF. Copies share their shape. `middle` is the middle of the printer's plate.
pub fn write(to: &Path, items: &[Item], feet: &[Arc<Foot>], model: &dyn Fn(&str) -> Result<Arc<Model>, String>, middle: [f64; 2]) -> Result<(), String> {
    let e = |x: std::io::Error| x.to_string();
    let z = |x: zip::result::ZipError| x.to_string();
    let part = to.with_extension("part");
    let mut out = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(&part).map_err(e)?));
    let how = zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(1)).large_file(true);
    out.start_file("[Content_Types].xml", how).map_err(z)?;
    out.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><Types xmlns="http://schemas.openxmlformats.org/package/2006/content-types"><Default Extension="rels" ContentType="application/vnd.openxmlformats-package.relationships+xml"/><Default Extension="model" ContentType="application/vnd.ms-package.3dmanufacturing-3dmodel+xml"/></Types>"#).map_err(e)?;
    out.start_file("_rels/.rels", how).map_err(z)?;
    out.write_all(br#"<?xml version="1.0" encoding="UTF-8"?><Relationships xmlns="http://schemas.openxmlformats.org/package/2006/relationships"><Relationship Target="/3D/3dmodel.model" Id="rel-1" Type="http://schemas.microsoft.com/3dmanufacturing/2013/01/3dmodel"/></Relationships>"#).map_err(e)?;
    out.start_file(PART, how).map_err(z)?;
    let mut w = std::io::BufWriter::with_capacity(1 << 16, out);
    writeln!(w, "<?xml version=\"1.0\" encoding=\"UTF-8\"?>\n<model unit=\"millimeter\" xml:lang=\"en-US\" xmlns=\"http://schemas.microsoft.com/3dmanufacturing/core/2015/02\">").map_err(e)?;
    writeln!(w, "<metadata name=\"{MARK}\">{} {}</metadata>\n<resources>", middle[0], middle[1]).map_err(e)?;
    let mut ids: Vec<&str> = Vec::new();
    for i in items {
        if ids.contains(&i.path.as_str()) {
            continue;
        }
        ids.push(&i.path);
        let m = model(&i.path)?;
        let name = Path::new(&i.path).file_stem().unwrap_or_default().to_string_lossy();
        writeln!(w, "<object id=\"{}\" name=\"{}\" type=\"model\"><mesh><vertices>", ids.len(), safe(&name)).map_err(e)?;
        // Triangles that meet in a point must share it, else the slicer sees a model full of holes.
        let mut known: HashMap<[u32; 3], u32> = HashMap::new();
        let mut faces: Vec<[u32; 3]> = Vec::new();
        for t in points(&m) {
            let mut f = [0u32; 3];
            for (k, p) in t.iter().enumerate() {
                let n = known.len() as u32;
                // Minus zero is zero.
                f[k] = *known.entry(p.map(|v| (v + 0.0).to_bits())).or_insert(n);
                if f[k] == n {
                    writeln!(w, "<vertex x=\"{}\" y=\"{}\" z=\"{}\"/>", p[0], p[1], p[2]).map_err(e)?;
                }
            }
            if f[0] != f[1] && f[1] != f[2] && f[0] != f[2] {
                faces.push(f);
            }
        }
        writeln!(w, "</vertices><triangles>").map_err(e)?;
        for f in faces {
            writeln!(w, "<triangle v1=\"{}\" v2=\"{}\" v3=\"{}\"/>", f[0], f[1], f[2]).map_err(e)?;
        }
        writeln!(w, "</triangles></mesh></object>").map_err(e)?;
    }
    writeln!(w, "</resources>\n<build>").map_err(e)?;
    for (i, f) in items.iter().zip(feet) {
        let k = i.scale / 100.0;
        let (s, c) = i.turn.to_radians().sin_cos();
        let p = &i.pose;
        // Tipped, turned and sized; written column by column, as this format has it.
        let r: [[f64; 3]; 3] = [std::array::from_fn(|n| (p[n] * c - p[3 + n] * s) * k), std::array::from_fn(|n| (p[n] * s + p[3 + n] * c) * k), std::array::from_fn(|n| p[6 + n] * k)];
        let [x, y] = spin([f.middle[0] * k, f.middle[1] * k], i.turn);
        let at = [i.at[0] + middle[0] - x, i.at[1] + middle[1] - y, -f.middle[2] * k];
        let id = ids.iter().position(|p| *p == i.path).unwrap_or(0) + 1;
        let all: Vec<String> = (0..3).flat_map(|c| (0..3).map(move |n| r[n][c])).chain(at).map(|v| format!("{v:.6}")).collect();
        writeln!(w, "<item objectid=\"{id}\" transform=\"{}\"/>", all.join(" ")).map_err(e)?;
    }
    writeln!(w, "</build>\n</model>").map_err(e)?;
    let out = w.into_inner().map_err(|x| x.to_string())?;
    out.finish().map_err(z)?.flush().map_err(e)?;
    std::fs::rename(&part, to).map_err(e)
}

/// For a plate that this app has written: the middle of the printer's plate that it was made for.
pub fn made_for(file: &Path) -> Option<[f64; 2]> {
    if !file.extension()?.eq_ignore_ascii_case("3mf") {
        return None;
    }
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(file).ok()?)).ok()?;
    let mut head = Vec::new();
    z.by_name(PART).ok()?.take(1000).read_to_end(&mut head).ok()?;
    let head = String::from_utf8_lossy(&head).into_owned();
    let v = head.split_once(&format!("name=\"{MARK}\">"))?.1.split_once('<')?.0;
    let (x, y) = v.split_once(' ')?;
    Some([x.parse().ok()?, y.parse().ok()?])
}

/// The same plate for a printer whose plate has its middle elsewhere.
pub fn moved(file: &Path, to: &Path, by: [f64; 2]) -> Result<(), String> {
    let mut z = zip::ZipArchive::new(std::io::BufReader::new(std::fs::File::open(file).map_err(|x| x.to_string())?)).map_err(|x| x.to_string())?;
    let mut out = zip::ZipWriter::new(std::io::BufWriter::new(std::fs::File::create(to).map_err(|x| x.to_string())?));
    move_all(&mut z, &mut out, by).map_err(|x| x.to_string())?;
    out.finish().map_err(|x| x.to_string())?.flush().map_err(|x| x.to_string())
}

fn move_all<R: Read + Seek, W: Write + Seek>(z: &mut zip::ZipArchive<R>, out: &mut zip::ZipWriter<W>, by: [f64; 2]) -> std::io::Result<()> {
    use std::io::BufRead;
    let mut left = 4u64 << 30;
    for n in 0..z.len() {
        let f = z.by_index(n)?;
        let name = f.name().map_err(std::io::Error::other)?.into_owned();
        out.start_file(name, zip::write::SimpleFileOptions::default().compression_method(zip::CompressionMethod::Deflated).compression_level(Some(1)).large_file(true))?;
        let mut r = std::io::BufReader::with_capacity(1 << 16, f);
        let mut line = Vec::new();
        loop {
            line.clear();
            let n = r.by_ref().take(1 << 20).read_until(b'\n', &mut line)? as u64;
            if n == 0 {
                break;
            }
            // Only a file that was made to look like one of this app has more.
            left = left.checked_sub(n).filter(|_| n < 1 << 20).ok_or(std::io::ErrorKind::InvalidData)?;
            let line = String::from_utf8_lossy(&line);
            let line = line.trim_end_matches(['\r', '\n']);
            // This app writes each item in a line of its own.
            let new = line.starts_with("<item ").then(|| {
                let (a, rest) = line.split_once("transform=\"")?;
                let (m, b) = rest.split_once('"')?;
                let mut v: Vec<f64> = m.split(' ').filter_map(|x| x.parse().ok()).collect();
                (v.len() == 12).then_some(())?;
                (v[9], v[10]) = (v[9] + by[0], v[10] + by[1]);
                Some(format!("{a}transform=\"{}\"{b}", v.iter().map(|v| format!("{v:.6}")).collect::<Vec<_>>().join(" ")))
            }).flatten();
            writeln!(out, "{}", new.as_deref().unwrap_or(line))?;
        }
    }
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::model::{load, Fill, Part};
    use serde_json::json;

    fn cc2() -> Room {
        Room::of(&json!({"printable_area": ["0x0", "256x0", "256x256", "0x256"], "printable_height": "256", "bed_exclude_area": ["246x0", "256x0", "256x20", "246x20"]})).unwrap()
    }

    /// A box from one corner to the other.
    fn block(lo: P3, hi: P3) -> Vec<Tri> {
        let p = |i: usize| -> P3 { std::array::from_fn(|k| if i >> k & 1 == 1 { hi[k] } else { lo[k] }) };
        [[0, 2, 3, 1], [4, 5, 7, 6], [0, 1, 5, 4], [1, 3, 7, 5], [3, 2, 6, 7], [2, 0, 4, 6]].iter().flat_map(|q| [[q[0], q[1], q[2]], [q[0], q[2], q[3]]]).map(|t| t.map(p)).collect()
    }
    fn model(tris: Vec<Tri>) -> Model {
        Model { parts: vec![Part { tris, fill: Fill::default() }], ..Default::default() }
    }
    fn item(path: &str, at: [f64; 2]) -> Item {
        Item { path: path.into(), stamp: (0, 0), pose: AS_IS, scale: 100.0, turn: 0.0, at }
    }

    #[test]
    fn a_model_for_the_3d_view() {
        let s = solid(&model(block([10.0, 20.0, 5.0], [110.0, 70.0, 25.0])), None, 1000).unwrap();
        assert_eq!((s.size, s.corners.len(), *s.corners.iter().max().unwrap()), ([100.0, 50.0, 20.0], 12 * 9, 65_535));
        // Lying on a side it is as high as it was wide.
        let s = solid(&model(block([0.0; 3], [100.0, 50.0, 20.0])), Some(down([1.0, 0.0, 0.0])), 1000).unwrap();
        assert!((s.size[2] - 100.0).abs() < 1e-6, "{:?}", s.size);
        // A finer one keeps its size, with fewer triangles.
        let fine: Vec<Tri> = (0..100).flat_map(|x| (0..100).flat_map(move |y| { let (x, y) = (x as f32, y as f32); let z = |x: f32, y: f32| ((x / 9.0).sin() + (y / 7.0).cos()) * 5.0; let p = |a: f32, b: f32| [a, b, z(a, b)]; [[p(x, y), p(x + 1.0, y), p(x, y + 1.0)], [p(x + 1.0, y), p(x + 1.0, y + 1.0), p(x, y + 1.0)]] })).collect();
        let s = solid(&model(fine), None, 2000).unwrap();
        assert!((500..=2000).contains(&(s.corners.len() / 9)), "{}", s.corners.len() / 9);
        assert!(solid(&model(Vec::new()), None, 1000).is_err());
    }

    #[test]
    fn the_shadow_of_a_model() {
        // An L, which leaves its corner free.
        let l = model([block([10.0, 10.0, 5.0], [70.0, 20.0, 15.0]), block([10.0, 10.0, 5.0], [20.0, 70.0, 15.0])].concat());
        let f = Arc::new(foot(&l, &AS_IS).unwrap());
        assert_eq!((f.size, f.middle, f.rings.len(), f.hull.len()), ([60.0, 60.0, 10.0], [40.0, 40.0, 5.0], 1, 5));
        assert!(f.rings[0].len() < 12, "{:?}", f.rings);
        let small = Arc::new(foot(&model(block([0.0; 3], [30.0, 30.0, 30.0])), &AS_IS).unwrap());
        let feet = [f, small];
        // In the free corner of the L the small one touches nothing.
        assert!(faults(&[item("l", [0.0; 2]), item("s", [8.0, 8.0])], &feet, &cc2()).none());
        assert_eq!(faults(&[item("l", [0.0; 2]), item("s", [-8.0, 8.0])], &feet, &cc2()).touch, [0, 1]);
        // At the edge, in the corner that must stay free, and too tall.
        assert!(faults(&[item("l", [97.0, 97.0]), item("s", [112.5, -90.0])], &feet, &cc2()).none());
        assert_eq!(faults(&[item("l", [99.0, 0.0]), item("s", [105.0, -112.0])], &feet, &cc2()).out, [0, 1]);
        assert_eq!(faults(&[item("l", [0.0; 2]), Item { scale: 900.0, ..item("s", [0.0; 2]) }], &feet, &cc2()).tall, [1]);
        // A ring has an outline inside too, and a part fits there.
        let ring = model([block([0.0; 3], [100.0, 10.0, 5.0]), block([0.0, 90.0, 0.0], [100.0, 100.0, 5.0]), block([0.0; 3], [10.0, 100.0, 5.0]), block([90.0, 0.0, 0.0], [100.0, 100.0, 5.0])].concat());
        let r = Arc::new(foot(&ring, &AS_IS).unwrap());
        assert_eq!(r.rings.len(), 2);
        assert!(faults(&[item("r", [0.0; 2]), item("s", [5.0, 5.0])], &[r, feet[1].clone()], &cc2()).none());
        // Thinner than a cell, and still there.
        assert_eq!(foot(&model(block([0.0; 3], [0.1, 40.0, 5.0])), &AS_IS).unwrap().rings.len(), 1);
        assert!(foot(&model(Vec::new()), &AS_IS).is_err());
    }

    #[test]
    fn a_model_lies_on_its_sides() {
        let m = model(block([0.0; 3], [10.0, 20.0, 50.0]));
        let s = sides(&m);
        assert_eq!(s.len(), 6);
        assert_eq!(s.iter().map(|s| s.area.round()).collect::<Vec<_>>(), [1000.0, 1000.0, 500.0, 500.0, 200.0, 200.0]);
        for (s, height) in s.iter().zip([10.0, 10.0, 20.0, 20.0, 50.0, 50.0]) {
            assert!(turns_only(&s.pose), "{:?}", s.pose);
            assert!((foot(&m, &s.pose).unwrap().size[2] - height).abs() < 1e-6);
        }
        // A leaning face lies flat too.
        let n = [0.6, 0.0, 0.8];
        let d = down(n);
        let to = tip(&d, n.map(|v| v as f32));
        assert!(turns_only(&d) && to[0].abs() < 1e-6 && to[1].abs() < 1e-6 && (to[2] + 1.0).abs() < 1e-6);
        // The top of a T is no side: its bar stands out beyond the foot's flanks.
        let t = model([block([-5.0, -5.0, 0.0], [5.0, 5.0, 40.0]), block([-20.0, -5.0, 40.0], [20.0, 5.0, 50.0])].concat());
        assert!(sides(&t).iter().all(|s| s.area >= 100.0 - 0.1));
    }

    #[test]
    fn parts_are_arranged() {
        let f = Arc::new(foot(&model(block([0.0; 3], [40.0, 25.0, 10.0])), &AS_IS).unwrap());
        let (mut items, feet): (Vec<_>, Vec<_>) = (0..12).map(|_| (item("a", [0.0; 2]), f.clone())).unzip();
        assert!(arrange(&mut items, &feet, &cc2(), 5.0, &[]).is_empty());
        assert!(faults(&items, &feet, &cc2()).none());
        for (n, a) in items.iter().enumerate() {
            for b in &items[..n] {
                let (a, b) = (a.reach(&f), b.reach(&f));
                let apart = (0..2).map(|k| (a[k][0] - b[k][1]).max(b[k][0] - a[k][1]).max(0.0)).map(|v| v * v).sum::<f64>().sqrt();
                assert!(apart >= 4.0, "{a:?} {b:?}");
            }
        }
        // More than the plate holds.
        let (mut items, feet): (Vec<_>, Vec<_>) = (0..200).map(|_| (item("a", [0.0; 2]), f.clone())).unzip();
        let began = std::time::Instant::now();
        let left = arrange(&mut items, &feet, &cc2(), 2.0, &[]);
        println!("200 parts: {:?}", began.elapsed());
        let n = 200 - left.len();
        assert!((48..70).contains(&n), "{n}");
        let f = faults(&items, &feet, &cc2());
        assert_eq!((f.touch, f.out), (Vec::new(), left));
        // One that fits only just, and one that does not.
        let one = |f: Arc<Foot>, gap| arrange(&mut [item("b", [0.0; 2])], &[f], &cc2(), gap, &[]).len();
        let big = Arc::new(foot(&model(block([0.0; 3], [255.0, 230.0, 10.0])), &AS_IS).unwrap());
        assert_eq!(one(big, 5.0), 0);
        let tall = Arc::new(foot(&model(block([0.0; 3], [10.0, 10.0, 300.0])), &AS_IS).unwrap());
        assert_eq!(one(tall, 5.0), 1);
        // The group lies in the middle and keeps away from the edges, even if there is little room.
        let ends = |items: &[Item], f: &Arc<Foot>| -> [[f64; 2]; 2] { let r = reach(items, &vec![f.clone(); items.len()]); [r[0], r[1]] };
        for (size, n, gap, least) in [([129.5, 109.4], 2, 5.0, 14.0), ([129.5, 109.4], 2, 24.0, 5.0), ([40.0, 40.0], 2, 12.0, 80.0), ([40.0, 40.0], 5, 5.0, 60.0), ([30.0, 20.0], 1, 5.0, 100.0), ([65.0, 65.0], 9, 5.0, 20.0), ([250.0, 200.0], 1, 5.0, 2.5)] {
            let f = Arc::new(foot(&model(block([0.0; 3], [size[0], size[1], 45.0])), &AS_IS).unwrap());
            let (mut items, feet): (Vec<_>, Vec<_>) = (0..n).map(|_| (item("d", [0.0; 2]), f.clone())).unzip();
            assert!(arrange(&mut items, &feet, &cc2(), gap, &[]).is_empty(), "{size:?}");
            assert!(faults(&items, &feet, &cc2()).none());
            for [a, b] in ends(&items, &f) {
                assert!((a + b).abs() <= 1.01 && a >= -128.0 + least && b <= 128.0 - least, "{size:?} {n}: {a} {b}");
            }
        }
        // What must stay free keeps a group from the middle; it stays as far away from that as from an edge.
        let half = Room::of(&json!({"printable_area": ["0x0", "200x0", "200x200", "0x200"], "printable_height": "200", "bed_exclude_area": ["0x0", "200x0", "200x90", "0x90"]})).unwrap();
        let f = Arc::new(foot(&model(block([0.0; 3], [60.0, 60.0, 5.0])), &AS_IS).unwrap());
        let mut items = [item("e", [0.0; 2]), item("e", [0.0; 2])];
        assert!(arrange(&mut items, &[f.clone(), f.clone()], &half, 5.0, &[]).is_empty());
        let r = ends(&items, &f);
        assert!((r[0][0] + r[0][1]).abs() <= 1.01 && (4.9..=6.1).contains(&r[1][0]), "{r:?}");
        // A new one finds its place without moving the others.
        let f = feet[0].clone();
        let mut items = vec![item("a", [3.3, -7.7]), item("a", [60.0, 60.0]), item("a", [0.0; 2])];
        assert!(arrange(&mut items, &[f.clone(), f.clone(), f.clone()], &cc2(), 5.0, &[0, 1]).is_empty());
        assert_eq!([items[0].at, items[1].at], [[3.3, -7.7], [60.0, 60.0]]);
        assert!(faults(&items, &[f.clone(), f.clone(), f], &cc2()).none());
    }

    #[test]
    fn the_file_holds_every_part_at_its_place() {
        let d = tempfile::tempdir().unwrap();
        let m = Arc::new(model(block([5.0, 5.0, -3.0], [15.0, 25.0, 47.0])));
        let lies = down([1.0, 0.0, 0.0]);
        let items = [item("x/A & <B>.stl", [-50.0, -40.0]), Item { pose: lies, scale: 50.0, turn: 90.0, ..item("x/A & <B>.stl", [60.0, 30.0]) }];
        let feet: Vec<_> = items.iter().map(|i| Arc::new(foot(&m, &i.pose).unwrap())).collect();
        let to = d.path().join("p.3mf");
        write(&to, &items, &feet, &|_| Ok(m.clone()), [128.0, 100.0]).unwrap();
        assert_eq!(made_for(&to), Some([128.0, 100.0]));
        let see = |p: &Path| -> Vec<[[f64; 2]; 3]> {
            load(p, "", Fill::default()).unwrap().parts.iter().map(|p| std::array::from_fn(|k| [p.tris.iter().flatten().map(|v| f64::from(v[k])).fold(f64::INFINITY, f64::min), p.tris.iter().flatten().map(|v| f64::from(v[k])).fold(f64::NEG_INFINITY, f64::max)].map(|v| (v * 100.0).round() / 100.0))).collect()
        };
        assert_eq!(see(&to), [[[73.0, 83.0], [50.0, 70.0], [0.0, 50.0]], [[183.0, 193.0], [117.5, 142.5], [0.0, 5.0]]]);
        assert_eq!(reach(&items, &feet).map(|r| r.map(f64::round)), [[-55.0, 65.0], [-50.0, 43.0], [0.0, 50.0]]);
        let other = d.path().join("q.3mf");
        moved(&to, &other, [-3.0, 5.0]).unwrap();
        assert_eq!(see(&other)[0], [[70.0, 80.0], [55.0, 75.0], [0.0, 50.0]]);
        assert_eq!(load(&other, "", Fill::default()).unwrap().parts[0].tris.len(), 12);
    }
}
