//! Turns the printer's messages into print jobs and notable events.
use crate::protocol::{self, update, status_name, sub_status_name};
use chrono::{DateTime, FixedOffset};
use serde_json::Value;

pub type Time = DateTime<FixedOffset>;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    JobStart,
    JobEnd,
    FilamentOut,
    FilamentIn,
    Exception,
    Status,
}

#[derive(Debug, Clone)]
pub struct Event {
    pub t: Time,
    pub kind: Kind,
    pub text: String,
    pub in_job: bool,
    pub layer: u64,
    pub counter_mm: Option<f64>,
    pub e_mm: Option<f64>,
}

#[derive(Debug, Clone)]
pub struct Job {
    pub id: Option<String>,
    pub file: Option<String>,
    pub start: Time,
    pub end: Option<Time>,
    pub result: Option<&'static str>,
    /// Recording began after this print did.
    pub partial: bool,
    pub layer: u64,
    pub total_layer: u64,
    pub progress: f64,
    /// `print_status.filament_used`, if the printer sends it.
    pub counter_mm: Option<f64>,
    /// Counted by the printer itself since the print began, which only Klipper printers do, and the part
    /// of it that really leaves the spool now.
    pub used_mm: Option<f64>,
    pub flow: f64,
    /// Filament fed according to the reported extruder position.
    pub e_mm: Option<f64>,
    pub runouts: u32,
    /// Readings at the moments when a new layer began while recording.
    pub layer_starts: Vec<LayerStart>,
    e_base: f64,
    e_high: f64,
    e_done: f64,
    e_last: Option<f64>,
    /// `e_mm` when the current layer began, if that moment was seen.
    layer_e: Option<f64>,
}

#[derive(Debug, Clone, Copy, PartialEq)]
pub struct LayerStart {
    pub layer: u64,
    pub counter_mm: Option<f64>,
    pub e_mm: Option<f64>,
}

/// No printer begins more prints than this within an hour. A device that does is broken, or an attacker.
const JOBS: usize = 60;
/// How many layers of a print are remembered.
const LAYERS: usize = 100_000;

#[derive(Debug, Default)]
pub struct Tracker {
    state: Value,
    pub jobs: Vec<Job>,
    active: bool,
    seen_status: bool,
    filament: Option<bool>,
    exceptions: Vec<i64>,
    last_state: Option<(i64, i64)>,
}

fn num(v: &Value) -> Option<f64> {
    v.as_f64().or_else(|| v.as_str()?.parse().ok())
}

fn text(v: &Value) -> Option<String> {
    v.as_str()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
}

impl Tracker {
    pub fn state(&self) -> &Value {
        &self.state
    }

    pub fn active_job(&self) -> Option<&Job> {
        self.active.then(|| self.jobs.last()).flatten()
    }

    pub fn apply(&mut self, t: Time, msg: &Value) -> Vec<Event> {
        let result = &msg["result"];
        match msg["method"].as_u64().map(|m| m as u32) {
            Some(protocol::GET_HISTORY) => {
                self.apply_history(result);
                return vec![];
            }
            Some(protocol::GET_FILE_DETAIL) => {
                let layers = result["layer"]
                    .as_u64()
                    .or_else(|| result["TotalLayers"].as_u64());
                if let (Some(n), Some(file)) = (layers, text(&result["filename"])) {
                    for job in &mut self.jobs {
                        if job.file.as_deref() == Some(&file) {
                            job.total_layer = n.max(job.total_layer);
                        }
                    }
                }
                return vec![];
            }
            Some(protocol::GET_STATUS) if result["machine_status"].is_object() => {
                self.state = result.clone()
            }
            Some(protocol::EVENT_STATUS) if result.is_object() => update(&mut self.state, result),
            _ => return vec![],
        }
        let mut out = Vec::new();
        self.update_jobs(t, result, &mut out);
        self.update_state_events(t, &mut out);
        out
    }

