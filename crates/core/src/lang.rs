//! The user's language outside the window: notifications, the menu of the tray icon and messages of Windows.
//! Texts are English everywhere in the core, in the database and in the log files. The dictionaries belong to the
//! window (app/src/lang); they are read only when something is said, and not kept.
use serde_json::Value;
use std::collections::BTreeMap;

fn dictionary(language: &str) -> Option<BTreeMap<String, String>> {
    let json = match language {
        "de" => include_str!("../../../app/src/lang/de.json"),
        "es" => include_str!("../../../app/src/lang/es.json"),
        "fr" => include_str!("../../../app/src/lang/fr.json"),
        "zh" => include_str!("../../../app/src/lang/zh.json"),
        _ => return None,
    };
    serde_json::from_str(json).ok()
}

/// The parts of `form` around its gaps, and which gaps hold words that are translated too.
fn cut(form: &str) -> (Vec<&str>, Vec<bool>) {
    let (mut parts, mut own, mut rest) = (vec![], vec![], form);
    while let Some((a, gap, b)) = rest.find('{').and_then(|i| rest[i..].find('}').map(|n| (&rest[..i], &rest[i + 1..i + n], &rest[i + n + 1..]))) {
        parts.push(a);
        own.push(gap == "t");
        rest = b;
    }
    parts.push(rest);
    (parts, own)
}

/// What stands in the gaps of `form`, if `text` has that form.
fn gaps<'a>(text: &'a str, parts: &[&str]) -> Option<Vec<&'a str>> {
    let (last, first) = (parts.last()?, parts.first()?);
    let mut rest = text.strip_prefix(first)?;
    let mut found = vec![];
    for p in &parts[1..parts.len() - 1] {
        let at = rest.find(p)?;
        found.push(&rest[..at]);
        rest = &rest[at + p.len()..];
    }
    found.push(rest.strip_suffix(last)?);
    Some(found)
}

fn put(form: &str, values: &[String]) -> String {
    let (mut out, mut rest, mut n) = (String::new(), form, 0);
    while let Some((a, gap, b)) = rest.find('{').and_then(|i| rest[i..].find('}').map(|n| (&rest[..i], &rest[i + 1..i + n], &rest[i + n + 1..]))) {
        out += a;
        let which = gap.parse::<usize>().map(|g| g.wrapping_sub(1)).unwrap_or_else(|_| { n += 1; n - 1 });
        out += values.get(which).map_or("", String::as_str);
        rest = b;
    }
    out + rest
}

fn find(d: &BTreeMap<String, String>, text: &str) -> String {
    if let Some(x) = d.get(text) {
        return x.clone();
    }
    // Like in the window, the form with the most text of its own fits best.
    let fits = d.iter().filter(|(k, _)| k.contains('{')).filter_map(|(k, to)| {
        let (parts, own) = cut(k);
        gaps(text, &parts).map(|v| (parts.iter().map(|p| p.len()).sum::<usize>(), to, own, v))
    });
    match fits.max_by_key(|x| x.0) {
        Some((_, to, own, v)) => put(to, &v.iter().zip(own).map(|(v, own)| if own { find(d, v) } else { v.to_string() }).collect::<Vec<_>>()),
        None => text.into(),
    }
}

/// `text` in `language`, or as it is if there is no translation.
pub fn say(language: &str, text: &str) -> String {
    dictionary(language).map_or_else(|| text.into(), |d| find(&d, text))
}

