//! Projects: files that belong to one larger thing, with how many of each are needed and how many are printed.
use crate::engine::{Engine, NEED_FACTOR, RESERVE_G};
use crate::ledger::{e, Job, Ms, Res};
use regex::Regex;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::{HashMap, HashSet};
use std::path::Path;
use std::sync::OnceLock;

/// So many lines go to the Dashboard.
const SHOWN: usize = 60;
const MOST_FILES: usize = 2000;
/// So many finished prints are counted at once.
const AT_ONCE: usize = 200;

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Part {
    pub path: String,
    /// Which plate of a sliced 3MF, or empty.
    #[serde(default)]
    pub plate: String,
    /// So many are needed, and so many are printed.
    pub count: u32,
    #[serde(default)]
    pub done: u32,
    /// Prints that ended before count for nothing.
    pub since: Ms,
    /// What each copy needs besides itself. None: not settled yet, and told by the names where they are clear.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub needs: Option<Vec<Need>>,
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct Need {
    pub path: String,
    #[serde(default)]
    pub plate: String,
    pub each: u32,
}

/// The words of a file's name, in small letters.
fn words(path: &str) -> Vec<String> {
    bare(path).split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty()).map(Into::into).collect()
}

fn one_of(word: &str) -> &str {
    word.strip_suffix('s').unwrap_or(word)
}

/// "Rack_15_Jars" needs 15 of "Small_Jar". Only when the numbers in the project say the same, and only one file can be meant:
/// two racks and 30 jars.
fn settle(parts: &mut [Part]) {
    if parts.iter().all(|p| p.needs.is_some()) {
        return;
    }
    let names: Vec<Vec<String>> = parts.iter().map(|p| words(&p.path)).collect();
    // The first word is often a number that only sorts the files.
    let asks: Vec<Vec<(u32, &str)>> = names.iter().map(|n| n.windows(2).skip(1).filter_map(|w| Some((w[0].parse::<u32>().ok().filter(|x| (2..=500).contains(x) && !w[0].starts_with('0'))?, one_of(&w[1])))).filter(|x| x.1.len() > 2 && x.1.chars().all(char::is_alphabetic)).collect()).collect();
    if asks.iter().all(Vec::is_empty) {
        return;
    }
    // Who could be meant by a word and a number of copies. A project can have thousands of files.
    let mut named: HashMap<(&str, u32), Vec<usize>> = HashMap::new();
    for (k, (p, all)) in parts.iter().zip(&names).enumerate() {
        for w in all.iter().map(|w| one_of(w)) {
            let to = named.entry((w, p.count)).or_default();
            // Two and the file itself are enough to know that nobody can tell.
            if to.len() < 3 && to.last() != Some(&k) && !asks[k].iter().any(|x| x.1 == w) {
                to.push(k);
            }
        }
    }
    let mut found: Vec<(usize, usize, u32)> = Vec::new();
    for (n, p) in parts.iter().enumerate().filter(|(_, p)| p.needs.is_none()) {
        for &(each, word) in &asks[n] {
            let mut hits = named.get(&(word, each.saturating_mul(p.count))).into_iter().flatten().filter(|k| **k != n);
            if let (Some(k), None) = (hits.next(), hits.next()) {
                found.push((n, *k, each));
            }
        }
    }
    let mut claims: HashMap<usize, u32> = HashMap::new();
    found.iter().for_each(|x| *claims.entry(x.1).or_default() += 1);
    for &(n, k, each) in &found {
        // Two that both claim all of them: nobody can tell whose they are.
        if claims[&k] == 1 {
            let need = Need { path: parts[k].path.clone(), plate: parts[k].plate.clone(), each };
            parts[n].needs.get_or_insert_default().push(need);
        }
    }
}

/// What each file needs, by the place in the list.
fn linked(parts: &[Part]) -> Vec<Vec<(usize, u32)>> {
    if parts.iter().all(|p| p.needs.as_ref().is_none_or(Vec::is_empty)) {
        return vec![Vec::new(); parts.len()];
    }
    let mut at = HashMap::new();
    for (k, p) in parts.iter().enumerate() {
        at.entry((p.path.as_str(), p.plate.as_str())).or_insert(k);
    }
    parts.iter().map(|p| p.needs.iter().flatten().filter_map(|n| Some((*at.get(&(n.path.as_str(), n.plate.as_str()))?, n.each))).collect()).collect()
}

