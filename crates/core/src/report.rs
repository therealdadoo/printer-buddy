//! A file that tells others enough about this app and its surroundings to find a fault, and nothing about the
//! user. It is made when the user asks for it, and only the user sends it anywhere.
use crate::app::App;
use crate::ledger::{e, Ms, Res};
use regex::Regex;
use rusqlite::params;
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::fmt::Write;
use std::sync::{Arc, OnceLock};

const DAYS: i64 = 14;
const LINES: i64 = 1500;
const TRACE: usize = 200_000;

/// Words that the app writes itself, or that tell nothing. Something of the user's with such a name keeps it.
const COMMON: [&str; 62] = [
    "app", "bed", "box", "bus", "care", "code", "crash", "cube", "end", "error", "fan", "file", "files", "filament", "folder", "gcode", "grams", "hour", "hours", "job", "kind", "layer", "lines", "link", "log", "model", "no", "nozzle", "of", "off",
    "ok", "on", "part", "plate", "print", "printer", "printing", "report", "slicer", "spool", "start", "state", "status", "stl", "temperature", "test", "the", "to", "version", "warn", "pla", "pla+", "petg", "abs", "asa", "tpu", "pc", "pa", "pva", "hips", "root", "user",
];

/// Takes the user's own names out of a text. The same name always gets the same number.
#[derive(Default)]
pub struct Cleaner {
    /// In small letters, with what stands for it, by first byte, longest first.
    names: HashMap<u8, Vec<(String, String)>>,
    known: HashSet<String>,
    count: HashMap<&'static str, usize>,
}

impl Cleaner {
    pub fn hide(&mut self, kind: &'static str, name: &str) {
        let small = name.trim().to_ascii_lowercase();
        if small.len() < 2 || COMMON.contains(&small.as_str()) || !self.known.insert(small.clone()) {
            return;
        }
        let n = self.count.entry(kind).or_default();
        *n += 1;
        let all = self.names.entry(small.as_bytes()[0]).or_default();
        all.push((small, format!("[{kind} {n}]")));
    }

    /// A file by its name. What it is called without its ending is hidden, so the ending stays to be seen.
    fn hide_file(&mut self, path: &str) {
        let name = path.rsplit(['/', '\\']).next().unwrap_or(path);
        let stem = ENDINGS.iter().find_map(|x| name.len().checked_sub(x.len() + 1).filter(|at| name.is_char_boundary(*at) && name[*at..].eq_ignore_ascii_case(&format!(".{x}"))).map(|at| &name[..at])).unwrap_or(name);
        // The names that slicers make, such as model.gcode.3mf.
        self.hide("file", stem.strip_suffix(".gcode").unwrap_or(stem));
    }

    /// Line by line. A file that the app does not know can have a name of several words, of which only the last
    /// one is recognised, so such a line is left out but for its beginning.
    fn clean_log(&self, text: &str) -> String {
        self.clean(text).lines().map(|l| {
            if l.replace("[folder]/[file].", "").contains("[file].") { format!("{} (left out: it names a file that the app does not know)", l.chars().take(29).collect::<String>().trim_end()) } else { l.trim_end().to_string() }
        }).collect::<Vec<_>>().join("\n")
    }

    pub fn clean(&self, text: &str) -> String {
        let small = text.to_ascii_lowercase();
        // Of the thousands of names, a text holds few.
        let here: HashMap<u8, Vec<&(String, String)>> = self.names.iter().map(|(k, v)| { let mut v: Vec<_> = v.iter().filter(|x| small.contains(&x.0)).collect(); v.sort_by_key(|x| std::cmp::Reverse(x.0.len())); (*k, v) }).filter(|x| !x.1.is_empty()).collect();
        let word = |c: Option<char>| c.is_some_and(char::is_alphanumeric);
        let (mut out, mut at) = (String::with_capacity(text.len()), 0);
        let mut before = None;
        while let Some(c) = text[at..].chars().next() {
            let hit = here.get(&small.as_bytes()[at]).and_then(|v| v.iter().find(|(n, _)| {
                small[at..].starts_with(n.as_str()) && !(word(before) && word(n.chars().next())) && !(word(n.chars().last()) && word(text[at + n.len()..].chars().next()))
            }));
            if let Some((n, to)) = hit {
                out += to;
                at += n.len();
                before = Some(']');
            } else {
                out.push(c);
                at += c.len_utf8();
                before = Some(c);
            }
        }
        patterns().iter().fold(out, |t, (r, to)| match to {
            Some(to) => r.replace_all(&t, *to).into_owned(),
            // Numbers that look like an address, but are a version or a word.
            None => r.replace_all(&t, |c: &regex::Captures| {
                let s = &c[0];
                let digits = s.chars().filter(char::is_ascii_digit).count();
                if s.contains('.') {
                    let address = s.split('.').all(|p| p.parse::<u16>().is_ok_and(|v| v < 256) && (p == "0" || !p.starts_with('0')));
                    if address { "[address]".into() } else { s.to_string() }
                } else if digits >= 4 && digits < s.len() { "[id]".into() } else { s.to_string() }
            }).into_owned(),
        })
    }
}

