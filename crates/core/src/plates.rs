//! Plates that the user puts together from several models or copies. Each is a file in the app's own
//! folder, which then is sliced and printed like any other. The user's models stay as they are.
use crate::app::App;
use crate::engine::Engine;
use crate::files::{Folder, UNSLICED};
use crate::layout::{self, Foot, Item, Layout, Pose};
use crate::ledger::{e, Ledger, Ms, Res};
use crate::plate::Room;
use crate::setup::Setup;
use crate::slicer::Tune;
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::Path;
use std::sync::Arc;

/// Stands for the app's own folder in the list of print folders.
pub(crate) const PLATES: i64 = -1;
/// Shadows that are kept, so that moving a part does not read its model again.
const FEET: usize = 200;

pub(crate) type FootKey = (String, Ms, String);

impl Ledger {
    pub fn layouts(&self) -> Res<HashMap<String, Layout>> {
        let mut q = self.db.prepare_cached("SELECT path, data FROM plates").map_err(e)?;
        let r = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
        Ok(r.flatten().filter_map(|(p, x)| Some((p, serde_json::from_str(&x).ok()?))).collect())
    }

    fn save_layout(&self, path: &str, l: Option<&Layout>) -> Res<()> {
        match l {
            Some(l) => self.db.execute("INSERT OR REPLACE INTO plates VALUES(?1,?2)", [path, &serde_json::to_string(l).map_err(e)?]),
            None => self.db.execute("DELETE FROM plates WHERE path=?1", [path]),
        }.map_err(e)?;
        Ok(())
    }
}

impl Engine {
    /// The user's folders, and the app's own one with the plates.
    pub(crate) fn all_folders(&self) -> Vec<Folder> {
        let mut all = self.led.folders().unwrap_or_default();
        if self.plates.is_dir() {
            all.push(Folder { id: PLATES, path: self.plates.to_string_lossy().into_owned(), deep: false, problem: None });
        }
        all
    }

    /// Size and time of a model that can be put on a plate.
    fn part(&self, path: &str) -> Res<(u64, Ms)> {
        let f = self.files.iter().find(|f| f.path == path).ok_or("This file is no longer in your folders.")?;
        if f.problem.as_deref() != Some(UNSLICED) || f.folder == PLATES {
            return Err("Only a model can be put on a plate.".into());
        }
        if Path::new(path).extension().is_some_and(|x| x.eq_ignore_ascii_case("step") || x.eq_ignore_ascii_case("stp")) {
            return Err("The app cannot put STEP files on a plate. Save the model as STL, OBJ or 3MF in the slicer first.".into());
        }
        if let Some(why) = self.shapes.get(&(f.path.clone(), f.plate.clone())).filter(|s| (s.size, s.mtime) == self.shown(f).1).and_then(|s| s.facts.problem.clone()) {
            return Err(why);
        }
        Ok(self.shown(f).1)
    }
}

/// A name that Windows takes for a file.
fn file_name(name: &str) -> Res<String> {
    let n = name.trim().trim_end_matches('.').trim_end();
    let n = n.strip_suffix(".3mf").unwrap_or(n).trim_end();
    if n.is_empty() || n.starts_with('.') || n.chars().count() > 60 {
        return Err("Give the plate a name of up to 60 letters.".into());
    }
    let stem = n.split('.').next().unwrap_or(n).trim_end().to_ascii_uppercase();
    let device = ["CON", "PRN", "AUX", "NUL"].contains(&stem.as_str()) || stem.len() == 4 && (stem.starts_with("COM") || stem.starts_with("LPT")) && stem.ends_with(|c: char| c.is_ascii_digit());
    if device || n.chars().any(|c| c.is_control() || "<>:\"/\\|?*".contains(c)) {
        return Err("Windows does not allow this name. Leave out < > : \" / \\ | ? and *.".into());
    }
    Ok(n.into())
}

fn items(a: &Value) -> Res<Vec<Item>> {
    let all: Vec<Item> = serde_json::from_value(a["items"].clone()).map_err(|_| "A part of this plate cannot be placed.")?;
    if all.len() > layout::MAX_ITEMS {
        return Err(format!("A plate can have up to {} parts.", layout::MAX_ITEMS));
    }
    all.iter().try_for_each(Item::check)?;
    Ok(all)
}