/// Another number of copies, also of all that each copy needs.
fn recount(parts: &mut [Part], n: usize, to: i64) -> Res<()> {
    let links = linked(parts);
    // Every file after all that need it, so that each is counted once, however many ways lead to it.
    let (mut order, mut seen, mut todo) = (Vec::new(), vec![false; parts.len()], vec![(n, 0)]);
    seen[n] = true;
    while let Some((k, next)) = todo.last_mut() {
        match links[*k].get(*next) {
            Some(&(x, _)) => {
                *next += 1;
                if !std::mem::replace(&mut seen[x], true) {
                    todo.push((x, 0));
                }
            }
            None => order.extend(todo.pop().map(|x| x.0)),
        }
    }
    let mut more = vec![0i64; parts.len()];
    more[n] = to - i64::from(parts[n].count);
    for &k in order.iter().rev() {
        let to = i64::from(parts[k].count).saturating_add(more[k]);
        if to > 999 {
            return Err(format!("{} would need more than 999 copies.", parts[k].path.rsplit(['/', '\\']).next().unwrap_or("")));
        }
        let to = to.max(1) as u32;
        let by = i64::from(to) - i64::from(parts[k].count);
        parts[k].count = to;
        for &(x, each) in links[k].iter().filter(|_| by != 0) {
            more[x] = more[x].saturating_add(by * i64::from(each));
        }
    }
    Ok(())
}

/// Whether `n` needs itself in the end.
fn circles(parts: &[Part], n: usize) -> bool {
    let links = linked(parts);
    let (mut todo, mut seen) = (vec![n], vec![false; parts.len()]);
    while let Some(k) = todo.pop() {
        for &(x, _) in &links[k] {
            if x == n {
                return true;
            }
            if !std::mem::replace(&mut seen[x], true) {
                todo.push(x);
            }
        }
    }
    false
}

#[derive(Debug, Clone)]
pub struct Project {
    pub id: i64,
    pub name: String,
    pub parts: Vec<Part>,
}

/// A name as it is on the printer, without folder and ending.
fn bare(p: &str) -> String {
    let n = p.rsplit(['/', '\\']).next().unwrap_or(p);
    let n = Path::new(n).file_stem().map_or(n.into(), |s| s.to_string_lossy().into_owned());
    // "part.gcode.3mf"
    crate::send::plain(n.strip_suffix(".gcode").unwrap_or(&n)).to_lowercase()
}

/// The names of files that a print on the printer can come from, the longest first. Slicers, and this app, add
/// the filament and the time to the name; ELEGOO Slicer also puts printer and nozzle before it, and the layer height
/// after the filament: "ECC2_0.4_bin_Elegoo PLA _0.2_2h24m.gcode".
fn origins(print: &str) -> Vec<String> {
    static ENDS: OnceLock<[Regex; 2]> = OnceLock::new();
    let [before, after] = ENDS.get_or_init(|| {
        [r"^(?:[^_]+_)?\d\.\d+_", r"^(?:_plate[_ ]?\d+)?(?:_[^_]+)?(?:_\d+(?:\.\d+)?(?:mm)?)?_(?:\d+d)?(?:\d+h)?(?:\d+m)?(?:\d+s)?$"].map(|x| Regex::new(x).unwrap())
    });
    let print = bare(print);
    let timed = print.ends_with(['d', 'h', 'm', 's']);
    let begins = std::iter::once(0).chain(before.find(&print).map(|m| m.end()));
    let mut all: Vec<String> = begins.flat_map(|b| {
        let p = &print[b..];
        let ends = p.match_indices('_').map(|x| x.0).filter(|i| timed && after.is_match(&p[*i..]));
        ends.chain([p.len()]).map(|i| p[..i].to_string()).collect::<Vec<_>>()
    }).collect();
    all.sort_by_key(|x| std::cmp::Reverse(x.len()));
    all
}

/// How many copies a print held, by its weight. Slicers name a print only after its first part. Other settings also
/// change the weight, so it has to come close to the next number.
fn copies(printed: Option<f64>, one: Option<f64>) -> u32 {
    printed.zip(one).filter(|(p, o)| *o > 0.0 && *p > 0.0).map_or(1, |(p, o)| (p / o + 0.3).floor().clamp(1.0, 999.0) as u32)
}

/// Files by their path and plate.
type Rows<'a> = HashMap<(&'a str, &'a str), &'a Value>;