    fn update_jobs(&mut self, t: Time, new: &Value, out: &mut Vec<Event>) {
        let machine = &self.state["machine_status"];
        let Some(status) = machine["status"].as_i64() else {
            return;
        };
        let sub = machine["sub_status"].as_i64().unwrap_or(0);
        let print = &self.state["print_status"];
        let id = text(&print["uuid"]).or_else(|| text(&print["task_id"]));
        let file = text(&print["filename"]);
        let klipper = text(&print["state"]).unwrap_or_default();
        let begun = print["current_layer"].as_u64().unwrap_or(0) > 1
            || num(&print["progress"]).unwrap_or(0.0) > 1.0
            || num(&print["filament_used"]).or_else(|| num(&print["used_mm"])).unwrap_or(0.0) > 0.0;
        let first = !std::mem::replace(&mut self.seen_status, true);
        let finished = matches!(sub, 2077 | 2504)
            || matches!(klipper.as_str(), "complete" | "cancelled" | "error");

        if self.active {
            let job = self.jobs.last_mut().expect("active job");
            if sub == 2077 || klipper == "complete" {
                job.result = Some("completed");
            } else if matches!(sub, 2503 | 2504) || klipper == "cancelled" {
                job.result = Some("stopped");
            }
            let other_job = matches!((&job.id, &id), (Some(a), Some(b)) if a != b);
            // A pause to load filament changes the status but does not end the print.
            let stopped =
                matches!(status, 0 | 1 | 14 | protocol::NOT_READY) && klipper != "paused" && klipper != "printing";
            if !other_job && finished {
                // The last look at a print that Klipper has just ended.
                job.count(print);
            }
            if other_job || stopped || (status == 2 && finished) {
                self.finish(t, out);
            }
        }
        if !self.active && status == 2 && !finished {
            let recent = self.jobs.iter().rev().take(JOBS).filter(|j| (t - j.start).num_minutes().abs() < 60).count();
            if recent >= JOBS && !self.jobs.last().is_some_and(|l| l.id.is_some() && l.id == id) {
                return;
            }
            let reopened = match self.jobs.last_mut() {
                Some(last) if last.id.is_some() && last.id == id => {
                    last.end = None;
                    last.result = None;
                    true
                }
                _ => false,
            };
            self.active = true;
            if !reopened {
                self.jobs.push(Job {
                    id: id.clone(),
                    file: file.clone(),
                    start: t,
                    end: None,
                    result: None,
                    partial: first && begun,
                    layer: 0,
                    total_layer: 0,
                    progress: 0.0,
                    counter_mm: None,
                    used_mm: None,
                    flow: 1.0,
                    e_mm: None,
                    runouts: 0,
                    layer_starts: Vec::new(),
                    e_base: 0.0,
                    e_high: 0.0,
                    e_done: 0.0,
                    e_last: None,
                    layer_e: None,
                });
                let name = file.clone().unwrap_or_else(|| "(name not sent yet)".into());
                // Count from where the extruder stood before the print, not from its first move.
                let before = self.state.clone();
                self.jobs
                    .last_mut()
                    .expect("just added")
                    .observe_position(&before, false);
                let what = if first && begun {
                    "joined a print that was already running"
                } else {
                    "print started"
                };
                out.push(self.event(t, Kind::JobStart, format!("{what}: {name}")));
            }
        }
        if !self.active {
            self.forget_ended_print();
        }
        if self.active {
            let total = self.state["print_status"]["total_layer"].as_u64();
            let job = self.jobs.last_mut().expect("active job");
            job.id = id.or(job.id.take());
            job.file = file.or(job.file.take());
            job.total_layer = total.unwrap_or(0).max(job.total_layer);
            job.observe(new);
        }
    }

    /// The printer may leave a finished print's identity in place. Drop it, so that the next print
    /// is not taken for the same one before its own identity arrives.
    fn forget_ended_print(&mut self) {
        let Some(ended) = self.jobs.last().and_then(|j| j.id.clone()) else {
            return;
        };
        if let Some(p) = self.state["print_status"].as_object_mut() {
            if ["uuid", "task_id"]
                .iter()
                .any(|k| p.get(*k).and_then(Value::as_str) == Some(&ended))
            {
                for k in ["uuid", "task_id", "filename"] {
                    p.remove(k);
                }
            }
        }
    }

    fn finish(&mut self, t: Time, out: &mut Vec<Event>) {
        self.active = false;
        let job = self.jobs.last_mut().expect("active job");
        job.end = Some(t);
        if job.result.is_none() && job.progress >= 99.5 {
            job.result = Some("completed");
        }
        let text = format!(
            "print {}: {}",
            job.result.unwrap_or("ended"),
            job.file.as_deref().unwrap_or("(unnamed)")
        );
        let e = self.event(t, Kind::JobEnd, text);
        out.push(Event { in_job: true, ..e });
    }

