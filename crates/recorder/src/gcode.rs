//! Reads what a sliced file says about filament, and adds up its extrusion layer by layer.
use crate::bgcode;
use serde::{Deserialize, Serialize};
use std::io::{self, BufRead, BufReader, Read};

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct GcodeInfo {
    /// Slicer's own totals from the end of the file.
    pub slicer_mm: Option<f64>,
    pub slicer_g: Option<f64>,
    pub density: Option<f64>,
    pub diameter: Option<f64>,
    /// Net filament fed by the whole file, in mm.
    pub total_mm: f64,
    /// Filament fed when each layer began; index 0 is layer 1.
    pub layer_start_mm: Vec<f64>,
    #[serde(default)]
    pub time_s: Option<u64>,
    #[serde(default)]
    pub material: Option<String>,
    #[serde(default)]
    pub printer: Option<String>,
    #[serde(default)]
    pub nozzle: Option<f64>,
    #[serde(default)]
    pub slicer: Option<String>,
    /// How many different filaments the file really uses, if it says so.
    #[serde(default)]
    pub filaments: usize,
    /// The least and the most that the printed lines reach in X, Y and Z. The start code does not count.
    #[serde(default)]
    pub reach: Option<[[f64; 2]; 3]>,
    /// How it was read: files that were read an older way are read again.
    #[serde(default)]
    pub way: u8,
}

/// The way of reading that this version uses.
pub const WAY: u8 = 1;

impl GcodeInfo {
    /// Length of one layer (1-based) in mm of filament.
    pub fn layer_length(&self, layer: u64) -> Option<f64> {
        let i = usize::try_from(layer).ok()?.checked_sub(1)?;
        let end = self.layer_start_mm.get(i + 1).copied();
        Some(end.unwrap_or(self.total_mm) - self.layer_start_mm.get(i)?)
    }

    /// The layer being printed when `mm` of filament has been fed.
    pub fn layer_at(&self, mm: f64) -> u64 {
        self.layer_start_mm.partition_point(|s| *s <= mm).max(1) as u64
    }

    pub fn grams(&self) -> Option<f64> {
        match (self.density, self.total_mm > 0.0) {
            (Some(d), true) => Some(grams(self.total_mm, d, self.diameter.unwrap_or(1.75))),
            _ => self.slicer_g,
        }
    }

    /// Like `grams`. Where the file says nothing about its filament, `density` counts.
    pub fn grams_at(&self, density: f64) -> f64 {
        self.grams().unwrap_or_else(|| grams(self.total_mm, density, self.diameter.unwrap_or(1.75)))
    }

    /// Filament fed up to `mm` into `layer` (1-based).
    pub fn mm_into_layer(&self, layer: u64, mm: f64) -> Option<f64> {
        let i = usize::try_from(layer).ok()?.checked_sub(1)?;
        Some(self.layer_start_mm.get(i)? + mm)
    }

    /// Filament fed when a print stopped somewhere inside `layer` (1-based). Midpoint of that layer.
    pub fn mm_at_layer(&self, layer: u64) -> Option<f64> {
        let i = usize::try_from(layer).ok()?.checked_sub(1)?;
        let start = *self.layer_start_mm.get(i)?;
        let end = self
            .layer_start_mm
            .get(i + 1)
            .copied()
            .unwrap_or(self.total_mm);
        Some((start + end) / 2.0)
    }
}

pub fn grams(mm: f64, density: f64, diameter: f64) -> f64 {
    std::f64::consts::PI * (diameter / 2.0).powi(2) * mm / 1000.0 * density
}

/// More than any slicer writes. A damaged or malicious file must not fill the memory.
const MAX_LINE: u64 = 1 << 18;
const MAX_LAYERS: usize = 100_000;
const MAX_BYTES: u64 = 8 << 30;