fn by_file(rows: &[Value]) -> Rows<'_> {
    let mut by = HashMap::new();
    for r in rows {
        by.entry((r["path"].as_str().unwrap_or(""), r["plate"].as_str().unwrap_or(""))).or_insert(r);
    }
    by
}

/// Which of these to print so that as much of the spool as possible is used. Each has a weight in grams and a number
/// of copies; the answer has the copies to take of each.
fn fill(cap: usize, items: &[(usize, u32)]) -> Vec<u32> {
    let mut from = vec![usize::MAX; cap + 1];
    let mut reached = vec![false; cap + 1];
    reached[0] = true;
    for (n, &(w, count)) in items.iter().enumerate() {
        let mut used = vec![0u32; cap + 1];
        for c in w.max(1)..=cap {
            let before = c - w.max(1);
            if !reached[c] && reached[before] && used[before] < count {
                (reached[c], used[c], from[c]) = (true, used[before] + 1, n);
            }
        }
    }
    let mut out = vec![0; items.len()];
    let mut at = (0..=cap).rev().find(|c| reached[*c]).unwrap_or(0);
    while at > 0 {
        out[from[at]] += 1;
        at -= items[from[at]].0.max(1);
    }
    out
}

fn count_of(v: &Value) -> Res<u32> {
    v.as_u64().filter(|n| *n <= 999).map(|n| n as u32).ok_or_else(|| "Give a number up to 999.".into())
}

fn part_at(p: &Project, a: &Value) -> Res<usize> {
    p.parts.iter().position(|x| a["path"] == x.path.as_str() && a["plate"].as_str().unwrap_or("") == x.plate).ok_or_else(|| "This file is not in the project any more.".into())
}

impl Engine {
    /// The oldest first.
    pub(crate) fn projects(&self) -> Res<Vec<Project>> {
        let mut q = self.led.db.prepare_cached("SELECT id, name, files FROM projects ORDER BY id").map_err(e)?;
        let all = q.query_map([], |r| Ok((r.get(0)?, r.get(1)?, r.get::<_, String>(2)?))).map_err(e)?;
        all.map(|r| r.map_err(e).and_then(|(id, name, files)| {
            let mut parts: Vec<Part> = serde_json::from_str(&files).map_err(e)?;
            settle(&mut parts);
            Ok(Project { id, name, parts })
        })).collect()
    }

    fn project(&self, a: &Value) -> Res<Project> {
        self.projects()?.into_iter().find(|p| a["project"] == p.id).ok_or_else(|| "This project does not exist any more.".into())
    }

    fn keep(&self, p: &Project) -> Res<()> {
        self.led.db.execute("UPDATE projects SET name=?2, files=?3 WHERE id=?1", params![p.id, p.name, serde_json::to_string(&p.parts).map_err(e)?]).map_err(e).map(|_| ())
    }

    fn project_name(&self, a: &Value, own: Option<i64>) -> Res<String> {
        let name = a["name"].as_str().unwrap_or("").trim().to_string();
        if name.is_empty() || name.chars().count() > 60 {
            return Err("Give the project a name of up to 60 characters.".into());
        }
        if self.projects()?.iter().any(|p| Some(p.id) != own && p.name.to_lowercase() == name.to_lowercase()) {
            return Err("Another project has this name already.".into());
        }
        Ok(name)
    }

    /// Changes to projects. None if `name` is not one of them.
    pub(crate) fn project_call(&self, name: &str, a: &Value, t: Ms) -> Option<Res<Value>> {
        Some(match name {
            // For a menu: every project, and whether the file is in it.
            "project_list" => self.projects().map(|all| all.iter().map(|p| json!({"id": p.id, "name": p.name, "has": part_at(p, a).is_ok()})).collect()),
            "project_add" => self.project_add(a, t),
            "project_files" => self.project(a).and_then(|p| self.take_in(p, a, t)),
            "project_name" => self.project(a).and_then(|p| Ok(Project { name: self.project_name(a, Some(p.id))?, ..p })).and_then(|p| self.keep(&p)).map(|()| Value::Null),
            "project_set" => self.project_set(a),
            "project_needs" => self.project_needs(a),
            "project_drop" => self.project(a).and_then(|mut p| {
                p.parts.retain(|x| a["path"] != x.path.as_str() || a["plate"].as_str().unwrap_or("") != x.plate);
                for n in p.parts.iter_mut().filter_map(|x| x.needs.as_mut()) {
                    n.retain(|x| a["path"] != x.path.as_str() || a["plate"].as_str().unwrap_or("") != x.plate);
                }
                self.keep(&p)
            }).map(|()| Value::Null),
            "project_remove" => self.project(a).and_then(|p| self.led.db.execute("DELETE FROM projects WHERE id=?1", [p.id]).map_err(e)).map(|_| Value::Null),
            _ => return None,
        })
    }