/// One line for each printer, for the tray icon: "Workshop: printing 45%, 1 h 12 min left". `snapshot` is the one that the
/// window gets, and the numbers are written like there.
pub fn printers(language: &str, snapshot: &Value) -> Vec<(i64, String)> {
    let d = dictionary(language).unwrap_or_default();
    let fill = |form: &str, values: &[String]| put(d.get(form).map_or(form, String::as_str), values);
    let line = |p: &Value| {
        let (name, state, job) = (p["name"].as_str()?, p["state"].as_str()?, &p["job"]);
        let mut s = format!("{name}: ");
        match job["progress"].as_f64().map(|v| format!("{v:.0}")) {
            Some(part) if state == "printing" => s += &fill("printing {}%", &[part]),
            Some(part) if state == "paused" => s += &format!("{} {part}%", fill(state, &[])),
            // How far a print was when the connection was lost says nothing about now.
            _ => s += &fill(state, &[]),
        }
        if let Some(left) = job["left_s"].as_f64() {
            let m = (left / 60.0).round().max(0.0) as i64;
            let (h, rest) = (m / 60, m % 60);
            let span = if h == 0 { fill("{} min", &[m.to_string()]) } else if rest == 0 { fill("{} h", &[h.to_string()]) } else { fill("{} h {} min", &[h.to_string(), rest.to_string()]) };
            s += &format!(", {}", fill("{} left", &[span]));
        }
        Some((p["id"].as_i64()?, s))
    };
    snapshot["printers"].as_array().into_iter().flatten().filter_map(line).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    const ALL: [&str; 4] = ["de", "es", "fr", "zh"];

    #[test]
    fn notifications_are_translated() {
        assert_eq!(say("en", "Quit"), "Quit");
        assert_eq!(say("xx", "Quit"), "Quit");
        for l in ALL {
            assert_ne!(say(l, "Open Printer Buddy"), "Open Printer Buddy");
            for (text, names) in [
                ("PLA Red is low: 120 g left, and no other spool of it", vec!["PLA Red", "120"]),
                ("PLA Red is low: 120 g left on 3 spools together", vec!["PLA Red", "120", "3"]),
                ("Workshop: maintenance is due: Check the belts", vec!["Workshop"]),
                ("Workshop: maintenance is due: Oil the hinge", vec!["Workshop", "Oil the hinge"]),
                ("Workshop: part.gcode finished: 5.8 g, no spool was chosen", vec!["Workshop: part.gcode", "5.8 g"]),
                ("Workshop: part.gcode stopped at layer 7: 5.8 g, no spool was chosen", vec!["Workshop: part.gcode", "7", "5.8 g"]),
                ("Workshop: new firmware is out: 02.02.00.03", vec!["Workshop", "02.02.00.03"]),
            ] {
                let said = say(l, text);
                assert!(said != text && !said.contains("Check the belts") && !said.contains("finished") && !said.contains("stopped") && !said.contains(" is ") && !said.contains(['{', '}']), "{l}: {said}");
                assert!(names.iter().all(|n| said.contains(n)), "{l}: {said}");
            }
            assert_eq!(say(l, "nothing like this exists"), "nothing like this exists");
        }
    }

    #[test]
    fn the_tray_icon_tells_what_the_printers_do() {
        let s = serde_json::json!({"printers": [
            {"id": 1, "name": "Work & shop", "state": "printing", "job": {"progress": 44.6, "left_s": 4321.0}},
            {"id": 2, "name": "B", "state": "paused", "job": {"progress": 9.0, "left_s": null}},
            {"id": 3, "name": "C", "state": "not reachable", "job": {"progress": 6.0, "left_s": null}},
            {"id": 4, "name": "D", "state": "printing", "job": {"progress": 100.0, "left_s": 7200.0}},
        ]});
        let said = |l| printers(l, &s).into_iter().map(|x| x.1).collect::<Vec<_>>();
        assert_eq!(said("en"), ["Work & shop: printing 45%, 1 h 12 min left", "B: paused 9%", "C: not reachable", "D: printing 100%, 2 h left"]);
        for l in ALL {
            assert!(said(l).iter().zip(said("en")).all(|(a, b)| *a != b && !a.contains(['{', '}'])), "{l}: {:?}", said(l));
        }
        assert!(printers("en", &Value::Null).is_empty());
    }

    /// Every language has every text, with the same gaps.
    #[test]
    fn the_dictionaries_are_complete() {
        let all: Vec<_> = ALL.iter().map(|l| (l, dictionary(l).expect(l))).collect();
        for (l, d) in &all {
            assert!(d.keys().eq(all[0].1.keys()), "{l} has other texts");
            for (k, v) in d.iter() {
                let count = |s: &str| cut(s).1.len();
                assert!(!v.trim().is_empty() && count(k) == count(v), "{l}: {k} = {v}");
            }
        }
    }
}