/// Reads one line and keeps at most its first part. Returns its whole length, 0 at the end of the file.
pub fn next_line(r: &mut impl BufRead, buf: &mut Vec<u8>) -> io::Result<u64> {
    buf.clear();
    let mut length = r.by_ref().take(MAX_LINE).read_until(b'\n', buf)? as u64;
    if length == 0 {
        return Ok(0);
    }
    if buf.len() as u64 == MAX_LINE && !buf.ends_with(b"\n") {
        loop {
            let there = r.fill_buf()?;
            let (n, end) = match there.iter().position(|b| *b == b'\n') { Some(i) => (i + 1, true), None => (there.len(), there.is_empty()) };
            r.consume(n);
            length += n as u64;
            if end {
                break;
            }
        }
    }
    Ok(length)
}

/// Where a printer is that has read this many bytes of the file.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Place {
    pub byte: u64,
    pub mm: f64,
    pub layer: u32,
    /// Percent of the print, as the slicer has written it into the file.
    pub part: Option<u8>,
}

/// A sliced file, with what it has fed at each place in it.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct Track {
    pub info: GcodeInfo,
    places: Vec<Place>,
    /// Filament when each new percent began, and the byte.
    parts: Vec<Place>,
}

/// About so far apart are the places that are kept: a long print has some 100 MB.
const STEP: u64 = 2048;

impl Track {
    pub fn read(r: impl BufRead) -> io::Result<Track> {
        let (mut places, mut last): (Vec<Place>, Option<Place>) = (Vec::new(), None);
        let mut parts: Vec<Place> = Vec::new();
        let info = walk(r, &mut |p| {
            // Percent only grow, or they are not worth much.
            if p.part.is_some_and(|n| parts.last().is_none_or(|l| l.part.is_some_and(|l| n > l))) {
                parts.push(p);
            }
            if places.last().is_none_or(|l| p.byte - l.byte >= STEP || p.layer != l.layer) {
                // Where the layer before really ended.
                places.extend(last.filter(|l: &Place| l.layer != p.layer));
                places.push(p);
            }
            last = Some(p);
        })?;
        places.extend(last);
        Ok(Track { info, places, parts })
    }

    /// Filament and layer at a byte of the file.
    pub fn at(&self, byte: u64) -> (f64, u32) {
        let n = self.places.partition_point(|p| p.byte <= byte);
        let Some(a) = n.checked_sub(1).map(|i| self.places[i]) else { return (0.0, 0) };
        // After the last place only the end code follows.
        let Some(b) = self.places.get(n) else { return (self.info.total_mm, a.layer) };
        (a.mm + (b.mm - a.mm) * (byte - a.byte) as f64 / (b.byte - a.byte).max(1) as f64, a.layer)
    }

    /// Filament and layer for a printer that only tells whole percent. `within` is how far it is on the way
    /// to the next percent, from 0 to 1.
    pub fn at_part(&self, percent: u8, within: f64) -> (f64, u32) {
        let within = within.clamp(0.0, 1.0);
        let end = self.places.last().map_or(0, |p| p.byte);
        if self.parts.len() < 3 {
            // Without marks in the file, the printer tells its place in the file, rounded to the nearest percent.
            return self.at((end as f64 * ((f64::from(percent) - 0.5 + within) / 100.0).clamp(0.0, 1.0)) as u64);
        }
        let n = self.parts.partition_point(|p| p.part.is_some_and(|x| x <= percent));
        let from = n.checked_sub(1).map_or(0, |i| self.parts[i].byte);
        let to = self.parts.get(n).map_or(end, |p| p.byte);
        self.at(from + ((to.saturating_sub(from)) as f64 * within) as u64)
    }
}

pub fn analyse(r: impl BufRead) -> io::Result<GcodeInfo> {
    walk(r, &mut |_| {})
}

/// Goes through the file, and tells the place after each line that feeds, and at each new layer or percent.
/// Binary files are read as the text that they stand for.
fn walk(r: impl BufRead, tell: &mut dyn FnMut(Place)) -> io::Result<GcodeInfo> {
    let (first, rest) = bgcode::peek(r)?;
    let whole = io::Cursor::new(&first).chain(rest);
    if first == bgcode::MARK {
        walk_text(BufReader::with_capacity(1 << 16, bgcode::Text::new(whole)?), tell)
    } else {
        walk_text(whole, tell)
    }
}

