//! The settings of the chosen slicer that can be changed for one file. Which ones there are and what
//! they hold comes from the slicer itself; only their names and groups are the app's own.
use crate::slicer::Make;
use serde::Serialize;
use serde_json::{Map, Value};
use std::sync::LazyLock;

/// One line of the list.
pub struct Row {
    group: &'static str,
    orca: &'static str,
    prusa: &'static str,
    cura: &'static str,
    label: &'static str,
    kind: &'static str,
    /// The choices of ELEGOO Slicer and Orca Slicer, those of PrusaSlicer, of Bambu Studio and of Cura.
    lists: [&'static str; 4],
}

/// A setting as the window shows it.
#[derive(Debug, Clone, PartialEq, Serialize)]
pub struct Opt {
    pub key: String,
    pub group: &'static str,
    pub label: &'static str,
    pub unit: &'static str,
    /// Also takes a part of another value, such as "50%".
    pub percent: bool,
    pub signed: bool,
    /// Takes no fractions.
    pub whole: bool,
    pub switch: bool,
    pub choices: Vec<[&'static str; 2]>,
    /// What the file is sliced with. None: as the printer has it.
    pub value: Option<String>,
}

/// Stands for the temperature of the plate that is chosen in the slicer.
const BED: &str = "@bed";

static ROWS: LazyLock<Vec<Row>> = LazyLock::new(|| {
    let (mut rows, mut group, mut sets) = (Vec::new(), "", Vec::new());
    let each = |t: &'static str| {
        let mut all = t.split(" / ");
        let orca = t.split(" / ").next().unwrap_or("");
        [orca; 4].map(|usual| all.next().unwrap_or(usual))
    };
    for l in include_str!("options.txt").lines().filter(|l| !l.starts_with('#')) {
        if let Some(g) = l.strip_prefix("== ") {
            group = g;
        } else if let Some((name, list)) = l.strip_prefix(": ").and_then(|l| l.split_once(" = ")) {
            sets.push((name, each(list)));
        } else if let [orca, prusa, cura, label, kind] = l.split('|').map(str::trim).collect::<Vec<_>>()[..] {
            let lists = match kind.strip_prefix('@') {
                Some(name) => sets.iter().find(|s| s.0 == name).map_or([""; 4], |s| s.1),
                None if kind.contains('=') => each(kind),
                None => [""; 4],
            };
            rows.push(Row { group, orca, prusa, cura, label, kind: if lists[0].is_empty() { kind } else { "" }, lists });
        }
    }
    rows
});

impl Row {
    fn key(&self, make: Make) -> &'static str {
        match make { Make::Prusa => self.prusa, Make::Cura => self.cura, _ => self.orca }
    }

    /// Belongs to the filament, not to the way of printing.
    pub fn of_filament(&self) -> bool {
        ["Filament", "Cooling"].contains(&self.group)
    }

    /// Its place in the list, for messages.
    pub fn name(&self) -> [&'static str; 2] {
        [self.group, self.label]
    }

    fn choices(&self, make: Make) -> Vec<[&'static str; 2]> {
        let all = self.lists[match make { Make::Elegoo | Make::Orca => 0, Make::Prusa => 1, Make::Bambu => 2, Make::Cura => 3 }];
        all.split("; ").filter_map(|c| c.trim().split_once('=')).map(|(v, n)| [v, n]).collect()
    }
}

/// The line of a setting, and its name as a text that lasts.
pub fn row(make: Make, key: &str) -> Option<(&'static Row, &'static str)> {
    if !matches!(make, Make::Prusa | Make::Cura) {
        if let Some(k) = crate::slicer::first_bed(key) {
            return ROWS.iter().find(|r| r.orca == BED).map(|r| (r, k));
        }
    }
    ROWS.iter().find(|r| r.key(make) == key && key != "-" && key != BED).map(|r| (r, r.key(make)))
}