    fn project_add(&self, a: &Value, t: Ms) -> Res<Value> {
        let name = self.project_name(a, None)?;
        self.led.db.execute("INSERT INTO projects(name, files) VALUES(?1, '[]')", [&name]).map_err(e)?;
        let id = self.led.db.last_insert_rowid();
        if a["files"].is_array() {
            self.take_in(Project { id, name, parts: Vec::new() }, a, t)?;
        }
        Ok(json!(id))
    }

    /// Adds files that are not in it yet, and tells how many.
    fn take_in(&self, mut p: Project, a: &Value, t: Ms) -> Res<Value> {
        let before = p.parts.len();
        let there: HashSet<(&str, &str)> = self.files.iter().map(|x| (x.path.as_str(), x.plate.as_str())).collect();
        let mut has: HashSet<(String, String)> = p.parts.iter().map(|x| (x.path.clone(), x.plate.clone())).collect();
        for f in a["files"].as_array().into_iter().flatten() {
            let (path, plate) = (f["path"].as_str().unwrap_or(""), f["plate"].as_str().unwrap_or(""));
            if !there.contains(&(path, plate)) {
                return Err("This file is no longer in your folders.".into());
            }
            if has.insert((path.into(), plate.into())) {
                p.parts.push(Part { path: path.into(), plate: plate.into(), count: if f["count"].is_null() { 1 } else { count_of(&f["count"])?.max(1) }, done: 0, since: t, needs: None });
            }
        }
        if p.parts.len() > MOST_FILES {
            return Err("A project can hold up to 2000 files.".into());
        }
        settle(&mut p.parts);
        self.keep(&p)?;
        Ok(json!(p.parts.len() - before))
    }

    fn project_set(&self, a: &Value) -> Res<Value> {
        let mut p = self.project(a)?;
        let n = part_at(&p, a)?;
        let old: Vec<u32> = p.parts.iter().map(|x| x.count).collect();
        if !a["count"].is_null() {
            recount(&mut p.parts, n, i64::from(count_of(&a["count"])?))?;
        }
        if !a["done"].is_null() {
            p.parts[n].done = count_of(&a["done"])?;
        }
        self.keep(&p)?;
        // What changed along with it.
        Ok(p.parts.iter().zip(old).enumerate().filter(|(k, (x, old))| *k != n && x.count != *old).map(|(k, (x, old))| json!({"file": k, "from": old, "to": x.count})).collect())
    }

    /// What each copy of one file needs of the others. The numbers of copies stay as they are.
    fn project_needs(&self, a: &Value) -> Res<Value> {
        let mut p = self.project(a)?;
        let n = part_at(&p, a)?;
        let mut needs: Vec<Need> = Vec::new();
        let mut taken = HashSet::new();
        for x in a["needs"].as_array().into_iter().flatten() {
            let k = part_at(&p, x)?;
            let each = count_of(&x["each"])?;
            if k == n {
                return Err("A file cannot need itself.".into());
            }
            if each > 0 && taken.insert(k) {
                needs.push(Need { path: p.parts[k].path.clone(), plate: p.parts[k].plate.clone(), each });
            }
        }
        p.parts[n].needs = Some(needs);
        if circles(&p.parts, n) {
            return Err("These files would need each other in a circle.".into());
        }
        self.keep(&p)?;
        Ok(Value::Null)
    }

    /// The names of all files, as they are on a printer.
    fn bare_names(&self) -> HashSet<String> {
        self.files.iter().map(|f| bare(&f.path)).collect()
    }