fn walk_text(r: impl BufRead, tell: &mut dyn FnMut(Place)) -> io::Result<GcodeInfo> {
    let mut r = r.take(MAX_BYTES);
    let mut part = None;
    let mut info = GcodeInfo::default();
    let (mut relative_e, mut e_axis, mut net, mut high) = (false, 0.0f64, 0.0f64, 0.0f64);
    let mut explicit_layers = false;
    let mut buf = Vec::with_capacity(256);
    let mut bytes = 0;
    // Where the nozzle is, and what it reaches while it prints a layer.
    let (mut at, mut relative, mut reach) = ([f64::NAN; 3], false, [[f64::INFINITY, f64::NEG_INFINITY]; 3]);
    loop {
        let length = next_line(&mut r, &mut buf)?;
        if length == 0 {
            break;
        }
        bytes += length;
        let text = String::from_utf8_lossy(&buf);
        let line = text.trim();
        if let Some(comment) = line.strip_prefix(';') {
            let comment = comment.trim();
            // Fallback for files without the printer's own layer command.
            if (matches!(comment, "LAYER_CHANGE" | "CHANGE_LAYER") || cura_layer(comment)) && !explicit_layers && info.layer_start_mm.len() < MAX_LAYERS {
                info.layer_start_mm.push(high);
                tell(Place { byte: bytes, mm: high, layer: info.layer_start_mm.len() as u32, part });
            }
            read_comment(comment, &mut info);
            continue;
        }
        let code = line.split(';').next().unwrap_or("").trim();
        let mut words = code.split_ascii_whitespace();
        match words.next().unwrap_or("") {
            "G0" | "G1" | "G2" | "G3" => {
                let (from, mut feeds) = (at, None);
                for w in words {
                    let Some(v) = w.get(1..).and_then(|v| v.parse::<f64>().ok()) else { continue };
                    match w.as_bytes()[0] {
                        b'E' => feeds = Some(v),
                        k @ b'X'..=b'Z' => {
                            let a = &mut at[usize::from(k - b'X')];
                            *a = if relative { *a + v } else { v };
                        }
                        _ => {}
                    }
                }
                if let Some(e) = feeds {
                    let step = if relative_e { e } else { e - e_axis };
                    // Only lines, not the filament that is pushed back after a move.
                    if step > 0.0 && !info.layer_start_mm.is_empty() && from[..2] != at[..2] {
                        for (r, (a, b)) in reach.iter_mut().zip(from.iter().zip(at)) {
                            *r = [r[0].min(*a).min(b), r[1].max(*a).max(b)];
                        }
                    }
                    if !relative_e {
                        e_axis = e;
                    }
                    net += step;
                    high = high.max(net);
                    tell(Place { byte: bytes, mm: high, layer: info.layer_start_mm.len() as u32, part });
                }
            }
            "G92" => {
                if let Some(e) = word(words, 'E') {
                    e_axis = e;
                }
            }
            "M73" => {
                if let Some(p) = word(words, 'P').filter(|p| (0.0..=100.0).contains(p)) {
                    part = Some(p as u8);
                    tell(Place { byte: bytes, mm: high, layer: info.layer_start_mm.len() as u32, part });
                }
            }
            "G90" => relative = false,
            "G91" => relative = true,
            "M82" => relative_e = false,
            "M83" => relative_e = true,
            "SET_PRINT_STATS_INFO" => {
                let n = words.find_map(|w| w.strip_prefix("CURRENT_LAYER=")?.parse::<usize>().ok());
                if let Some(n) = n.filter(|n| (1..=MAX_LAYERS).contains(n)) {
                    if !explicit_layers {
                        explicit_layers = true;
                        info.layer_start_mm.clear();
                    }
                    while info.layer_start_mm.len() < n {
                        info.layer_start_mm.push(high);
                    }
                    tell(Place { byte: bytes, mm: high, layer: info.layer_start_mm.len() as u32, part });
                }
            }
            _ => {}
        }
    }
    info.total_mm = high;
    info.reach = Some(reach).filter(|r| r.iter().flatten().all(|v| v.is_finite()));
    info.way = WAY;
    Ok(info)
}