    fn update_state_events(&mut self, t: Time, out: &mut Vec<Event>) {
        let machine = &self.state["machine_status"];
        if let Some(status) = machine["status"].as_i64() {
            let now = (status, machine["sub_status"].as_i64().unwrap_or(0));
            if self.last_state != Some(now) {
                self.last_state = Some(now);
                let detail = sub_status_name(now.1)
                    .filter(|s| *s != status_name(now.0))
                    .map(|s| format!(", {s}"))
                    .unwrap_or_default();
                let text = format!(
                    "printer is {}{detail} [status {}/{}]",
                    status_name(now.0),
                    now.0,
                    now.1
                );
                out.push(self.event(t, Kind::Status, text));
            }
        }
        let detected = &self.state["extruder"]["filament_detected"];
        if let Some(present) = detected
            .as_bool()
            .or_else(|| num(detected).map(|n| n != 0.0))
        {
            if self
                .filament
                .replace(present)
                .is_some_and(|before| before != present)
            {
                if !present && self.active {
                    self.jobs.last_mut().expect("active job").runouts += 1;
                }
                let (kind, text) = if present {
                    (Kind::FilamentIn, "filament sensor: filament present")
                } else {
                    (Kind::FilamentOut, "filament sensor: NO FILAMENT")
                };
                out.push(self.event(t, kind, text.into()));
            }
        }
        if let Some(list) = self.state["machine_status"]["exception_status"].as_array() {
            let codes: Vec<i64> = list
                .iter()
                .filter_map(|c| num(c).map(|n| n as i64))
                .collect();
            if codes != self.exceptions {
                let text = if codes.is_empty() {
                    "printer alarms cleared".to_string()
                } else {
                    format!("printer alarm codes: {codes:?}")
                };
                self.exceptions = codes;
                out.push(self.event(t, Kind::Exception, text));
            }
        }
    }

    /// The print history settles how a print ended when the live messages did not.
    fn apply_history(&mut self, result: &Value) {
        for entry in result["history_task_list"].as_array().into_iter().flatten() {
            let Some(id) = text(&entry["task_id"]) else {
                continue;
            };
            for job in self
                .jobs
                .iter_mut()
                .filter(|j| j.end.is_some() && j.id.as_deref() == Some(&id))
            {
                match entry["task_status"].as_i64() {
                    Some(1) => job.result = Some("completed"),
                    Some(2 | 3) => job.result = Some("stopped"),
                    _ => {}
                }
            }
        }
    }

    fn event(&self, t: Time, kind: Kind, text: String) -> Event {
        let job = self.jobs.last();
        Event {
            t,
            kind,
            text,
            in_job: self.active,
            layer: job.map_or(0, |j| j.layer),
            counter_mm: job.and_then(|j| j.counter_mm),
            e_mm: job.and_then(|j| j.e_mm),
        }
    }
}

impl Job {
    /// Filament fed since the current layer began. Together with the sliced file this gives the
    /// total, without adding up errors and after any gap.
    pub fn in_layer_mm(&self) -> Option<f64> {
        Some(self.e_mm? - self.layer_e?)
    }

    fn count(&mut self, p: &Value) {
        if let Some(mm) = num(&p["used_mm"]) {
            // A retraction takes a little back for a moment.
            self.used_mm = Some(mm.max(self.used_mm.unwrap_or(0.0)));
            self.flow = num(&p["flow"]).unwrap_or(1.0);
        }
    }

    /// Reads only what this message carries; the merged state can still hold the previous print's values.
    fn observe(&mut self, new: &Value) {
        let p = &new["print_status"];
        let before = self.layer;
        self.layer = self.layer.max(p["current_layer"].as_u64().unwrap_or(0));
        self.progress = self.progress.max(num(&p["progress"]).unwrap_or(0.0));
        if let Some(mm) = num(&p["filament_used"]) {
            // The counter drops to zero as a print ends; keep what it reached.
            let clearing = self.layer > 1 && self.counter_mm.is_some_and(|c| mm < c - 20.0);
            if !clearing {
                self.counter_mm = Some(mm);
            }
        }
        self.count(p);
        self.observe_position(new, self.layer > before);
        // After a gap the layer jumps, and this moment is then somewhere inside a layer.
        if self.layer > before {
            self.layer_e = None;
        }
        if before > 0 && self.layer == before + 1 {
            self.layer_e = self.e_mm;
            if self.layer_starts.len() < LAYERS {
                self.layer_starts.push(LayerStart { layer: self.layer, counter_mm: self.counter_mm, e_mm: self.e_mm });
            }
        }
    }