    /// What a print is for: which project, which of its files, and how many copies. A project that still needs it comes first.
    fn meant_for(&self, all: &[Project], j: &Job, at: Ms, rows: &Rows, names: &HashSet<String>) -> Res<Vec<(usize, usize, u32)>> {
        // "bin_lid" is not a "bin", if there is a file of that name.
        let from = origins(&j.file);
        let best = from.iter().find(|x| names.contains(*x)).map_or(0, String::len);
        let named = |path: &str| { let own = bare(path); own.len() >= best && from.contains(&own) };
        let find = |is: &dyn Fn(&Part) -> bool| {
            let mut hit: Option<(usize, usize, bool)> = None;
            for (n, p) in all.iter().enumerate() {
                for (k, x) in p.parts.iter().enumerate().filter(|(_, x)| x.since <= at && is(x)) {
                    let open = x.done < x.count;
                    if hit.is_none_or(|(_, _, had)| open && !had) {
                        hit = Some((n, k, open));
                    }
                }
            }
            hit.map(|(n, k, _)| (n, k))
        };
        if let Some((n, k)) = find(&|x| named(&x.path)) {
            let x = &all[n].parts[k];
            let one = rows.get(&(x.path.as_str(), x.plate.as_str())).and_then(|r| r["need"].as_f64());
            return Ok(vec![(n, k, copies(j.total_g(), one).min(x.count.saturating_sub(x.done).max(1)))]);
        }
        // A plate that was put together in this app: everything on it counts.
        let mut on: Vec<(String, u32)> = Vec::new();
        if let Some((_, l)) = self.led.layouts()?.into_iter().find(|(path, _)| named(path)) {
            for i in l.items {
                match on.iter_mut().find(|x| x.0 == i.path) {
                    Some(x) => x.1 += 1,
                    None => on.push((i.path, 1)),
                }
            }
        }
        Ok(on.into_iter().filter_map(|(path, c)| find(&|x| x.path == path).map(|(n, k)| (n, k, c))).collect())
    }

    /// Finished prints count for the project that needs them. Each print is looked at once. After a long time
    /// without the app there can be many, so the rest waits for the next time.
    pub(crate) fn count_prints(&self, t: Ms) -> Res<()> {
        // Most people have no project.
        let any: bool = self.led.db.prepare_cached("SELECT EXISTS(SELECT 1 FROM projects)").and_then(|mut q| q.query_row([], |r| r.get(0))).map_err(e)?;
        if !any {
            return Ok(());
        }
        let mut all = self.projects()?;
        let Some(since) = all.iter().flat_map(|p| &p.parts).map(|x| x.since).min() else { return Ok(()) };
        let new: Vec<Job> = self.led.jobs_where(&format!("live=0 AND json_extract(data,'$.result')='completed' AND json_extract(data,'$.ended')>=?1 AND id NOT IN (SELECT job FROM counted) ORDER BY id LIMIT {AT_ONCE}"), [since])?;
        if new.is_empty() {
            return Ok(());
        }
        let names = self.bare_names();
        let mut seen: HashMap<i64, Vec<Value>> = HashMap::new();
        for j in &new {
            if !seen.contains_key(&j.printer) {
                seen.insert(j.printer, self.seen_from(Some(j.printer), t)?.0);
            }
        }
        let rows: HashMap<i64, Rows> = seen.iter().map(|(p, r)| (*p, by_file(r))).collect();
        let changed = self.led.atomic(|led| {
            let mut changed = HashSet::new();
            for j in new {
                let hits = self.meant_for(&all, &j, j.ended.unwrap_or(t), &rows[&j.printer], &names)?;
                led.db.execute("INSERT OR IGNORE INTO counted(job) VALUES(?1)", [j.id]).map_err(e)?;
                for (n, k, c) in hits {
                    let p = &mut all[n];
                    let x = &mut p.parts[k];
                    x.done = (x.done + c).min(999);
                    let what = if c > 1 { format!(" as {c} copies") } else { String::new() };
                    let text = format!("{} counts for the project {}{what}: {} of {} printed", j.file, p.name, x.done, x.count);
                    self.log(t, "print", Some(j.printer), &text)?;
                    changed.insert(n);
                }
            }
            changed.iter().try_for_each(|n| self.keep(&all[*n]))?;
            Ok(!changed.is_empty())
        })?;
        if changed {
            self.touch();
        }
        Ok(())
    }