/// "LAYER:12", as Cura begins a layer. Its raft counts below zero.
fn cura_layer(c: &str) -> bool {
    c.strip_prefix("LAYER:").is_some_and(|n| n.parse::<i32>().is_ok())
}

fn word<'a>(mut words: impl Iterator<Item = &'a str>, letter: char) -> Option<f64> {
    words.find_map(|w| w.strip_prefix(letter)?.parse().ok())
}

/// "1d 2h 3m 4s" in seconds.
fn duration(s: &str) -> Option<u64> {
    let mut total = 0;
    for part in s.split_ascii_whitespace() {
        let n: f64 = part[..part.len() - part.chars().last()?.len_utf8()].parse().ok()?;
        total = u64::saturating_add(total, (n * match part.chars().last()? {
            'd' => 86400.0,
            'h' => 3600.0,
            'm' => 60.0,
            's' => 1.0,
            _ => return None,
        }) as u64);
    }
    (total > 0).then_some(total)
}

fn read_details(c: &str, info: &mut GcodeInfo) {
    if let Some(s) = c.strip_prefix("generated by ") {
        let s = s.split(" on ").next().unwrap_or(s).trim();
        info.slicer.get_or_insert_with(|| s.to_string());
    }
    // Bambu Studio only writes its name.
    if c.starts_with("BambuStudio ") {
        info.slicer.get_or_insert_with(|| c.trim().to_string());
    }
    // One line can hold two of these: "model printing time: 1h; total estimated time: 2h".
    for part in c.split(';') {
        let Some((k, v)) = part.split_once('=').or_else(|| part.split_once(':')) else {
            continue;
        };
        let v = v.trim();
        match k.trim() {
            "estimated printing time (normal mode)" | "total estimated time" => {
                info.time_s = info.time_s.or(duration(v))
            }
            // Cura writes seconds.
            "TIME" => info.time_s = info.time_s.or(v.parse::<f64>().ok().map(|n| n as u64)),
            "printer_model" | "TARGET_MACHINE.NAME" if !v.is_empty() => {
                info.printer = Some(v.trim_matches('"').to_string())
            }
            _ => {}
        }
    }
    let Some((k, v)) = c.split_once(" = ") else {
        return;
    };
    match k.trim() {
        "filament_type" => {
            info.material = v
                .split([';', ','])
                .map(|m| m.trim().trim_matches('"'))
                .find(|m| !m.is_empty())
                .map(String::from)
        }
        "nozzle_diameter" => {
            info.nozzle = v.split([';', ',']).find_map(|n| n.trim().parse().ok())
        }
        "filament used [g]" | "filament used [mm]" => {
            let n = v
                .split([',', ';'])
                .filter(|n| n.trim().parse::<f64>().is_ok_and(|n| n > 0.0))
                .count();
            info.filaments = info.filaments.max(n);
        }
        _ => {}
    }
}