fn gap(a: &Value) -> Option<f64> {
    a["gap"].as_f64().map(|g| g.clamp(1.0, 50.0))
}

/// The room that parts need between them with these print settings, and what needs it. For supports it
/// is as much as Orca Slicer leaves: 12 mm, and 24 mm for those that grow like trees.
fn apart(s: &Setup, t: &Tune) -> (f64, Option<&'static str>) {
    let Some(p) = s.profile.as_ref().ok() else { return (GAP, None) };
    let set = |k: &str| t.more.get(k).cloned().or_else(|| crate::prusa::first(&p.process, k).map(str::to_string)).unwrap_or_default();
    let on = |k: &str| set(k) == "1";
    if t.supports.unwrap_or_else(|| on("enable_support") || on("support_material") && set("support_material_auto") != "0") {
        let tree = set("support_type").starts_with("tree") || set("support_material_style") == "organic";
        return (if tree { 24.0 } else { 12.0 }, Some("supports"));
    }
    let wide = set("brim_width").parse::<f64>().ok().filter(|w| *w > 0.0).unwrap_or(if t.brim.is_some() { 5.0 } else { 0.0 });
    let kind = t.brim.clone().unwrap_or_else(|| set("brim_type"));
    if matches!(kind.as_str(), "outer_only" | "outer_and_inner") && 2.0 * wide + 1.0 > GAP {
        return ((2.0 * wide + 1.0).ceil().min(50.0), Some("brim"));
    }
    (GAP, None)
}
const GAP: f64 = 5.0;

impl App {
    /// The shadow of a model in a certain pose. The model is read only when it has to be.
    fn foot(&self, path: &str, stamp: Ms, pose: &Pose) -> Res<Arc<Foot>> {
        let key: FootKey = (path.into(), stamp, format!("{pose:?}"));
        let kept = || self.feet.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(f) = kept().iter().find(|x| x.0 == key) {
            return Ok(f.1.clone());
        }
        let f = Arc::new(layout::foot(&*self.model(path, "")?, pose)?);
        let mut all = kept();
        all.retain(|x| x.0 != key);
        all.insert(0, (key, f.clone()));
        all.truncate(FEET);
        Ok(f)
    }

    /// The plate of a printer, and whether its size is known.
    fn plate_room(&self, a: &Value) -> Res<(Room, bool)> {
        let en = self.engine();
        let room = match a["printer"].as_i64() { Some(p) => en.room(&en.printer(p)?, false), None => en.bench.setup(&en.target(None)?).and_then(|s| Room::of(&s.profile.as_ref().ok()?.machine)) };
        Ok((room.clone().unwrap_or_else(|| Room::from([0.0, 256.0], [0.0, 256.0], 256.0)), room.is_some()))
    }