    /// Projects as the window shows them. `rows`: all files as the chosen printer sees them.
    pub(crate) fn project_views(&self, rows: &[Value], left: Option<f64>, err: f64) -> Res<Vec<Value>> {
        let (by, all) = (by_file(rows), self.projects()?);
        // What is being printed at this moment, on any printer.
        let mut now: HashMap<(usize, usize), u32> = HashMap::new();
        if !all.is_empty() {
            let live = self.led.jobs_where("live=1", [])?;
            let names = if live.is_empty() { HashSet::new() } else { self.bare_names() };
            for j in live {
                for (n, k, c) in self.meant_for(&all, &j, Ms::MAX, &by, &names)? {
                    *now.entry((n, k)).or_default() += c;
                }
            }
        }
        Ok(all.iter().enumerate().map(|(at, p)| {
            let (mut need, mut time, mut about, mut unknown, mut count, mut done) = (0.0, 0.0, false, 0, 0, 0);
            let mut fits: Vec<(usize, usize, f64, u32)> = Vec::new();
            let links = linked(&p.parts);
            let files: Vec<Value> = p.parts.iter().enumerate().map(|(n, x)| {
                let row = by.get(&(x.path.as_str(), x.plate.as_str()));
                let open = x.count.saturating_sub(x.done);
                count += x.count;
                done += x.done.min(x.count);
                let now = now.get(&(at, n)).copied().unwrap_or(0);
                let g = row.and_then(|r| r["need"].as_f64());
                if open > 0 {
                    match g {
                        Some(g) => {
                            need += g * f64::from(open);
                            time += row.and_then(|r| r["time"].as_f64()).unwrap_or(0.0) * f64::from(open);
                            about |= row.is_some_and(|r| r["about"] == true);
                        }
                        None => unknown += open,
                    }
                    if let Some((r, g)) = row.zip(g).filter(|(r, g)| r["level"] == "fits" && *g > 0.0 && open > now) {
                        fits.push((n, (g * (NEED_FACTOR + r["doubt"].as_f64().unwrap_or(0.0))).ceil().max(1.0) as usize, g, open - now));
                    }
                }
                json!({"path": x.path, "plate": x.plate, "count": x.count, "done": x.done, "now": now, "there": row.is_some(),
                    "needs": links[n].iter().map(|(k, each)| json!({"file": k, "each": each})).collect::<Vec<_>>(),
                    "name": row.map_or_else(|| x.path.rsplit(['/', '\\']).next().unwrap_or("").into(), |r| r["name"].as_str().unwrap_or("").to_string())})
            }).collect();
            fits.sort_by_key(|x| std::cmp::Reverse(x.1));
            fits.truncate(200);
            let cap = left.map_or(0.0, |l| (l - err - RESERVE_G).clamp(0.0, 20_000.0)) as usize;
            let take = fill(cap, &fits.iter().map(|x| (x.1, x.3)).collect::<Vec<_>>());
            let set: Vec<_> = fits.iter().zip(&take).filter(|x| *x.1 > 0).map(|(x, n)| json!({"file": x.0, "copies": n})).collect();
            let uses: f64 = fits.iter().zip(&take).map(|(x, n)| x.2 * f64::from(*n)).sum();
            json!({"id": p.id, "name": p.name, "files": files, "count": count, "done": done, "need": need, "time": time, "about": about, "unknown": unknown,
                "set": set, "after": left.map(|l| l - uses)})
        }).collect())
    }