    /// The Centauri Carbon 2 starts the position again at zero for every layer, so a small layer
    /// drops it by only a few millimetres. A retraction moves it back by about one.
    fn observe_position(&mut self, new: &Value, new_layer: bool) {
        let e = num(&new["gcode_move_inf"]["e"])
            .or_else(|| num(&new["gcode_move"]["extruder"]))
            // The restart can arrive just before the layer number that explains it.
            .or(self.e_last.filter(|_| new_layer));
        if let Some(e) = e {
            if self.e_mm.is_none() {
                (self.e_base, self.e_high) = (e, e);
            } else if e < self.e_high - if new_layer { 2.0 } else { 10.0 } {
                self.e_done += self.e_high - self.e_base;
                self.e_base = if e < 100.0 { 0.0 } else { e };
                self.e_high = self.e_base;
            }
            self.e_last = Some(e);
            self.e_high = self.e_high.max(e);
            self.e_mm = Some(self.e_done + self.e_high - self.e_base);
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    struct Bench(Tracker, i64);
    impl Bench {
        fn new() -> Self {
            Bench(Tracker::default(), 0)
        }
        fn send(&mut self, method: u32, result: Value) -> Vec<Kind> {
            self.1 += 1;
            let t = DateTime::from_timestamp(1_800_000_000 + self.1, 0)
                .unwrap()
                .fixed_offset();
            self.0
                .apply(t, &json!({"method": method, "result": result}))
                .iter()
                .map(|e| e.kind)
                .collect()
        }
        fn idle(&mut self) {
            self.send(1002, json!({"machine_status": {"status": 1, "sub_status": 0, "exception_status": []},
                "print_status": {"filename": "", "current_layer": 0}, "extruder": {"filament_detected": 1}}));
        }
        fn start(&mut self, id: &str) {
            self.send(6000, json!({"machine_status": {"status": 2, "sub_status": 2075},
                "print_status": {"filename": "a.gcode", "uuid": id, "current_layer": 1, "filament_used": 0.0}, "gcode_move_inf": {"e": 0.0}}));
        }
    }

    #[test]
    fn a_runout_and_load_stay_inside_one_print_and_the_end_keeps_the_last_values() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(6000, json!({"print_status": {"current_layer": 40, "filament_used": 5000.0}, "gcode_move_inf": {"e": 5010.0}}));
        let k = b.send(6000, json!({"machine_status": {"sub_status": 2502, "exception_status": [109]}, "extruder": {"filament_detected": 0}}));
        assert!(k.contains(&Kind::FilamentOut) && k.contains(&Kind::Exception));
        b.send(
            6000,
            json!({"machine_status": {"status": 3, "sub_status": 1133}}),
        );
        b.send(6000, json!({"machine_status": {"status": 2, "sub_status": 2075, "exception_status": []}, "extruder": {"filament_detected": 1}}));
        b.send(6000, json!({"print_status": {"current_layer": 90, "filament_used": 9000.0, "progress": 100}, "gcode_move_inf": {"e": 9020.0}}));
        let k = b.send(6000, json!({"machine_status": {"status": 1, "sub_status": 0}, "print_status": {"filename": "", "uuid": "", "current_layer": 0, "filament_used": 0.0}}));
        assert!(k.contains(&Kind::JobEnd));
        assert_eq!(b.0.jobs.len(), 1);
        let j = &b.0.jobs[0];
        assert_eq!(
            (j.layer, j.counter_mm, j.e_mm, j.runouts, j.result),
            (90, Some(9000.0), Some(9020.0), 1, Some("completed"))
        );
        assert_eq!(j.file.as_deref(), Some("a.gcode"));
        assert!(!j.partial);
    }

    #[test]
    fn a_counter_cleared_before_the_status_changes_is_ignored() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(
            6000,
            json!({"print_status": {"current_layer": 9, "filament_used": 700.0}}),
        );
        b.send(
            6000,
            json!({"print_status": {"current_layer": 0, "filament_used": 0.0}}),
        );
        assert_eq!(b.0.jobs[0].counter_mm, Some(700.0));
        assert_eq!(b.0.jobs[0].layer, 9);
    }

