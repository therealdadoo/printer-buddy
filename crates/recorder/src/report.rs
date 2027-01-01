//! Replays a recording and states what it proves about the printer.
use crate::gcode::{self, grams, GcodeInfo};
use crate::protocol;
use crate::tracker::{Event, Job, Kind, LayerStart, Time, Tracker};
use chrono::DateTime;
use serde_json::Value;
use std::collections::HashMap;
use std::fmt::Write as _;
use std::io::{self, BufRead, BufReader};
use std::path::Path;

const PLA_DENSITY: f64 = 1.24;
const DIAMETER: f64 = 1.75;

#[derive(Default)]
struct Data {
    tracker: Tracker,
    events: Vec<Event>,
    weighs: Vec<(Time, f64)>,
    swaps: Vec<Time>,
    notes: Vec<(Time, String)>,
    gaps: Vec<(Time, Option<Time>)>,
    /// By the print's position in the recording.
    gcode: HashMap<usize, GcodeInfo>,
    planned_g: HashMap<String, f64>,
    filament_used_seen: bool,
    e_seen: bool,
    messages: usize,
    unreadable: usize,
    firmware: Option<String>,
}

fn load(path: &Path) -> io::Result<Data> {
    let mut d = Data::default();
    for line in BufReader::new(std::fs::File::open(path)?).split(b'\n') {
        let line = line?;
        if line.iter().all(u8::is_ascii_whitespace) {
            continue;
        }
        let Some((t, kind, data)) = parse(&line) else {
            d.unreadable += 1;
            continue;
        };
        match kind.as_str() {
            "msg" => {
                d.messages += 1;
                let r = &data["result"];
                d.filament_used_seen |= r["print_status"]["filament_used"]
                    .as_f64()
                    .is_some_and(|v| v > 0.0);
                d.e_seen |=
                    r["gcode_move_inf"]["e"].is_number() || r["gcode_move"]["extruder"].is_number();
                if data["method"] == protocol::GET_ATTRIBUTES {
                    let v = &r["software_version"];
                    d.firmware = v["ota_version"]
                        .as_str()
                        .or(v.as_str())
                        .map(String::from)
                        .or(d.firmware.take());
                }
                if data["method"] == protocol::GET_FILE_DETAIL {
                    if let (Some(f), Some(g)) =
                        (r["filename"].as_str(), r["total_filament_used"].as_f64())
                    {
                        d.planned_g.insert(f.to_string(), g);
                    }
                }
                d.events.extend(d.tracker.apply(t, &data));
            }
            "weigh" => d.weighs.extend(data["grams"].as_f64().map(|g| (t, g))),
            "swap" => d.swaps.push(t),
            "note" => {
                let text = data["text"].as_str().unwrap_or("").to_string();
                let before = text.strip_prefix("before ").and_then(|g| {
                    let g = g.trim().trim_end_matches('g').trim().replace(',', ".");
                    g.parse::<f64>().ok()
                });
                if let (Some(g), Some(job)) = (before, d.tracker.jobs.last()) {
                    // Filed under the moment before that print, whenever it was typed.
                    d.weighs
                        .push((job.start - chrono::Duration::milliseconds(1), g));
                }
                d.notes.push((t, text));
            }
            "disconnected" => d.gaps.push((t, None)),
            "connected" => {
                if let Some((_, end @ None)) = d.gaps.last_mut() {
                    *end = Some(t);
                }
            }
            "gcode" => {
                if let (Some(n), Ok(info)) = (
                    data["job"].as_u64(),
                    serde_json::from_value(data["info"].clone()),
                ) {
                    d.gcode.insert(n as usize, info);
                }
            }
            _ => {}
        }
    }
    d.weighs.sort_by_key(|(t, _)| *t);
    Ok(d)
}

fn parse(line: &[u8]) -> Option<(Time, String, Value)> {
    let mut v: Value = serde_json::from_slice(line).ok()?;
    let t = DateTime::parse_from_rfc3339(v["t"].as_str()?).ok()?;
    Some((t, v["kind"].as_str()?.to_string(), v["data"].take()))
}