/// The slicers of one family have other words for some choices, and take their usual one in silence for a word
/// that they do not know. So each gets its own word, or else keeps what `was` there.
pub fn translate(make: Make, all: &mut Value, was: &Value) {
    for r in ROWS.iter().filter(|r| r.orca != "-" && !r.lists[0].is_empty()) {
        let one = |v: &Value| v.as_str().or_else(|| v[0].as_str()).map(str::to_string);
        let (now, old) = (one(&all[r.orca]), one(&was[r.orca]));
        let (Some(now), known) = (now.filter(|n| Some(n) != old.as_ref()), r.choices(make)) else { continue };
        if known.iter().any(|c| c[0] == now) {
            continue;
        }
        let name = [Make::Orca, Make::Bambu].iter().flat_map(|m| r.choices(*m)).find(|c| c[0] == now).map(|c| c[1]);
        let same = known.iter().find(|c| Some(c[1]) == name).map(|c| c[0].to_string());
        // Newer versions of the others can have more than the app knows.
        let Some(new) = same.or(if make == Make::Bambu { old.or(Some(String::new())) } else { None }) else { continue };
        if new.is_empty() {
            all.as_object_mut().map(|a| a.remove(r.orca));
        } else {
            all[r.orca] = if let Value::Array(a) = &all[r.orca] { vec![new; a.len().max(1)].into() } else { new.into() };
        }
    }
}

/// The settings that this slicer has. `value` gives what one holds, `bed` is the one of the plate in use.
pub fn list(make: Make, bed: Option<&str>, value: &dyn Fn(&str, bool) -> Option<String>) -> Vec<Opt> {
    ROWS.iter().filter_map(|r| {
        let key = match r.key(make) { "-" => return None, BED => bed?, k => k };
        let v = value(key, r.of_filament())?;
        let mut choices = r.choices(make);
        // Newer slicers have more choices for some switches.
        let switch = r.kind == "switch" || !choices.is_empty() && ["0", "1"].contains(&v.as_str());
        if switch {
            choices.clear();
        }
        // Several values with one name are shown once, and the one in use counts.
        let mut one: Vec<[&str; 2]> = Vec::new();
        for c in choices {
            match one.iter_mut().find(|o| o[1] == c[1]) {
                Some(o) => if c[0] == v { *o = c },
                None => one.push(c),
            }
        }
        let unit = r.kind.trim_end_matches('+');
        let unit = if make == Make::Cura && unit != "%" { unit.trim_end_matches('%') } else { unit };
        let whole = ["count", "layers", "°C", "fan"].contains(&unit);
        let unit = match unit { "fan" => "%", "count" | "number" => "", u => u };
        let percent = unit != "%" && unit.ends_with('%');
        Some(Opt {
            key: key.into(), group: r.group, label: r.label, signed: r.kind.ends_with('+'), percent, whole, switch, choices: one,
            unit: if switch || !r.lists[0].is_empty() { "" } else if percent { &unit[..unit.len() - 1] } else { unit },
            value: Some(v).filter(|v| v != "nil"),
        })
    }).collect()
}

impl Opt {
    /// The value in the way that the slicer writes it, or why it cannot be one.
    pub fn clean(&self, v: &str) -> Result<String, String> {
        let v = v.trim();
        let bad = || Err(format!("The slicer cannot use this value: {}", v.chars().take(60).collect::<String>()));
        if self.switch {
            return if ["0", "1"].contains(&v) { Ok(v.into()) } else { bad() };
        }
        if !self.choices.is_empty() {
            return if self.value.as_deref() == Some(v) || self.choices.iter().any(|c| c[0] == v) { Ok(v.into()) } else { bad() };
        }
        let v = v.replace(',', ".");
        let (n, part) = v.strip_suffix('%').map_or((v.as_str(), false), |n| (n.trim(), true));
        let Some(n) = n.parse::<f64>().ok().filter(|n| n.is_finite() && n.abs() <= 1e6 && (*n >= 0.0 || self.signed)) else { return bad() };
        if self.whole && n.fract() != 0.0 {
            return Err("Give a whole number here.".into());
        }
        // Some shares are written with their sign and some without; the slicer's own way is kept.
        let own = self.value.as_deref().is_some_and(|v| v.ends_with('%'));
        match (self.unit == "%", part) {
            (true, _) => Ok(format!("{n}{}", if own { "%" } else { "" })),
            (false, true) if !self.percent => bad(),
            (false, part) => Ok(format!("{n}{}", if part { "%" } else { "" })),
        }
    }
}

/// Both mean the same, such as "0.20" and "0.2".
pub fn same(a: &str, b: &str) -> bool {
    let read = |v: &str| v.strip_suffix('%').map_or((v.trim().parse::<f64>(), false), |n| (n.trim().parse(), true));
    a == b || matches!((read(a), read(b)), ((Ok(x), p), (Ok(y), q)) if p == q && (x - y).abs() < 1e-9)
}