    /// Checks parts where they lie, and arranges them if asked to. Nothing is saved.
    pub(crate) fn plate_look(&self, a: &Value) -> Res<Value> {
        let mut all = items(a)?;
        let (room, known) = self.plate_room(a)?;
        let mut feet: Vec<Res<Arc<Foot>>> = Vec::new();
        for i in &mut all {
            let stamp = self.engine().part(&i.path);
            feet.push(stamp.and_then(|s| { i.stamp = s; self.foot(&i.path, s.1, &i.pose) }));
        }
        // What cannot be read stays in the list, so that the user can take it off.
        let good: Vec<usize> = (0..all.len()).filter(|n| feet[*n].is_ok()).collect();
        let shapes: Vec<Arc<Foot>> = feet.iter().flatten().cloned().collect();
        let mut some: Vec<Item> = good.iter().map(|n| all[*n].clone()).collect();
        let (need, why) = {
            let en = self.engine();
            let t = en.target(a["printer"].as_i64()).unwrap_or_default();
            let tune = a["path"].as_str().and_then(|p| en.tunes.get(&(t.clone(), p.to_string()))).cloned().unwrap_or_default();
            en.bench.setup(&t).map_or((GAP, None), |s| apart(s, &tune))
        };
        let gap = gap(a).unwrap_or(need);
        let (mut left, mut close) = (Vec::new(), None);
        if a["arrange"] == true {
            let stay: Vec<usize> = a["stay"].as_array().into_iter().flatten().filter_map(Value::as_u64).filter_map(|n| good.iter().position(|g| *g as u64 == n)).collect();
            left = layout::arrange(&mut some, &shapes, &room, gap, &stay);
            // How near to the edge they came, if that is nearer than it should be.
            let lie: Vec<usize> = (0..some.len()).filter(|n| !left.contains(n) && !stay.contains(n)).collect();
            let r = layout::reach(&lie.iter().map(|n| some[*n].clone()).collect::<Vec<_>>(), &lie.iter().map(|n| shapes[*n].clone()).collect::<Vec<_>>());
            let [w, d, _] = room.size();
            let rest = [w / 2.0 + r[0][0], w / 2.0 - r[0][1], d / 2.0 + r[1][0], d / 2.0 - r[1][1]].into_iter().fold(f64::INFINITY, f64::min);
            close = (rest < layout::margin(gap) - 1.0).then(|| (rest * 10.0).round() / 10.0);
        }
        let f = layout::faults(&some, &shapes, &room);
        for (n, i) in good.iter().zip(&some) {
            all[*n] = i.clone();
        }
        let back = |v: Vec<usize>| v.into_iter().map(|n| good[n]).collect::<Vec<_>>();
        // Copies share their outline.
        let mut kinds: Vec<&Arc<Foot>> = Vec::new();
        let rows: Vec<Value> = all.iter().zip(&feet).map(|(i, f)| {
            let mut v = json!(i);
            v["name"] = json!(Path::new(&i.path).file_name().unwrap_or_default().to_string_lossy());
            match f {
                Ok(f) => {
                    let at = kinds.iter().position(|k| Arc::ptr_eq(k, f)).unwrap_or_else(|| { kinds.push(f); kinds.len() - 1 });
                    v["shape"] = json!(at);
                }
                Err(why) => v["problem"] = json!(why),
            }
            v
        }).collect();
        Ok(json!({"items": rows, "shapes": kinds.iter().map(|k| &***k).collect::<Vec<&Foot>>(), "room": {"size": room.size(), "round": room.is_round(), "blocked": room.blocked(), "known": known},
            "touch": back(f.touch), "out": back(f.out), "tall": back(f.tall), "left": back(left), "gap": gap, "need": {"gap": need, "why": why}, "close": close}))
    }

    /// The sides on which a model can lie, the largest first.
    pub(crate) fn plate_sides(&self, a: &Value) -> Res<Value> {
        let path = a["path"].as_str().unwrap_or("");
        self.engine().part(path)?;
        Ok(json!(layout::sides(&*self.model(path, "")?)))
    }

    pub(crate) fn plate_open(&self, a: &Value) -> Res<Value> {
        let en = self.engine();
        let l = en.layouts.get(a["path"].as_str().unwrap_or("")).ok_or("This plate is no longer there.")?;
        Ok(json!({"items": l.items, "gap": l.gap}))
    }

    /// Writes the file of a plate, and notes how it was made.
    fn put_plate(&self, path: &str, mut items: Vec<Item>, gap: f64, room: &Room, middle: [f64; 2]) -> Res<()> {
        let mut feet = Vec::new();
        for i in &mut items {
            let name = Path::new(&i.path).file_name().unwrap_or_default().to_string_lossy().into_owned();
            i.stamp = self.engine().part(&i.path).map_err(|why| format!("{name}: {why}"))?;
            feet.push(self.foot(&i.path, i.stamp.1, &i.pose)?);
        }
        layout::write(Path::new(path), &items, &feet, &|p| self.model(p, ""), middle).map_err(|why| format!("The plate cannot be saved: {why}"))?;
        let touch = !layout::faults(&items, &feet, room).touch.is_empty();
        let l = Layout { reach: layout::reach(&items, &feet), items, gap, touch };
        let mut en = self.engine();
        en.led.save_layout(path, Some(&l))?;
        en.layouts.insert(path.into(), l);
        Ok(())
    }