/// Grams used by one print, by each method. A method that lacks data is `None`.
#[derive(Clone, Copy, Default)]
struct Usage {
    counter: Option<f64>,
    position: Option<f64>,
    layer_position: Option<f64>,
    gcode: Option<f64>,
    planned: Option<f64>,
}

const METHODS: [(&str, fn(&Usage) -> Option<f64>); 5] = [
    ("Live filament counter", |u| u.counter),
    ("Extruder position", |u| u.position),
    ("Layer plus position", |u| u.layer_position),
    ("G-code up to last layer", |u| u.gcode),
    ("Slicer estimate", |u| u.planned),
];

impl Data {
    /// Uses a copy of the sliced file next to the recording when the printer did not provide it.
    fn find_gcode_beside(&mut self, recording: &Path) {
        for (n, job) in self.tracker.jobs.iter().enumerate() {
            let name = job.file.as_deref().and_then(|f| Path::new(f).file_name());
            let (Some(name), false) = (name, self.gcode.contains_key(&n)) else {
                continue;
            };
            if let Ok(f) = std::fs::File::open(recording.with_file_name(name)) {
                if let Ok(info) = gcode::analyse(BufReader::new(f)) {
                    self.gcode.insert(n, info);
                }
            }
        }
    }

    fn usage(&self, n: usize, job: &Job) -> Usage {
        let info = self.gcode.get(&n);
        let density = info.and_then(|i| i.density).unwrap_or(PLA_DENSITY);
        let diameter = info.and_then(|i| i.diameter).unwrap_or(DIAMETER);
        let g = |mm: f64| grams(mm, density, diameter);
        let completed = job.result == Some("completed");
        Usage {
            counter: job.counter_mm.filter(|_| self.filament_used_seen).map(g),
            position: job.e_mm.map(g),
            layer_position: info
                .zip(job.in_layer_mm())
                .and_then(|(i, mm)| i.mm_into_layer(job.layer, mm))
                // A finished print used the whole file, whatever was seen last.
                .filter(|_| !completed)
                .map(g),
            gcode: info
                .and_then(|i| {
                    if completed {
                        Some(i.total_mm)
                    } else {
                        i.mm_at_layer(job.layer)
                    }
                })
                .map(g),
            // An estimate covers a whole print, so it says nothing about a stopped one.
            planned: info
                .and_then(|i| i.slicer_g)
                .or_else(|| self.planned_g.get(job.file.as_deref()?).copied())
                .filter(|_| completed),
        }
    }
}

pub fn build(path: &Path) -> io::Result<String> {
    let mut d = load(path)?;
    d.find_gcode_beside(path);
    let mut o = String::new();
    let _ = write_report(&d, &mut o);
    Ok(o)
}

fn clock(t: &Time) -> String {
    t.format("%Y-%m-%d %H:%M:%S").to_string()
}

fn show(v: Option<f64>) -> String {
    v.map_or("no data".into(), |v| format!("{v:.1} g"))
}