fn read_comment(c: &str, info: &mut GcodeInfo) {
    // Moves carry many comments such as "TYPE:Outer wall"; the details are longer than that.
    read_details(c, info);
    let Some((key, value)) = c.split_once('=').or_else(|| c.split_once(':')) else {
        return;
    };
    let numbers = || {
        value
            .split([',', ';'])
            .filter_map(|v| v.trim().parse::<f64>().ok())
    };
    let slot = match key.trim() {
        "filament used [mm]" => &mut info.slicer_mm,
        "filament used [g]" => &mut info.slicer_g,
        "filament_density" => {
            info.density = info.density.or(numbers().find(|v| *v > 0.0));
            return;
        }
        "filament_diameter" => {
            info.diameter = info.diameter.or(numbers().find(|v| *v > 0.0));
            return;
        }
        _ => return,
    };
    if numbers().next().is_some() {
        *slot = Some(numbers().sum());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn run(s: &str) -> GcodeInfo {
        analyse(s.as_bytes()).unwrap()
    }

    #[test]
    fn a_malicious_file_cannot_fill_the_memory() {
        let mut f = b"M83\n;".to_vec();
        f.extend(vec![b'x'; 3 << 20]);
        f.extend(b"\nG1 E10\nSET_PRINT_STATS_INFO CURRENT_LAYER=999999\n; estimated printing time (normal mode) = 99999999999999999999d 99999999999999999999d\nG1 E5\n");
        let i = analyse(&f[..]).unwrap();
        assert_eq!((i.total_mm, i.layer_start_mm.len()), (15.0, 0));
        let mut buf = Vec::new();
        assert!(next_line(&mut &vec![b'y'; 1 << 20][..], &mut buf).unwrap() == 1 << 20 && buf.len() as u64 == MAX_LINE);
    }

    #[test]
    fn the_place_in_the_file_tells_filament_and_layer() {
        let mut f = String::from("M82\nG92 E0\nG1 X1 E3\n");
        let mut e = 3.0;
        for l in 0..5 {
            f += &format!(";LAYER:{l}\n");
            for n in 0..200 {
                e += 0.5;
                f += &format!("G1 X{}.000 Y{}.000 E{e:.5}\n", 100 + n % 100, 100 + l);
            }
        }
        f += "G1 E-2 ; the end\nM84\n";
        let t = Track::read(f.as_bytes()).unwrap();
        assert_eq!((t.info.total_mm, t.info.layer_start_mm.clone()), (503.0, vec![3.0, 103.0, 203.0, 303.0, 403.0]));
        assert!(t.places.len() < 30, "{}", t.places.len());
        // The same as when the file is read up to there.
        for cut in (0..f.len()).step_by(97) {
            let end = f[..cut].rfind('\n').map_or(0, |n| n + 1);
            let want = analyse(&f.as_bytes()[..end]).unwrap();
            let (mm, layer) = t.at(end as u64);
            assert!((mm - want.total_mm).abs() < 1.1, "{end}: {mm} {}", want.total_mm);
            assert_eq!(layer as usize, want.layer_start_mm.len(), "{end}");
        }
        assert_eq!((t.at(0), t.at(f.len() as u64)), ((0.0, 0), (503.0, 5)));
    }

    #[test]
    fn whole_percent_tell_filament_and_layer() {
        // The first fifth of the time feeds nothing, as when the printer heats up.
        let mut f = String::from("M83\nM73 P0 R50\n");
        for p in 0..100 {
            f += &format!("M73 P{p} R{}\n", 50 - p / 2);
            if p % 20 == 0 { f += ";LAYER_CHANGE\n" }
            for _ in 0..10 { f += if p < 20 { "G1 X1.000 Y2.0\n" } else { "G1 X1 E.100000\n" } }
        }
        f += "M73 P100 R0\nG1 E-1\n";
        let t = Track::read(f.as_bytes()).unwrap();
        assert_eq!(t.info.total_mm.round(), 80.0);
        for (p, within, mm, layer) in [(0, 0.0, 0.0, 0), (19, 0.9, 0.0, 1), (20, 0.0, 0.0, 1), (50, 0.0, 30.0, 3), (50, 0.5, 30.5, 3), (99, 1.0, 80.0, 5), (100, 1.0, 80.0, 5)] {
            let a = t.at_part(p, within);
            assert!((a.0 - mm).abs() < 0.3 && a.1 == layer, "{p} {within}: {a:?}");
        }
        // Without marks, by the place in the file.
        let t = Track::read(f.lines().filter(|l| !l.starts_with("M73")).collect::<Vec<_>>().join("\n").as_bytes()).unwrap();
        assert!((t.at_part(60, 0.5).0 - 40.0).abs() < 2.0, "{:?}", t.at_part(60, 0.5));
        assert_eq!(t.at_part(0, 0.0).0, 0.0);
    }

    #[test]
    fn relative_extrusion_with_retraction_and_layers() {
        let i = run("M83\nG1 X1 E5 ; purge\nSET_PRINT_STATS_INFO CURRENT_LAYER=1\nG1 X2 E10\nG1 E-0.8\nG1 E.8\nSET_PRINT_STATS_INFO CURRENT_LAYER=2\nG3 X1 I2 E20\nG1 E-30\n");
        assert_eq!(i.total_mm, 35.0);
        assert_eq!(i.layer_start_mm, vec![5.0, 15.0]);
        assert_eq!(i.mm_at_layer(1), Some(10.0));
        assert_eq!(i.mm_at_layer(2), Some(25.0));
        assert_eq!(i.mm_at_layer(0), None);
        assert_eq!(i.mm_at_layer(3), None);
    }

    #[test]
    fn absolute_extrusion_with_g92() {
        assert_eq!(run("M82\nG92 E0\nG1 E10\nG92 E0\nG1 E7\n").total_mm, 17.0);
    }

    #[test]
    fn layer_comment_is_used_only_without_the_layer_command() {
        assert_eq!(
            run("M83\n;LAYER_CHANGE\nG1 E1\n;LAYER_CHANGE\nG1 E1\n").layer_start_mm,
            vec![0.0, 1.0]
        );
        let both = run("M83\n;LAYER_CHANGE\nSET_PRINT_STATS_INFO CURRENT_LAYER=1\nG1 E1\n;LAYER_CHANGE\nSET_PRINT_STATS_INFO CURRENT_LAYER=2\nG1 E1\n");
        assert_eq!(both.layer_start_mm, vec![0.0, 1.0]);
    }

    #[test]
    fn footer_and_header_values() {
        let i = run("; filament_density: 1.26,1.25\n; filament_diameter: 1.75\n; filament used [mm] = 0.00, 916.48\n; filament used [g] = 0.00, 2.76\n; filament_density = 1.24;1.27\n");
        assert_eq!(
            (i.slicer_mm, i.slicer_g, i.density, i.diameter),
            (Some(916.48), Some(2.76), Some(1.26), Some(1.75))
        );
    }

    #[test]
    fn details_from_orca_and_elegoo_files() {
        let i = run("; generated by OrcaSlicer 2.3.1 on 2026-12-01 at 10:00:00\n; model printing time: 2h 1m 5s; total estimated time: 2h 8m 5s\n; filament used [g] = 12.5\n; estimated printing time (normal mode) = 2h 9m\n; filament_type = PLA;PETG\n; nozzle_diameter = 0.4\n; printer_model = Elegoo Centauri Carbon 2\n");
        assert_eq!(i.time_s, Some(7685));
        assert_eq!(i.material.as_deref(), Some("PLA"));
        assert_eq!(i.printer.as_deref(), Some("Elegoo Centauri Carbon 2"));
        assert_eq!(i.slicer.as_deref(), Some("OrcaSlicer 2.3.1"));
        assert_eq!((i.nozzle, i.filaments), (Some(0.4), 1));
        assert_eq!(duration("1d 2h 3m 4s"), Some(93784));
        assert_eq!(duration("soon"), None);
    }

    #[test]
    fn layer_length_and_layer_at() {
        let i = GcodeInfo { total_mm: 50.0, layer_start_mm: vec![5.0, 15.0, 30.0], ..Default::default() };
        assert_eq!((i.layer_length(1), i.layer_length(3), i.layer_length(4)), (Some(10.0), Some(20.0), None));
        assert_eq!((i.layer_at(0.0), i.layer_at(15.0), i.layer_at(49.0)), (1, 2, 3));
    }

    #[test]
    fn grams_matches_the_known_pla_figure() {
        let i = GcodeInfo { total_mm: 1000.0, ..Default::default() };
        assert!(i.grams().is_none() && (i.grams_at(1.24) - 2.98).abs() < 0.01);
        assert!((grams(1000.0, 1.24, 1.75) - 2.983).abs() < 0.001);
    }
}