    /// What the Dashboard shows of the files that still fit on the spool, sliced or not, and of the projects.
    pub(crate) fn fitting(&self, printer: i64, t: Ms) -> Res<Value> {
        let (rows, left, err) = self.seen_from(Some(printer), t)?;
        let need = |r: &Value| r["need"].as_f64().unwrap_or(0.0);
        // What a project has printed is done, unless another one still wants it.
        let views = self.project_views(&rows, left, err)?;
        let parts = || views.iter().flat_map(|p| p["files"].as_array().into_iter().flatten()).map(|f| ((&f["path"], &f["plate"]), f["done"].as_u64() < f["count"].as_u64()));
        let open: HashSet<_> = parts().filter(|x| x.1).map(|x| (x.0.0.as_str(), x.0.1.as_str())).collect();
        let over: HashSet<_> = parts().map(|x| (x.0.0.as_str(), x.0.1.as_str())).filter(|x| !open.contains(x)).collect();
        let mut fit: Vec<&Value> = rows.iter().filter(|r| !over.contains(&(r["path"].as_str(), r["plate"].as_str()))).filter(|r| (r["level"] == "fits" || r["level"] == "tight") && need(r) > 0.0).collect();
        // The largest first: they use up the most of the spool. Close calls come last.
        fit.sort_by(|a, b| (a["level"] == "tight").cmp(&(b["level"] == "tight")).then(need(b).total_cmp(&need(a))).then(a["name"].as_str().cmp(&b["name"].as_str())));
        // The same file can lie in two folders.
        fit.dedup_by(|a, b| a["name"] == b["name"] && a["need"] == b["need"]);
        let least = rows.iter().filter(|r| r["level"] == "change").min_by(|a, b| need(a).total_cmp(&need(b)));
        let by = by_file(&rows);
        let projects: Vec<Value> = views.iter().filter(|p| p["done"].as_u64() < p["count"].as_u64()).cloned().map(|mut p| {
            for f in p["files"].as_array_mut().into_iter().flatten() {
                f["row"] = json!(by.get(&(f["path"].as_str().unwrap_or(""), f["plate"].as_str().unwrap_or(""))));
            }
            p
        }).collect();
        Ok(json!({"free": left, "count": fit.len(), "files": fit.iter().take(SHOWN).collect::<Vec<_>>(), "least": least, "all": rows.len(),
            "reading": rows.iter().filter(|r| r["label"] == "Reading...").count(), "projects": projects}))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_print_is_known_by_its_file() {
        for (print, path, is) in [
            ("Bin_PLA_1h20m.gcode", r"D:\Garden\Bin.stl", true),
            ("ECC2_0.4_Bin_Elegoo PLA _0.2_22h24m.gcode", "/p/Bin.3mf", true),
            ("ECC2_0.4_05_Bin_x2_Elegoo PLA _0.2_2h24m.gcode", "/p/05_Bin_x2.3mf", true),
            ("ECC2_0.4_05_Bin_x2_Elegoo PLA _0.2_2h24m.gcode", "/p/Bin_x2.3mf", false),
            ("ECC2_0.4_Cabin_Elegoo PLA _0.2_22h24m.gcode", "/p/Bin.3mf", false),
            ("0.4_Bin_PETG_0.28mm_24m13s.gcode", "/p/Bin.3mf", true),
            ("Bin.gcode", "/p/bin.gcode", true),
            ("Bin.gcode", "/p/Bin.gcode.3mf", true),
            ("Bin_plate_2_PLA+_3h9m.gcode", "/p/Bin.3mf", true),
            ("Bin_1d2h3m.gcode", "/p/Bin.3mf", true),
            ("B_cher_PLA_9m.gcode", "/p/Bücher.stl", true),
            ("Bin_lid_PLA_1h20m.gcode", "/p/Bin_lid.stl", true),
            ("Bin_lid.gcode", "/p/Bin.stl", false),
            ("Bin_2.gcode", "/p/Bin.stl", false),
            ("Bin2_PLA_1h.gcode", "/p/Bin.stl", false),
            ("Cabin_PLA_1h.gcode", "/p/Bin.stl", false),
            ("Bin_PLA_.gcode", "/p/Bin.stl", false),
        ] {
            assert_eq!(origins(print).contains(&bare(path)), is, "{print} from {path}");
        }
    }

    fn parts(all: &[(&str, u32)]) -> Vec<Part> {
        all.iter().map(|(n, count)| Part { path: format!("/p/{n}.3mf"), plate: String::new(), count: *count, done: 0, since: 0, needs: None }).collect()
    }

    #[test]
    fn names_tell_what_belongs_together() {
        let links = |all: &[(&str, u32)]| { let mut p = parts(all); settle(&mut p); p.iter().enumerate().flat_map(|(n, x)| x.needs.iter().flatten().map(|y| (n, p.iter().position(|z| z.path == y.path).unwrap(), y.each)).collect::<Vec<_>>()).collect::<Vec<_>>() };
        let rack_set = [("2_Rack_12_Dishes_x3", 3), ("3_Rack_4_Dishes_x3", 3), ("4_Clay_Dish_x36", 36), ("5_Glass_Dish_x12", 12)];
        assert!(links(&rack_set).is_empty(), "dishes are not written like a dish");
        let rack_set = [("2_Rack_12_Jars_x3", 3), ("3_Rack_4_Jars_x3", 3), ("4_Clay_Jar_x36", 36), ("5_Glass_Jar_x12", 12), ("6_Cork_x48", 48)];
        assert_eq!(links(&rack_set), [(0, 2, 12), (1, 3, 4)]);
        // Other numbers, two that could be meant, two that claim the same, and a number that only sorts.
        for all in [&[("Rack_12_Jars", 3), ("Jar", 35)][..], &[("Rack_12_Jars", 3), ("Jar_A", 36), ("Jar_B", 36)], &[("Rack_12_Jars", 3), ("Board_12_Jars", 3), ("Jar", 36)], &[("5_Jar_Rack", 3), ("Jar", 15)], &[("Rack_12_mm", 3), ("mm", 36)]] {
            assert!(links(all).is_empty(), "{all:?}");
        }
        // What the user has settled stays, also when that is nothing.
        let mut p = parts(&rack_set);
        p[0].needs = Some(vec![]);
        settle(&mut p);
        assert_eq!((p[0].needs.as_ref().unwrap().len(), p[1].needs.as_ref().unwrap().len()), (0, 1));
    }

    #[test]
    fn what_belongs_together_is_counted_together() {
        let need = |n: &str, each| Need { path: format!("/p/{n}.3mf"), plate: String::new(), each };
        let mut p = parts(&[("rack", 2), ("tray", 30), ("label", 42), ("shelf", 2)]);
        p[0].needs = Some(vec![need("tray", 15), need("label", 1)]);
        p[1].needs = Some(vec![need("label", 1)]);
        let counts = |p: &[Part]| p.iter().map(|x| x.count).collect::<Vec<_>>();
        recount(&mut p, 0, 3).unwrap();
        assert_eq!(counts(&p), [3, 45, 58, 2], "over two ways");
        recount(&mut p, 0, 2).unwrap();
        assert_eq!(counts(&p), [2, 30, 42, 2]);
        recount(&mut p, 1, 31).unwrap();
        assert_eq!(counts(&p), [2, 31, 43, 2], "a spare one changes only what it needs itself");
        assert!(recount(&mut p.clone(), 0, 99).unwrap_err().contains("tray.3mf would need more than 999"));
        p[1].count = 3;
        recount(&mut p, 0, 1).unwrap();
        assert_eq!(p[1].count, 1, "never less than one");
        assert!(!circles(&p, 0));
        p[2].needs = Some(vec![need("rack", 1)]);
        assert!(circles(&p, 0) && circles(&p, 1) && !circles(&p, 3));
        recount(&mut p, 0, 2).unwrap();
    }

    /// As large as a project may be. Each file needs the two after it, so there are more ways than anyone could walk.
    #[test]
    fn large_projects_are_counted_at_once() {
        let names: Vec<String> = (0..MOST_FILES).map(|n| format!("{n}_Rack_{}_Jars", 2 + n % 400)).collect();
        let mut p = parts(&names.iter().map(|n| (n.as_str(), 1)).collect::<Vec<_>>());
        let t = std::time::Instant::now();
        settle(&mut p);
        for n in 0..p.len() {
            p[n].needs = Some((n + 1..(n + 3).min(MOST_FILES)).map(|k| Need { path: p[k].path.clone(), plate: String::new(), each: 1 }).collect());
        }
        assert!(!circles(&p, 0));
        assert!(recount(&mut p.clone(), 0, 2).unwrap_err().contains("999"));
        p.iter_mut().for_each(|x| x.count = 999);
        recount(&mut p, 0, 1).unwrap();
        assert!(p.iter().all(|x| x.count == 1) && t.elapsed().as_millis() < 1000, "{:?}", t.elapsed());
    }

    #[test]
    fn copies_are_known_by_their_weight() {
        for (printed, one, n) in [(79.0, 20.0, 4), (20.4, 20.0, 1), (31.0, 20.0, 1), (39.0, 20.0, 2), (8.0, 20.0, 1), (0.0, 20.0, 1), (20.0, 0.0, 1)] {
            assert_eq!(copies(Some(printed), Some(one)), n, "{printed} of {one}");
        }
        assert_eq!((copies(None, Some(3.0)), copies(Some(3.0), None)), (1, 1));
    }

    #[test]
    fn the_spool_is_used_as_far_as_possible() {
        assert_eq!(fill(100, &[(60, 1), (50, 2), (30, 1)]), [0, 2, 0]);
        assert_eq!(fill(100, &[(60, 5), (39, 1), (7, 9)]), [1, 1, 0]);
        assert_eq!(fill(20, &[(60, 5), (7, 9)]), [0, 2]);
        assert_eq!(fill(10, &[(3, 2)]), [2]);
        assert_eq!((fill(0, &[(3, 2)]), fill(50, &[])), (vec![0], vec![]));
        // Large, and still fast.
        let many: Vec<_> = (0..200).map(|n| (137 + n * 7, 99)).collect();
        let t = std::time::Instant::now();
        let got = fill(20_000, &many);
        assert_eq!(many.iter().zip(&got).map(|(x, n)| x.0 * *n as usize).sum::<usize>(), 20_000);
        assert!(got.iter().all(|n| *n <= 99) && t.elapsed().as_millis() < 1500, "{:?}", t.elapsed());
    }
}