fn write_report(d: &Data, o: &mut String) -> std::fmt::Result {
    writeln!(o, "CENTAURI CARBON 2 TEST REPORT")?;
    writeln!(o, "Printer messages recorded: {}", d.messages)?;
    writeln!(
        o,
        "Firmware: {}",
        d.firmware.as_deref().unwrap_or("not reported")
    )?;
    if d.unreadable > 0 {
        writeln!(o, "Lines that could not be read: {}", d.unreadable)?;
    }

    writeln!(o, "\nFINDINGS")?;
    let printed = !d.tracker.jobs.is_empty();
    let seen = |yes: bool| match (yes, printed) {
        (true, _) => "YES",
        (false, true) => "NO",
        (false, false) => "NOT TESTED (no print recorded)",
    };
    writeln!(
        o,
        "Live filament counter sent during prints:  {}",
        seen(d.filament_used_seen)
    )?;
    writeln!(
        o,
        "Extruder position sent during prints:      {}",
        seen(d.e_seen && printed)
    )?;
    let outs: Vec<&Event> = d
        .events
        .iter()
        .filter(|e| e.kind == Kind::FilamentOut && e.in_job)
        .collect();
    writeln!(
        o,
        "Runouts seen by the sensor while printing: {}",
        outs.len()
    )?;
    let alarms: Vec<&Event> = d
        .events
        .iter()
        .filter(|e| e.kind == Kind::Exception)
        .collect();
    if alarms.is_empty() {
        writeln!(o, "Alarm codes:                               none")?;
    }
    for a in &alarms {
        writeln!(o, "  {}  {}", clock(&a.t), a.text)?;
    }

    writeln!(o, "\nPRINTS")?;
    if !printed {
        writeln!(o, "None recorded.")?;
    }
    for (n, j) in d.tracker.jobs.iter().enumerate() {
        writeln!(o, "{}. {}", n + 1, j.file.as_deref().unwrap_or("(unnamed)"))?;
        let end = j.end.as_ref().map_or("still running".into(), clock);
        writeln!(
            o,
            "   {} to {end}; {}",
            clock(&j.start),
            j.result.unwrap_or("result unknown")
        )?;
        writeln!(
            o,
            "   Last layer {}{}; runouts: {}",
            j.layer,
            match j.total_layer {
                0 => String::new(),
                n => format!(" of {n}"),
            },
            j.runouts
        )?;
        let u = d.usage(n, j);
        for (name, get) in METHODS {
            writeln!(o, "   {name:<26}{}", show(get(&u)))?;
        }
        if j.partial {
            writeln!(
                o,
                "   Recording began after this print started; position covers only the recorded part."
            )?;
        }
        if !d.gcode.contains_key(&n) {
            writeln!(
                o,
                "   G-code not available; grams assume PLA ({PLA_DENSITY} g/cm3, {DIAMETER} mm)."
            )?;
        }
        for (a, b) in d
            .gaps
            .iter()
            .filter(|(a, _)| *a > j.start && j.end.is_none_or(|e| *a < e))
        {
            let until = b.as_ref().map_or("the end".into(), clock);
            writeln!(o, "   Connection lost from {} to {until}.", clock(a))?;
        }
    }

    if !outs.is_empty() {
        writeln!(o, "\nAROUND EACH RUNOUT")?;
        for out in outs {
            let from = out.t - chrono::Duration::seconds(60);
            let to = d
                .events
                .iter()
                .find(|e| e.t > out.t && (e.kind == Kind::JobEnd || e.text.contains("2075")))
                .map_or(out.t + chrono::Duration::minutes(10), |e| e.t);
            for e in d.events.iter().filter(|e| e.t >= from && e.t <= to) {
                let mm = |v: Option<f64>| v.map_or("-".into(), |v| format!("{v:.0}"));
                let (c, p) = (
                    mm(e.counter_mm.filter(|_| d.filament_used_seen)),
                    mm(e.e_mm),
                );
                writeln!(
                    o,
                    "  {}  layer {:<5} counter {c} mm, position {p} mm  {}",
                    clock(&e.t),
                    e.layer,
                    e.text
                )?;
            }
            writeln!(o)?;
        }
    }

    write_tracking(d, o)?;
    write_accuracy(d, o)?;

    if !d.notes.is_empty() {
        writeln!(o, "\nYOUR NOTES")?;
        for (t, n) in &d.notes {
            writeln!(o, "  {}  {n}", clock(t))?;
        }
    }
    Ok(())
}