    #[test]
    fn the_second_print_does_not_inherit_the_first_ones_counter() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(
            6000,
            json!({"print_status": {"current_layer": 9, "filament_used": 700.0}}),
        );
        b.send(6000, json!({"machine_status": {"status": 1}}));
        b.send(6000, json!({"machine_status": {"status": 2, "sub_status": 1405}, "print_status": {"uuid": "u2"}}));
        assert_eq!(b.0.jobs.len(), 2);
        assert_eq!((b.0.jobs[1].counter_mm, b.0.jobs[1].layer), (None, 0));
    }

    #[test]
    fn a_print_whose_identity_arrives_late_is_not_taken_for_the_previous_one() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(6000, json!({"print_status": {"progress": 100}}));
        b.send(6000, json!({"machine_status": {"status": 1}}));
        b.send(
            6000,
            json!({"machine_status": {"status": 2, "sub_status": 1405}}),
        );
        b.send(
            6000,
            json!({"print_status": {"uuid": "u2", "filename": "b.gcode"}}),
        );
        assert_eq!(b.0.jobs.len(), 2);
        assert_eq!(b.0.jobs[0].result, Some("completed"));
        assert_eq!(b.0.jobs[1].file.as_deref(), Some("b.gcode"));
    }

    #[test]
    fn joining_during_a_print_is_marked_partial() {
        let mut b = Bench::new();
        b.send(1002, json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"filename": "a.gcode", "uuid": "u", "current_layer": 50}}));
        assert!(b.0.jobs[0].partial);
        // The first layer seen was already under way, and 51 to 53 is a jump.
        for n in [51, 53, 54] {
            b.send(
                6000,
                json!({"print_status": {"current_layer": n, "filament_used": n as f64}}),
            );
        }
        let seen: Vec<_> = b.0.jobs[0]
            .layer_starts
            .iter()
            .map(|l| (l.layer, l.counter_mm))
            .collect();
        assert_eq!(seen, [(51, Some(51.0)), (54, Some(54.0))]);
    }

    #[test]
    fn the_same_print_after_a_lost_connection_is_not_a_new_one() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(1002, json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"filename": "a.gcode", "uuid": "u1", "current_layer": 50}}));
        assert_eq!(b.0.jobs.len(), 1);
        assert!(!b.0.jobs[0].partial);
    }

    #[test]
    fn position_counts_from_where_it_stood_before_the_print() {
        let mut b = Bench::new();
        b.idle();
        b.send(6000, json!({"gcode_move_inf": {"e": 40.0}}));
        b.send(6000, json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"uuid": "u"}}));
        b.send(6000, json!({"gcode_move_inf": {"e": 140.0}}));
        assert_eq!(b.0.jobs[0].e_mm, Some(100.0));
    }

    #[test]
    fn small_layers_that_restart_the_position_are_all_counted() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        // As recorded from a real printer, but with the 5 mm layers of a small print.
        for layer in 2..=11 {
            b.send(
                6000,
                json!({"gcode_move": {"extruder": 0.1}, "print_status": {"current_layer": layer}}),
            );
            for e in [3.0, 2.2, 5.0] {
                b.send(6000, json!({"gcode_move": {"extruder": e}}));
            }
        }
        let job = &b.0.jobs[0];
        assert_eq!(job.in_layer_mm().map(f64::round), Some(5.0));
        assert!((job.e_mm.unwrap() - 50.0).abs() < 0.5, "{:?}", job.e_mm);
    }

    #[test]
    fn the_file_details_give_the_number_of_layers() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(1046, json!({"filename": "other.gcode", "layer": 9}));
        b.send(1046, json!({"filename": "a.gcode", "layer": 651}));
        assert_eq!(b.0.jobs[0].total_layer, 651);
    }

    #[test]
    fn stopped_prints_and_position_resets() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(6000, json!({"gcode_move_inf": {"e": 500.0}}));
        b.send(6000, json!({"gcode_move_inf": {"e": 0.0}}));
        b.send(6000, json!({"gcode_move_inf": {"e": 200.0}}));
        b.send(6000, json!({"machine_status": {"sub_status": 2503}}));
        b.send(6000, json!({"machine_status": {"sub_status": 2504}}));
        b.send(
            6000,
            json!({"machine_status": {"status": 1, "sub_status": 0}}),
        );
        assert_eq!(b.0.jobs.len(), 1);
        assert_eq!(
            (b.0.jobs[0].e_mm, b.0.jobs[0].result),
            (Some(700.0), Some("stopped"))
        );
    }

    #[test]
    fn history_settles_an_unclear_ending() {
        let mut b = Bench::new();
        b.idle();
        b.start("u1");
        b.send(6000, json!({"machine_status": {"status": 1}}));
        assert_eq!(b.0.jobs[0].result, None);
        b.send(
            1036,
            json!({"history_task_list": [{"task_id": "u1", "task_status": 2}]}),
        );
        assert_eq!(b.0.jobs[0].result, Some("stopped"));
    }
}
