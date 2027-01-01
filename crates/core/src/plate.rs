//! Does a print fit on the plate of a printer, and what helps if it does not?
use serde::Serialize;
use serde_json::Value;

/// Sizes in files are rounded.
const SLACK: f64 = 0.05;
/// So much smaller than the plate a print must be: at its very edge slicers see a clash with the start code.
const RIM: f64 = 0.5;
/// A sliced file tells the middle of its lines, and a wipe may go to the very edge.
const EDGE: f64 = 1.0;

/// Where a printer can print, in mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Room {
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub height: f64,
    /// A part of the plate that must stay free, such as the place where the nozzle is wiped.
    taken: Option<[[f64; 2]; 2]>,
    round: bool,
}

/// Why a print does not fit, and what would help. Lengths in mm.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Trouble {
    /// Of the part that does not fit.
    pub size: [f64; 3],
    pub room: [f64; 3],
    /// It is small enough, but this sliced file puts it beside the plate.
    pub beside: bool,
    /// Turned on the plate by so many degrees it fits as it is.
    pub turn: Option<u32>,
    /// It is only too tall: lying on a side it would fit.
    pub lay: bool,
    /// The largest size that fits without turning it, in percent.
    pub scale: u32,
}

/// Corners such as `0x0`, in a list or in one text.
fn corners(v: &Value) -> Vec<[f64; 2]> {
    let one = |t: &str| t.split_once('x').and_then(|(x, y)| Some([x.trim().parse().ok()?, y.trim().parse().ok()?]));
    match v {
        Value::Array(a) => a.iter().filter_map(|c| one(c.as_str()?)).collect(),
        Value::String(s) => s.split(',').filter_map(one).collect(),
        _ => Vec::new(),
    }
}

fn frame(c: &[[f64; 2]]) -> Option<[[f64; 2]; 2]> {
    let side = |k: usize| c.iter().map(|p| p[k]).reduce(f64::min).zip(c.iter().map(|p| p[k]).reduce(f64::max)).map(|(a, b)| [a, b]);
    Some([side(0)?, side(1)?]).filter(|[x, y]| x[1] > x[0] && y[1] > y[0])
}

impl Room {
    /// From the printer settings of a slicer.
    pub fn of(machine: &Value) -> Option<Room> {
        let (area, height) = if machine["printable_area"].is_null() { ("bed_shape", "max_print_height") } else { ("printable_area", "printable_height") };
        let all = corners(&machine[area]);
        let [x, y] = frame(&all)?;
        let number = |v: &Value| v.as_f64().or_else(|| v.as_str().or_else(|| v[0].as_str())?.trim().parse().ok());
        let height = number(&machine[height]).filter(|h| *h > 0.0)?;
        Some(Room { x, y, height, taken: frame(&corners(&machine["bed_exclude_area"])), round: all.len() > 8 })
    }

    pub fn from(x: [f64; 2], y: [f64; 2], height: f64) -> Room {
        Room { x, y, height, taken: None, round: false }
    }

    pub fn middle(&self) -> [f64; 2] {
        [(self.x[0] + self.x[1]) / 2.0, (self.y[0] + self.y[1]) / 2.0]
    }

    pub fn is_round(&self) -> bool {
        self.round
    }

    /// The part that must stay free, seen from the middle of the plate.
    pub fn blocked(&self) -> Option<[[f64; 2]; 2]> {
        let m = self.middle();
        self.taken.map(|t| [t[0].map(|v| v - m[0]), t[1].map(|v| v - m[1])])
    }

    pub fn size(&self) -> [f64; 3] {
        [self.x[1] - self.x[0], self.y[1] - self.y[0], self.height]
    }

    /// The largest free rectangles: the whole plate, or those around the part that is taken.
    fn free(&self) -> Vec<[f64; 2]> {
        let [w, d, _] = self.size();
        match self.taken {
            None => vec![[w, d]],
            Some([x, y]) => [[x[0] - self.x[0], d], [self.x[1] - x[1], d], [w, y[0] - self.y[0]], [w, self.y[1] - y[1]]].into_iter().filter(|r| r[0] > 0.0 && r[1] > 0.0).collect(),
        }
    }

    /// The same around the middle of the plate, where slicers put a single part.
    fn central(&self) -> Vec<[f64; 2]> {
        let [w, d, _] = self.size();
        let far = |r: [f64; 2], to: [f64; 2]| { let m = (to[0] + to[1]) / 2.0; 2.0 * (r[0] - m).max(m - r[1]) };
        match self.taken {
            None => vec![[w, d]],
            Some([x, y]) => [[far(x, self.x), d], [w, far(y, self.y)]].into_iter().filter(|r| r[0] > 0.0 && r[1] > 0.0).collect(),
        }
    }

    /// Whether a shape in the middle of the plate, turned by the angle of this sine and cosine, stays off a part of it.
    fn clear(&self, w: f64, d: f64, s: f64, c: f64, [x, y]: [[f64; 2]; 2]) -> bool {
        let middle = [(self.x[0] + self.x[1]) / 2.0, (self.y[0] + self.y[1]) / 2.0];
        // Seen along a side of the shape, all corners of the other part lie on one side beyond it.
        let beyond = |along: [f64; 2], half: f64| {
            let all = [[x[0], y[0]], [x[1], y[0]], [x[0], y[1]], [x[1], y[1]]].map(|p| (p[0] - middle[0]) * along[0] + (p[1] - middle[1]) * along[1]);
            all.iter().all(|v| *v >= half) || all.iter().all(|v| *v <= -half)
        };
        beyond([c, s], w / 2.0) || beyond([-s, c], d / 2.0)
    }