/// Checks the live readings against the sliced file at every layer change. Needs no scale, and works
/// for a print that was joined partway through.
fn write_tracking(d: &Data, o: &mut String) -> std::fmt::Result {
    writeln!(o, "\nLIVE READINGS AGAINST THE SLICED FILE")?;
    let mut any = false;
    for (n, j) in d.tracker.jobs.iter().enumerate() {
        let Some(info) = d.gcode.get(&n) else {
            continue;
        };
        let g = |mm: f64| {
            grams(
                mm,
                info.density.unwrap_or(PLA_DENSITY),
                info.diameter.unwrap_or(DIAMETER),
            )
        };
        type Get = fn(&LayerStart) -> Option<f64>;
        let live: [(&str, Get); 2] = [
            ("Live filament counter", |l| l.counter_mm),
            ("Extruder position", |l| l.e_mm),
        ];
        for (name, get) in live {
            if name.starts_with("Live") && !d.filament_used_seen {
                continue;
            }
            // (layer, live, sliced file)
            let at: Vec<(u64, f64, f64)> = j
                .layer_starts
                .iter()
                .filter_map(|l| {
                    let i = usize::try_from(l.layer).ok()?.checked_sub(1)?;
                    Some((l.layer, get(l)?, *info.layer_start_mm.get(i)?))
                })
                .collect();
            let (Some(a), Some(b)) = (at.first(), at.last()) else {
                continue;
            };
            let (seen, sliced) = (b.1 - a.1, b.2 - a.2);
            if at.len() < 5 || sliced <= 0.0 {
                continue;
            }
            any = true;
            let drift = at
                .iter()
                .map(|x| ((x.1 - a.1) - (x.2 - a.2)).abs())
                .fold(0.0, f64::max);
            let percent = ((seen - sliced) / sliced * 1000.0).round() / 10.0 + 0.0;
            writeln!(
                o,
                "{}. {name}, layers {} to {} ({} layer changes)",
                n + 1,
                a.0,
                b.0,
                at.len()
            )?;
            writeln!(
                o,
                "   live {:.1} g, sliced file {:.1} g  {percent:+.1}%; largest difference on the way {:.1} g",
                g(seen),
                g(sliced),
                g(drift)
            )?;
        }
    }
    if !any {
        writeln!(o, "Needs the sliced file and at least five layer changes.")?;
    }
    Ok(())
}