const ENDINGS: [&str; 10] = ["gcode", "bgcode", "gco", "3mf", "stl", "step", "stp", "obj", "amf", "txt"];

/// What looks private, even if the app does not know the name.
fn patterns() -> &'static [(Regex, Option<&'static str>)] {
    static ALL: OnceLock<Vec<(Regex, Option<&'static str>)>> = OnceLock::new();
    ALL.get_or_init(|| {
        let ends = ENDINGS.iter().filter(|x| **x != "txt").flat_map(|x| [x.to_string(), x.to_ascii_uppercase()]).collect::<Vec<_>>().join("|");
        let r = |s: &str| Regex::new(s).unwrap();
        vec![
            (r(r#"[A-Za-z][A-Za-z0-9+.-]*://[^\s"'<>]+"#), Some("[link]")),
            (r(r"[A-Za-z0-9._%+-]+@[A-Za-z0-9-]+(?:\.[A-Za-z0-9-]+)+"), Some("[mail]")),
            // Folders on Windows, on a network, and elsewhere, up to the last part.
            (r(r#"(?:\\\\\?\\)?\b[A-Za-z]:(?:[\\/]+[^\\/:*?"'<>|\r\n]+)*[\\/]+"#), Some("[folder]/")),
            (r(r#"\\\\[^\s\\/:*?"'<>|]+(?:\\+[^\\/:*?"'<>|\r\n]+)*\\+"#), Some("[folder]/")),
            (r(r#"/(?:home|Users|root|mnt|media|tmp|var|run)(?:/+[^/:*?"'<>|\r\n]+)*/+"#), Some("[folder]/")),
            // A name with spaces after a folder, and any other name of a print file.
            (r(&format!(r#"\[folder\]/[^\\/:*?"'<>|\r\n\[\]]+?\.({ends})\b"#)), Some("[folder]/[file].$1")),
            (r(&format!(r#"(^|[\s\\/:*?"'<>|\[(),;=])[^\s\\/:*?"'<>|\[\](),;=]+\.({ends})\b"#)), Some("$1[file].$2")),
            (r(r"\b[0-9a-fA-F]{8}(?:-[0-9a-fA-F]{4}){3}-[0-9a-fA-F]{12}\b"), Some("[id]")),
            (r(r"\b[0-9a-fA-F]{2}(?:[:-][0-9a-fA-F]{2}){5}\b"), Some("[address]")),
            (r(r"\b[0-9a-fA-F]{1,4}(?::[0-9a-fA-F]{0,4}){3,7}\b"), Some("[address]")),
            (r(r"\b\d{1,3}(?:\.\d{1,3}){3}\b|\b[A-Za-z0-9]{12,}\b"), None),
        ]
    })
}

/// The form for a report (`problem`), or for how a printer or slicer works (`feedback`), with the versions filled in. Tests give a page; a published app has its own.
pub(crate) fn page(form: &str) -> Option<String> {
    let system: String = system().chars().map(|c| if c.is_ascii_alphanumeric() || c == '.' { c } else { '+' }).collect();
    crate::updates::page().map(|page| format!("{page}/issues/new?template={form}.yml&version={}&system={system}", env!("CARGO_PKG_VERSION")))
}

impl App {
    /// `view`: what the window knows about itself.
    pub(crate) fn report(self: &Arc<Self>, view: &Value) -> Res<Value> {
        let now = crate::app::now();
        let snap = self.engine().snapshot(now)?;
        let hide = self.private()?;
        let mut out = String::new();
        let mut line = |s: String| { let _ = writeln!(out, "{s}"); };
        let system = system();
        line("Printer Buddy: problem report".into());
        line("Names, addresses, serial numbers and folders were replaced. Please read it before you give it away.\n".into());
        line(format!("Version      {}", env!("CARGO_PKG_VERSION")));
        line(format!("Made         {}", crate::engine::local(now).format("%Y-%m-%d %H:%M %:z")));
        line(format!("System       {system}, {}", std::env::consts::ARCH));
        line(format!("Computer     {} processors, {}", std::thread::available_parallelism().map_or(0, |n| n.get()), memory().map_or("memory unknown".into(), |m| format!("{m:.0} GB of memory"))));
        let word = |v: &Value| match v { Value::String(s) => s.clone(), Value::Null => "-".into(), v => v.to_string() };
        for (k, name) in [("language", "Language"), ("size", "Window"), ("graphics", "Graphics"), ("agent", "Browser part")] {
            if !view[k].is_null() {
                line(format!("{name:<12} {}", hide.clean(&word(&view[k]).replace(char::is_control, " ").chars().take(300).collect::<String>())));
            }
        }

        line("\n== Printers ==".into());
        for p in snap["printers"].as_array().into_iter().flatten() {
            line(hide.clean(&word(&p["name"])));
            // Only what is listed here, so that nothing new gets into the file by accident.
            for k in ["kind", "model", "firmware", "state", "status", "step", "note", "link", "needs_code", "alarms", "nozzle", "bed", "camera", "filament", "rate", "care"] {
                let v = word(&p[k]);
                let v = if ["firmware", "alarms", "nozzle", "bed"].contains(&k) { v } else { hide.clean(&v) };
                line(format!("  {k:<11} {v}"));
            }
            line(format!("  {:<11} {}", "job", if p["job"].is_null() { "none".into() } else { format!("{} %, layer {}", word(&p["job"]["progress"]), word(&p["job"]["layer"])) }));
        }

        let en = self.engine();
        line("\n== Slicers ==".into());
        for p in en.printers()? {
            let t = en.target(Some(p.id))?;
            let is = match en.bench.setup(&t) {
                None => "none found".into(),
                Some(s) => format!("{}, {}", s.slicer.make.name(), match &s.profile {
                    Ok(p) => format!("settings for {}{}", word(&p.machine["printer_model"]), if s.sure { "" } else { ", which is another printer" }),
                    Err(why) => format!("settings not read: {why}"),
                }),
            };
            line(hide.clean(&format!("{}: {is}", p.name)));
        }

        line("\n== What the app holds ==".into());
        let count = |table: &str| en.led.db.query_row(&format!("SELECT count(*) FROM {table}"), [], |r| r.get::<_, i64>(0)).unwrap_or(-1);
        for (table, name) in [("printers", "printers, removed ones too"), ("spools", "spools"), ("jobs", "prints"), ("folders", "print folders"), ("files", "files"), ("plates", "plates"), ("projects", "projects"), ("exact", "files with exact numbers"), ("tunes", "files with own settings"), ("events", "log lines")] {
            line(format!("{:>7}  {name}", count(table)));
        }
        line(format!("{:>7}  kB of data", ["buddy.db", "buddy.db-wal"].iter().filter_map(|f| std::fs::metadata(self.dir.join(f)).ok()).map(|m| m.len()).sum::<u64>() / 1000));
        let set = &snap["settings"];
        line(format!("Settings: {}", ["theme", "notify", "fw_check", "camera", "slice_close", "on_close", "low"].map(|k| format!("{k} {}", word(&set[k]))).join(", ")));

        line(format!("\n== Technical log ==\n{}", hide.clean_log(&crate::trace::read(&self.dir.join("logs"), TRACE)).trim_end()));

        line(format!("\n== Log of the last {DAYS} days, up to {LINES} lines =="));
        let names: HashMap<i64, String> = en.printers()?.into_iter().map(|p| (p.id, p.name)).collect();
        let mut q = en.led.db.prepare("SELECT t, kind, printer, text FROM (SELECT * FROM events WHERE t>?1 ORDER BY id DESC LIMIT ?2) ORDER BY id").map_err(e)?;
        let rows = q.query_map(params![now - DAYS * 86_400_000, LINES], |r| Ok((r.get::<_, Ms>(0)?, r.get::<_, String>(1)?, r.get::<_, Option<i64>>(2)?, r.get::<_, String>(3)?))).map_err(e)?;
        let mut all = String::new();
        for r in rows {
            let (t, kind, p, text) = r.map_err(e)?;
            let who = p.map(|p| names.get(&p).map_or("removed printer: ".into(), |n| format!("{n}: "))).unwrap_or_default();
            let _ = writeln!(all, "{}  {kind:<8} {who}{text}", crate::engine::local(t).format("%Y-%m-%d %H:%M:%S"));
        }
        line(hide.clean_log(&all));
        Ok(json!({"text": out, "name": format!("printer-buddy-report-{}.txt", crate::engine::local(now).format("%Y-%m-%d")), "page": page("problem")}))
    }

    /// Everything that the app knows by a name of the user's.
    fn private(&self) -> Res<Cleaner> {
        let mut c = Cleaner::default();
        let en = self.engine();
        let texts = |sql: &str| -> Res<Vec<String>> {
            let mut q = en.led.db.prepare(sql).map_err(e)?;
            let all = q.query_map([], |r| Ok(r.get::<_, Option<String>>(0)?.unwrap_or_default())).map_err(e)?.collect::<Result<_, _>>().map_err(e);
            all
        };
        for s in texts("SELECT serial FROM printers")? {
            if let Some(code) = self.secrets.get(&s) {
                c.hide("code", &code);
            }
            c.hide("serial", &s);
        }
        texts("SELECT name FROM printers ORDER BY id")?.iter().for_each(|s| c.hide("printer", s));
        texts("SELECT host FROM printers ORDER BY id")?.iter().for_each(|s| c.hide("address of printer", s));
        texts("SELECT path FROM folders ORDER BY id")?.iter().for_each(|s| { c.hide("folder", s); c.hide("folder name", s.trim_end_matches(['/', '\\']).rsplit(['/', '\\']).next().unwrap_or("")); });
        for sql in ["SELECT path FROM files", "SELECT plate FROM files", "SELECT json_extract(data, '$.file') FROM jobs", "SELECT file FROM past", "SELECT path FROM plates", "SELECT json_extract(value, '$.path') FROM projects, json_each(projects.files)", "SELECT path FROM shapes"] {
            // The part of a file is its plate; most have none.
            texts(sql)?.iter().filter(|s| !s.is_empty() && !s.chars().all(|c| c.is_ascii_digit())).for_each(|s| c.hide_file(s));
        }
        for sql in ["SELECT name FROM spools ORDER BY id", "SELECT batch FROM spools"] {
            texts(sql)?.iter().for_each(|s| c.hide("spool", s));
        }
        // Names that were changed later still stand in the log.
        let once = Regex::new(r"^(?:\d+ x )?(.+?)(?: added$| weighed: | measured with |: empty reel weighs | marked as empty$| is on the printer$)").unwrap();
        texts("SELECT DISTINCT text FROM events WHERE kind='spool' ORDER BY id")?.iter().filter_map(|t| once.captures(t)).for_each(|n| c.hide("spool", &n[1]));
        texts("SELECT name FROM projects ORDER BY id")?.iter().for_each(|s| c.hide("project", s));
        texts("SELECT name FROM reels")?.iter().for_each(|s| c.hide("reel", s));
        texts("SELECT name FROM care")?.iter().for_each(|s| c.hide("task", s));
        en.presets().iter().for_each(|p| c.hide("preset", &p.name));
        for p in en.printers()? {
            if let Some(Ok(p)) = en.bench.setup(&en.target(Some(p.id))?).map(|s| s.profile.as_ref()) {
                p.names().iter().for_each(|n| c.hide("slicer settings", n));
            }
        }
        for (k, kind) in [("USERNAME", "user name"), ("USER", "user name"), ("COMPUTERNAME", "computer name"), ("HOSTNAME", "computer name")] {
            if let Ok(v) = std::env::var(k) {
                c.hide(kind, &v);
            }
        }
        for k in ["USERPROFILE", "HOME"] {
            if let Some(n) = std::env::var(k).ok().and_then(|v| v.rsplit(['/', '\\']).next().map(str::to_string)) {
                c.hide("user name", &n);
            }
        }
        Ok(c)
    }
}

#[cfg(windows)]
fn system() -> String {
    use windows_sys::Win32::System::Registry::*;
    let get = |name: &str| {
        let wide = |s: &str| s.encode_utf16().chain([0]).collect::<Vec<u16>>();
        let (mut b, mut n) = ([0u16; 128], 256u32);
        let r = unsafe { RegGetValueW(HKEY_LOCAL_MACHINE, wide(r"SOFTWARE\Microsoft\Windows NT\CurrentVersion").as_ptr(), wide(name).as_ptr(), RRF_RT_REG_SZ, std::ptr::null_mut(), b.as_mut_ptr().cast(), &mut n) };
        (r == 0).then(|| String::from_utf16_lossy(&b[..b.iter().position(|c| *c == 0).unwrap_or(0)])).unwrap_or_default()
    };
    let build = get("CurrentBuild");
    // Windows 11 still calls itself 10 there.
    format!("Windows {} {} build {build}", if build.parse::<u32>().is_ok_and(|b| b >= 22000) { 11 } else { 10 }, get("DisplayVersion")).replace("  ", " ")
}
#[cfg(not(windows))]
fn system() -> String {
    std::fs::read_to_string("/etc/os-release").ok().and_then(|t| t.lines().find_map(|l| l.strip_prefix("PRETTY_NAME=").map(|v| v.trim_matches('"').to_string()))).unwrap_or(std::env::consts::OS.into())
}

/// In GB.
#[cfg(windows)]
fn memory() -> Option<f64> {
    use windows_sys::Win32::System::SystemInformation::*;
    let mut m: MEMORYSTATUSEX = unsafe { std::mem::zeroed() };
    m.dwLength = std::mem::size_of::<MEMORYSTATUSEX>() as u32;
    (unsafe { GlobalMemoryStatusEx(&mut m) } != 0).then(|| m.ullTotalPhys as f64 / f64::from(1 << 30))
}
#[cfg(not(windows))]
fn memory() -> Option<f64> {
    let t = std::fs::read_to_string("/proc/meminfo").ok()?;
    Some(t.lines().find(|l| l.starts_with("MemTotal"))?.split_whitespace().nth(1)?.parse::<f64>().ok()? / f64::from(1 << 20))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn names_and_addresses_are_taken_out() {
        let mut c = Cleaner::default();
        c.hide("printer", "Attic");
        c.hide("printer", "Print");
        c.hide_file(r"D:\Things\Grandma's lamp v2.gcode.3mf");
        c.hide_file("Été.stl");
        c.hide("spool", "Blue");
        c.hide("spool", "Blue sky");
        for (from, to) in [
            ("ATTIC: Grandma's lamp v2.gcode.3mf finished: 3.1 g from Blue sky", "[printer 1]: [file 1].gcode.3mf finished: 3.1 g from [spool 2]"),
            ("Atticus print bluer Blue.", "Atticus print bluer [spool 1]."),
            ("Été.stl été", "[file 2].stl été"),
            (r"cannot read C:\Users\Jo Doe\My prints\secret thing.STL: gone", "cannot read [folder]/[file].STL: gone"),
            (r#"{"at":"C:\\Users\\jo\\x.log"}"#, r#"{"at":"[folder]/x.log"}"#),
            (r"\\nas\share\a b\c.txt and /home/jo/prints/one two.gcode", "[folder]/c.txt and [folder]/[file].gcode"),
            ("other_thing-1.3mf, http://10.0.0.7:7125/server?token=abc", "[file].3mf, [link]"),
            ("192.168.1.20 fe80::1:2ff:fe03:4 00:1A:2b:3c:4d:5e jo@example.org", "[address] [address] [address] [mail]"),
            ("firmware 01.03.02.51, version 0.2.32, at 12:30:59, layer 120/651, 2026-12-31", "firmware 01.03.02.51, version 0.2.32, at 12:30:59, layer 120/651, 2026-12-31"),
            ("CC2ABC0012345678 123e4567-e89b-12d3-a456-426614174000 configuration", "[id] [id] configuration"),
            ("slicer.rs:120:7 crates/core/src/app.rs", "slicer.rs:120:7 crates/core/src/app.rs"),
        ] {
            assert_eq!(c.clean(from), to, "{from}");
        }
        assert_eq!(c.clean_log("2026-12-31 12:00:00  files    My secret thing.stl is new\r\n2026-12-31 12:00:01  files    Été.stl is new"), "2026-12-31 12:00:00  files (left out: it names a file that the app does not know)\n2026-12-31 12:00:01  files    [file 2].stl is new");
    }
}