    pub(crate) fn plate_save(&self, a: &Value) -> Res<Value> {
        let _one = self.plating.lock().unwrap_or_else(|p| p.into_inner());
        let all = items(a)?;
        if all.is_empty() {
            return Err("Put at least one model on the plate.".into());
        }
        let dir = self.engine().plates.clone();
        let path = match a["path"].as_str() {
            Some(p) => {
                if !self.engine().layouts.contains_key(p) {
                    return Err("This plate is no longer there.".into());
                }
                p.to_string()
            }
            None => {
                let name = file_name(a["name"].as_str().unwrap_or(""))?;
                std::fs::create_dir_all(&dir).map_err(|x| format!("The plate cannot be saved: {x}"))?;
                let to = dir.join(format!("{name}.3mf")).to_string_lossy().into_owned();
                if self.engine().layouts.keys().any(|k| k.to_lowercase() == to.to_lowercase()) || Path::new(&to).exists() {
                    return Err("Another plate has this name already.".into());
                }
                to
            }
        };
        let (room, _) = self.plate_room(a)?;
        self.put_plate(&path, all, gap(a).unwrap_or(GAP), &room, room.middle())?;
        self.scan_plates();
        Ok(json!(path))
    }

    /// Takes a plate away, with the file that the app made for it. The models are not touched.
    pub(crate) fn plate_remove(&self, a: &Value) -> Res<Value> {
        let _one = self.plating.lock().unwrap_or_else(|p| p.into_inner());
        let path = a["path"].as_str().unwrap_or("");
        {
            let mut en = self.engine();
            if !en.layouts.contains_key(path) {
                return Err("This plate is no longer there.".into());
            }
            match std::fs::remove_file(path) {
                Err(x) if x.kind() != std::io::ErrorKind::NotFound => return Err(format!("The plate cannot be removed: {x}")),
                _ => {}
            }
            en.led.save_layout(path, None)?;
            en.layouts.remove(path);
            let set: Vec<_> = en.tunes.keys().filter(|k| k.1 == path).cloned().collect();
            for k in set {
                en.led.save_tune(&k, &Tune::default())?;
                en.tunes.remove(&k);
            }
        }
        self.scan_plates();
        Ok(Value::Null)
    }

    /// Makes the plates again whose models have changed.
    pub(crate) fn renew_plates(&self) {
        let _one = self.plating.lock().unwrap_or_else(|p| p.into_inner());
        let old: Vec<(String, Layout)> = {
            let en = self.engine();
            en.layouts.iter().filter(|(p, l)| {
                let now: Vec<_> = l.items.iter().map(|i| en.part(&i.path).ok()).collect();
                now.iter().all(Option::is_some) && (l.items.iter().zip(&now).any(|(i, n)| Some(i.stamp) != *n) || !Path::new(p).is_file())
            }).map(|(p, l)| (p.clone(), l.clone())).collect()
        };
        let mut done = false;
        for (path, l) in old {
            let middle = layout::made_for(Path::new(&path)).unwrap_or([128.0; 2]);
            // Only whether parts touch is asked, so any plate will do.
            let any = Room::from([0.0, 256.0], [0.0, 256.0], 256.0);
            let name = Path::new(&path).file_stem().unwrap_or_default().to_string_lossy().into_owned();
            let text = match self.put_plate(&path, l.items, l.gap, &any, middle) {
                Ok(()) => { done = true; format!("{name}: a model on this plate has changed, so the plate was made again") }
                Err(why) => format!("{name}: a model on this plate has changed. {why}"),
            };
            let _ = self.engine().log(crate::app::now(), "files", None, &text);
        }
        if done {
            self.scan_plates();
        }
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn names_for_files() {
        let f = super::file_name;
        assert_eq!(f(" Six hooks.3mf ").unwrap(), "Six hooks");
        assert_eq!(f("v1.2 box").unwrap(), "v1.2 box");
        for bad in ["", "  ", "..", ".x", "a/b", "a\\b", "a:b", "what?", "nul", "COM1", "con.x", "a\u{7}", &"x".repeat(61)] {
            assert!(f(bad).is_err(), "{bad}");
        }
    }
}