    pub fn takes(&self, [w, d, h]: [f64; 3]) -> bool {
        // On a round plate only the outline tells for sure; the obvious cases are enough.
        h <= self.height + SLACK && self.free().iter().any(|r| w <= r[0] - RIM + SLACK && d <= r[1] - RIM + SLACK)
    }

    /// `parts` are the sizes of what lies on the plate, each of which can be put anywhere.
    pub fn check(&self, parts: &[[f64; 3]]) -> Option<Trouble> {
        let size = *parts.iter().find(|p| !self.takes(**p))?;
        let [w, d, h] = size;
        let turned = |a: u32| {
            let (s, c) = f64::from(a).to_radians().sin_cos();
            let over = [w * c.abs() + d * s.abs(), w * s.abs() + d * c.abs(), h];
            // A bar across the plate leaves its corners free.
            self.takes(over) || Room { taken: None, ..self.clone() }.takes(over) && self.taken.is_some_and(|t| self.clear(w, d, s, c, t))
        };
        // A quarter turn and a diagonal are easy to see; else the smallest turn that does it.
        let turn = if self.round { None } else { [90, 45, 135].into_iter().chain((1..36).map(|n| n * 5)).find(|a| turned(*a)) };
        let lay = turn.is_none() && h > self.height + SLACK && [[h, d, w], [w, h, d], [d, h, w], [h, w, d]].into_iter().any(|p| self.takes(p));
        let scale = self.central().iter().map(|r| ((r[0] - RIM) / w).min((r[1] - RIM) / d).min(self.height / h)).fold(0.0, f64::max);
        Some(Trouble { size, room: self.size(), beside: false, turn, lay, scale: ((scale * 100.0 + 1e-6).floor() as u32).clamp(1, 100) })
    }

    /// The same for a sliced file, which says where on the plate it prints.
    pub fn check_reach(&self, reach: &[[f64; 2]; 3]) -> Option<Trouble> {
        let size: [f64; 3] = std::array::from_fn(|k| reach[k][1] - if k == 2 { 0.0 } else { reach[k][0] });
        let less = [size[0] - 2.0 * EDGE, size[1] - 2.0 * EDGE, size[2] - EDGE];
        let whole = Room { taken: None, ..self.clone() };
        if let Some(t) = whole.check(&[less]) {
            return Some(Trouble { size, ..t });
        }
        let out = |r: [f64; 2], to: [f64; 2]| r[0] < to[0] - EDGE || r[1] > to[1] + EDGE;
        (out(reach[0], self.x) || out(reach[1], self.y)).then(|| Trouble { size, room: self.size(), beside: true, turn: None, lay: false, scale: 100 })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    fn cc2() -> Room {
        Room::of(&json!({"printable_area": ["0x0", "256x0", "256x256", "0x256"], "printable_height": "256", "bed_exclude_area": ["246x0", "256x0", "256x20", "246x20"]})).unwrap()
    }

    #[test]
    fn plates_of_all_slicers() {
        assert_eq!(cc2().size(), [256.0; 3]);
        let mk4 = Room::of(&json!({"bed_shape": "0x0,250x0,250x210,0x210", "max_print_height": "220"})).unwrap();
        assert_eq!(mk4.size(), [250.0, 210.0, 220.0]);
        let round: Vec<String> = (0..60).map(|i| { let (s, c) = (f64::from(i) * 0.1047198).sin_cos(); format!("{}x{}", 100.0 * c, 100.0 * s) }).collect();
        let delta = Room::of(&json!({"printable_area": round, "printable_height": "300"})).unwrap();
        assert!(delta.round && delta.takes([190.0, 190.0, 290.0]) && !delta.takes([210.0, 10.0, 10.0]));
        assert_eq!(Room::of(&json!({"printable_area": ["0x0"]})), None);
        assert_eq!(Room::of(&json!({"printer_model": "X"})), None);
    }

    #[test]
    fn what_helps() {
        let r = cc2();
        assert_eq!(r.check(&[[255.5, 235.5, 256.0], [245.0, 255.0, 10.0]]), None);
        // The corner where the nozzle is wiped is in the way.
        assert_eq!(r.check(&[[250.0, 250.0, 10.0]]).unwrap().scale, 94);
        assert_eq!(r.check(&[[256.0, 20.0, 10.0]]).unwrap().scale, 99);
        let long = r.check(&[[10.0; 3], [320.0, 40.0, 10.0]]).unwrap();
        assert_eq!((long.size, long.turn, long.lay, long.scale), ([320.0, 40.0, 10.0], Some(45), false, 79));
        let tall = r.check(&[[60.0, 60.0, 300.0]]).unwrap();
        assert_eq!((tall.turn, tall.lay, tall.scale), (None, false, 85));
        let big = r.check(&[[400.0, 300.0, 500.0]]).unwrap();
        assert_eq!((big.turn, big.lay, big.scale), (None, false, 51));
        let narrow = Room::from([0.0, 200.0], [0.0, 300.0], 100.0);
        assert_eq!(narrow.check(&[[250.0, 100.0, 50.0]]).unwrap().turn, Some(90));
        let tall = narrow.check(&[[60.0, 60.0, 150.0]]).unwrap();
        assert_eq!((tall.turn, tall.lay, tall.scale), (None, true, 66));
    }

    #[test]
    fn sliced_files() {
        let r = cc2();
        assert_eq!(r.check_reach(&[[-0.4, 256.3], [5.0, 250.0], [0.2, 256.0]]), None);
        assert!(r.check_reach(&[[150.0, 300.0], [100.0, 120.0], [0.2, 20.0]]).unwrap().beside);
        let t = r.check_reach(&[[10.0, 310.0], [100.0, 120.0], [0.2, 20.0]]).unwrap();
        assert!(!t.beside && t.size[0] == 300.0 && t.scale == 85);
    }
}