/// The first of the values of a setting.
pub fn first(all: &Map<String, Value>, key: &str) -> Option<String> {
    let v = all.get(key)?;
    let v = v.as_str().or_else(|| v[0].as_str())?;
    Some(v.trim().to_string())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_list_can_be_read() {
        assert!(ROWS.len() > 170);
        for r in ROWS.iter() {
            assert!(!r.group.is_empty() && !r.label.is_empty() && (r.kind.is_empty() != r.lists[0].is_empty()), "{}", r.label);
            for m in Make::ALL {
                let k = r.key(m);
                assert!(k == "-" || k == BED || ROWS.iter().filter(|x| x.key(m) == k).count() == 1, "{k} is there twice");
                assert!(r.choices(m).iter().all(|c| !c[0].is_empty() && !c[1].contains('=')), "{k}");
            }
        }
        // Nothing here starts a program or holds a script.
        assert!(ROWS.iter().all(|r| [r.orca, r.prusa, r.cura].iter().all(|k| !k.contains("gcode") && !k.contains("process") || *k == "gcode_resolution")));
    }

    #[test]
    fn values_are_checked() {
        let has = |k: &str, _: bool| Some(match k { "seam_position" => "back", "infill_anchor" => "400%", "enable_arc_fitting" => "1", "xy_hole_compensation" => "0", "ironing_flow" => "10%", "fan_min_speed" => "50", "filament_z_hop" => "nil", "fuzzy_skin" => "disabled_fuzzy", _ => return None }.to_string());
        let all = list(Make::Elegoo, None, &has);
        assert_eq!(all.len(), 8);
        let one = |k: &str| all.iter().find(|o| o.key == k).unwrap();
        assert!(one("enable_arc_fitting").switch && one("enable_arc_fitting").clean("sparse_infill").is_err());
        assert_eq!(one("seam_position").clean("random").as_deref(), Ok("random"));
        assert!(one("seam_position").clean("rear").is_err());
        assert_eq!(one("infill_anchor").clean("2,50").as_deref(), Ok("2.5"));
        assert_eq!(one("infill_anchor").clean("250 %").as_deref(), Ok("250%"));
        assert!(one("infill_anchor").clean("-1").is_err() && one("infill_anchor").clean("1; M104 S300").is_err() && one("infill_anchor").clean("nan").is_err());
        assert_eq!(one("xy_hole_compensation").clean("-0.05").as_deref(), Ok("-0.05"));
        assert_eq!((one("ironing_flow").clean("12").as_deref(), one("fan_min_speed").clean("40%").as_deref()), (Ok("12%"), Ok("40")));
        assert_eq!((&one("filament_z_hop").value, one("filament_z_hop").unit), (&None, "mm"));
        assert_eq!(one("fuzzy_skin").choices[0], ["disabled_fuzzy", "Off"]);
        assert!(one("fan_min_speed").clean("40.5").is_err());
        assert!(same("0.20", "0.2") && !same("20%", "20") && !same("grid", "line"));
        let mut all = serde_json::json!({"sparse_infill_pattern": "rectilinear", "top_surface_pattern": ["monotonic"], "support_style": "organic", "ensure_vertical_shell_thickness": "ensure_moderate", "enable_arc_fitting": "enabled", "seam_position": "aligned_back", "wall_loops": "3"});
        let was = serde_json::json!({"sparse_infill_pattern": "gyroid", "ensure_vertical_shell_thickness": "partial"});
        translate(Make::Bambu, &mut all, &was);
        assert_eq!(all, serde_json::json!({"sparse_infill_pattern": "zig-zag", "top_surface_pattern": ["monotonic"], "support_style": "tree_organic", "ensure_vertical_shell_thickness": "partial", "enable_arc_fitting": "1", "wall_loops": "3"}));
        translate(Make::Orca, &mut all, &was);
        assert_eq!((&all["sparse_infill_pattern"], &all["support_style"]), (&"rectilinear".into(), &"organic".into()));
        assert!(list(Make::Prusa, None, &|k, _| (k == "seam_position").then(|| "rear".into()))[0].choices.contains(&["rear", "Back"]));
    }
}
