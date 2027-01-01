//! The user's language outside the window: notifications, the menu of the tray icon and messages of Windows.
//! Texts are English everywhere in the core, in the database and in the log files. The dictionaries belong to the
//! window (app/src/lang); they are read only when something is said, and not kept.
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