fn write_accuracy(d: &Data, o: &mut String) -> std::fmt::Result {
    writeln!(o, "\nACCURACY AGAINST YOUR SCALE")?;
    if d.weighs.len() < 2 {
        return writeln!(
            o,
            "Needs at least two weights, one from before a print and one from after it."
        );
    }
    // Per method: (weighed, counted) for each usable pair.
    let mut history: [Vec<(f64, f64)>; 5] = Default::default();
    for pair in d.weighs.windows(2) {
        let ((a, before), (b, after)) = (pair[0], pair[1]);
        let used = before - after;
        writeln!(o, "{} to {}: scale says {used:.1} g", clock(&a), clock(&b))?;
        let overlaps = |j: &&(usize, &Job)| j.1.start < b && j.1.end.is_none_or(|e| e > a);
        let all: Vec<(usize, &Job)> = d.tracker.jobs.iter().enumerate().collect();
        let jobs: Vec<&(usize, &Job)> = all.iter().filter(overlaps).collect();
        let problem = if d.swaps.iter().any(|s| *s > a && *s < b) {
            Some("the spool was changed in between")
        } else if jobs.is_empty() {
            Some("no print in between")
        } else if jobs
            .iter()
            .any(|(_, j)| j.start < a || j.end.is_none_or(|e| e > b))
        {
            Some("a print was not fully covered")
        } else if used <= 0.0 {
            Some("the weight did not go down; check the two readings")
        } else {
            None
        };
        if let Some(p) = problem {
            writeln!(o, "  Not compared: {p}.")?;
            continue;
        }
        for (m, (name, get)) in METHODS.iter().enumerate() {
            let total: Option<f64> = jobs
                .iter()
                .map(|(n, j)| {
                    let mut u = d.usage(*n, j);
                    if j.partial {
                        // Unlike the counter, the position has no zero at the start of the print.
                        u.position = None;
                    }
                    get(&u)
                })
                .sum();
            let Some(total) = total.filter(|t| *t > 0.0) else {
                writeln!(o, "  {name:<26}no data")?;
                continue;
            };
            // Rounded first, so that a tiny negative error does not print as "-0.0".
            let error = |v: f64| ((v - used) / used * 1000.0).round() / 10.0 + 0.0;
            write!(o, "  {name:<26}{total:>7.1} g  {:+.1}%", error(total))?;
            // Correct with earlier weigh-ins only, as the app will.
            let (w, c) = history[m]
                .iter()
                .fold((0.0, 0.0), |s, x| (s.0 + x.0, s.1 + x.1));
            if c > 0.0 {
                write!(o, "  after correction {:+.1}%", error(total * w / c))?;
            }
            writeln!(o)?;
            history[m].push((used, total));
        }
        if used < 50.0 {
            writeln!(
                o,
                "  Small amount: 1 g on the scale is {:.1}% here.",
                100.0 / used
            )?;
        }
    }
    writeln!(o, "Target: within 5% before correction and 2% after.")
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Log(String, i64);
    impl Log {
        fn add(&mut self, kind: &str, data: Value) -> &mut Self {
            self.1 += 60;
            let t = DateTime::from_timestamp(1_800_000_000 + self.1, 0)
                .unwrap()
                .to_rfc3339();
            self.0 += &format!("{}\n", json!({"t": t, "kind": kind, "data": data}));
            self
        }
        fn msg(&mut self, r: Value) -> &mut Self {
            self.add("msg", json!({"method": 6000, "result": r}))
        }
        /// A print whose counter says `mm`; 1000 mm is 2.983 g.
        fn print(&mut self, n: usize, id: &str, mm: f64) -> &mut Self {
            self.msg(json!({"machine_status": {"status": 1}, "extruder": {"filament_detected": 1}}))
                .msg(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"uuid": id, "filename": "a.gcode", "filament_used": 0}}))
                .msg(json!({"print_status": {"current_layer": 2, "filament_used": mm, "progress": 100}}))
                .msg(json!({"machine_status": {"status": 1}}))
                .add("gcode", json!({"job": n, "info": {"slicer_mm": mm, "slicer_g": 1.0, "density": 1.24, "diameter": 1.75, "total_mm": mm, "layer_start_mm": [0.0, mm / 2.0]}}))
        }
        fn report(&self) -> String {
            let f = tempfile::NamedTempFile::new().unwrap();
            std::fs::write(f.path(), &self.0).unwrap();
            build(f.path()).unwrap()
        }
    }

    fn line<'a>(r: &'a str, section: &str, name: &str) -> Vec<&'a str> {
        r.split(section)
            .nth(1)
            .unwrap()
            .lines()
            .filter(|l| l.contains(name))
            .collect()
    }

    #[test]
    fn errors_before_and_after_correction() {
        let mut l = Log(String::new(), 0);
        l.add("weigh", json!({"grams": 1200.0}))
            .print(0, "a", 33_526.0)
            .add("weigh", json!({"grams": 1100.0}));
        l.print(1, "b", 67_052.0)
            .add("weigh", json!({"grams": 900.0}));
        let r = l.report();
        let c = line(&r, "ACCURACY", "Live filament counter");
        assert!(
            c[0].contains("100.0 g  +0.0%") && !c[0].contains("after"),
            "{r}"
        );
        assert!(
            c[1].contains("200.0 g  +0.0%  after correction +0.0%"),
            "{r}"
        );
        assert!(r.contains("Live filament counter sent during prints:  YES"));
    }

    #[test]
    fn a_swap_or_missing_print_is_not_compared() {
        let mut l = Log(String::new(), 0);
        l.add("weigh", json!({"grams": 1200.0}))
            .print(0, "a", 1000.0)
            .add("swap", json!({}));
        l.add("weigh", json!({"grams": 1100.0}))
            .add("weigh", json!({"grams": 1090.0}));
        let r = l.report();
        assert!(
            r.contains("Not compared: the spool was changed in between."),
            "{r}"
        );
        assert!(r.contains("Not compared: no print in between."), "{r}");
    }

    #[test]
    fn a_stopped_print_uses_the_layer_it_reached() {
        let mut l = Log(String::new(), 0);
        l.add("weigh", json!({"grams": 500.0}));
        l.msg(json!({"machine_status": {"status": 1}}))
            .msg(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"uuid": "a", "filename": "a.gcode", "current_layer": 1}}))
            .msg(json!({"machine_status": {"sub_status": 2504}}))
            .msg(json!({"machine_status": {"status": 1}}))
            .add("gcode", json!({"job": 0, "info": {"slicer_g": 50.0, "total_mm": 20000.0, "layer_start_mm": [0.0, 10000.0]}}));
        l.add("weigh", json!({"grams": 485.0}));
        let r = l.report();
        assert!(
            line(&r, "ACCURACY", "G-code up to last layer")[0].contains("14.9 g"),
            "{r}"
        );
        assert!(
            line(&r, "ACCURACY", "Slicer estimate")[0].contains("no data"),
            "{r}"
        );
        assert!(
            r.contains("Live filament counter sent during prints:  NO"),
            "{r}"
        );
    }

    #[test]
    fn a_joined_print_is_checked_by_layer_and_by_the_weight_from_before_it() {
        let mut l = Log(String::new(), 0);
        l.msg(json!({"machine_status": {"status": 2, "sub_status": 2075}, "gcode_move_inf": {"e": 70000.0},
            "print_status": {"uuid": "a", "filename": "a.gcode", "current_layer": 40, "filament_used": 40_000.0}}));
        for n in 41..=100 {
            // The counter runs 1% high.
            let mm = f64::from(n) * 1000.0 + f64::from(n - 41) * 10.0;
            l.msg(json!({"print_status": {"current_layer": n, "filament_used": mm}, "gcode_move_inf": {"e": 30_000.0 + f64::from(n) * 1000.0}}));
        }
        l.msg(json!({"machine_status": {"sub_status": 2077}}));
        let starts: Vec<f64> = (0..100).map(|n| f64::from(n) * 1000.0).collect();
        l.add("gcode", json!({"job": 0, "info": {"density": 1.24, "diameter": 1.75, "total_mm": 100_000.0, "layer_start_mm": starts}}));
        // Typed late, and in the form that the first version of the program can save.
        l.add("note", json!({"text": "before 1000,0 g"}));
        l.add("weigh", json!({"grams": 700.0}));
        let r = l.report();
        assert!(
            r.contains("1. Live filament counter, layers 41 to 100 (60 layer changes)"),
            "{r}"
        );
        assert!(
            r.contains(
                "live 177.7 g, sliced file 176.0 g  +1.0%; largest difference on the way 1.8 g"
            ),
            "{r}"
        );
        assert!(
            r.contains("live 176.0 g, sliced file 176.0 g  +0.0%"),
            "{r}"
        );
        assert!(r.contains("scale says 300.0 g"), "{r}");
        assert!(
            line(&r, "ACCURACY", "G-code")[0].contains("298.3 g  -0.6%"),
            "{r}"
        );
        assert!(
            line(&r, "ACCURACY", "Extruder")[0].contains("no data"),
            "{r}"
        );
    }

    #[test]
    fn a_joined_print_without_an_earlier_weight_is_not_compared() {
        let mut l = Log(String::new(), 0);
        l.msg(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"uuid": "a", "current_layer": 40}}));
        l.add("weigh", json!({"grams": 900.0}));
        l.msg(json!({"machine_status": {"sub_status": 2077}}));
        l.add("weigh", json!({"grams": 700.0}));
        let r = l.report();
        assert!(
            r.contains("Not compared: a print was not fully covered."),
            "{r}"
        );
    }

    #[test]
    fn a_sliced_file_beside_the_recording_is_used() {
        let mut l = Log(String::new(), 0);
        l.print(0, "a", 1000.0);
        let dir = tempfile::tempdir().unwrap();
        let rec = dir.path().join("r.jsonl");
        let kept: Vec<&str> = l.0.lines().filter(|x| !x.contains("\"gcode\"")).collect();
        std::fs::write(&rec, kept.join("\n")).unwrap();
        assert!(build(&rec).unwrap().contains("G-code not available"));
        std::fs::write(dir.path().join("a.gcode"), "M83\nG1 E2000\n").unwrap();
        let r = build(&rec).unwrap();
        assert!(
            line(&r, "PRINTS", "G-code up to")[0].contains("6.0 g"),
            "{r}"
        );
    }

    #[test]
    fn a_cut_off_last_line_and_an_empty_recording_are_fine() {
        let mut l = Log(String::new(), 0);
        l.print(0, "a", 1000.0);
        l.0 += "{\"t\":\"2026-";
        assert!(l.report().contains("Lines that could not be read: 1"));
        assert!(Log(String::new(), 0).report().contains("NOT TESTED"));
    }
}
