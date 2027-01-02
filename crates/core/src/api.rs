//! What the window can ask for. Everything goes through `App::call` with a name and JSON.
use crate::app::{now, App, TEST};
use crate::connect::Kind;
use crate::engine::{fit, Engine, Fit, Link, Printer};
use crate::model::{self, Fill};
use crate::files::{self, PrintFile};
use crate::options;
use crate::slicer::{self, Make, Profile, Slicer, Tune, Usual};
use crate::ledger::{density_of, e, Ledger, Res, When};
use crate::stock::{key_of, stock};
use buddy_recorder::layers::Index;
use rusqlite::params;
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::sync::Arc;
use std::time::Duration;

const SETTINGS: [&str; 11] = ["updates", "low", "language", "notify", "fw_check", "camera", "slice_close", "theme", "custom", "on_close", "warned_reel"];

/// Questions that change nothing.
const READS: [&str; 40] = ["file_place", "project_list", "backup_list", "backup_folder", "backup_seen", "feedback_page", "update_look", "update_seen", "update_notes", "update_page", "update_install", "fitting", "report", "report_page", "trace", "plate_look", "plate_sides", "plate_open", "snapshot", "language", "files", "history", "temperatures", "events", "picture", "preview", "tune", "options", "presets", "layers", "layer", "layers_close", "filaments", "machines", "targets", "print_check", "care", "ledger", "search", "log_folder"];

fn text(a: &Value, k: &str) -> Res<String> {
    let s = a[k].as_str().unwrap_or("").trim();
    if s.is_empty() || s.chars().count() > 500 {
        return Err(format!("Fill in the {k}."));
    }
    Ok(s.into())
}

/// Settings under a name, to be used for other files.
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct Preset { pub(crate) name: String, family: String, tune: Tune }

/// ELEGOO Slicer, Orca Slicer and Bambu Studio share their settings.
fn family(m: Make) -> &'static str {
    match m { Make::Prusa => "prusa", Make::Cura => "cura", _ => "orca" }
}

impl Engine {
    pub(crate) fn presets(&self) -> Vec<Preset> {
        self.led.setting("presets").and_then(|t| serde_json::from_str(&t).ok()).unwrap_or_default()
    }
}

/// So much goes to the graphics card at most: 16 MB of lines, and 9 MB for a model.
const MOST_POINTS: usize = 2_000_000;
const MOST_TRIANGLES: u64 = 500_000;

/// A sliced file whose layers are looked at.
pub(crate) struct Open { file: std::path::PathBuf, index: Index }

impl Open {
    fn read(file: &std::path::Path) -> Res<Open> {
        let f = std::fs::File::open(file).map_err(|x| format!("This file cannot be opened: {x}"))?;
        let index = Index::read(std::io::BufReader::with_capacity(1 << 18, f)).map_err(|x| x.to_string())?;
        if index.is_empty() {
            return Err("This file does not tell where its layers begin.".into());
        }
        Ok(Open { file: file.into(), index })
    }
}

/// What a slicer has listed of itself.
pub(crate) struct Known { exe: std::path::PathBuf, stamp: Option<std::time::SystemTime>, key: String, all: Option<Arc<serde_json::Map<String, Value>>> }

fn id(a: &Value, k: &str) -> Res<i64> {
    a[k].as_i64().ok_or_else(|| format!("missing {k}"))
}

impl App {
    pub fn call(self: &Arc<Self>, name: &str, a: &Value) -> Res<Value> {
        let r = self.answer(name, a);
        if let Err(why) = &r {
            crate::trace::note("call", &format!("{name}: {why}"));
        }
        // These change what is on the shelf, or the line.
        if r.is_ok() && matches!(name, "add_spool" | "edit_spool" | "set_low" | "weigh" | "measure" | "set_reel" | "finish_spool" | "set") {
            self.check_stock();
        }
        if !READS.contains(&name) {
            self.engine().touch();
        }
        r
    }

    /// Shapes for the 3D view, as bytes: they are too large for text. First the length of a text, then the text, which
    /// tells what follows, then numbers of two bytes that go to the graphics card as they are.
    pub fn solid(&self, name: &str, a: &Value) -> Res<Vec<u8>> {
        self.shapes(name, a).inspect_err(|why| crate::trace::note("call", &format!("{name}: {why}")))
    }

    fn shapes(&self, name: &str, a: &Value) -> Res<Vec<u8>> {
        let (mut head, numbers): (Value, Vec<u16>) = match name {
            "shape" => {
                let open = self.open.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or("This file is not open any more.")?;
                let f = std::fs::File::open(&open.file).map_err(|x| format!("This file cannot be opened: {x}"))?;
                let s = open.index.shape(std::io::BufReader::with_capacity(1 << 18, f), a["all"] == true, MOST_POINTS).map_err(|x| x.to_string())?;
                (json!({"starts": s.starts, "from": s.from, "unit": s.unit, "step": s.step}), s.points.into_flattened())
            }
            "mesh" => {
                let most = a["most"].as_u64().unwrap_or(0).clamp(1000, MOST_TRIANGLES) as usize;
                let m = self.model(&text(a, "path")?, a["plate"].as_str().unwrap_or(""))?;
                let pose = match &a["pose"] { Value::Null => None, p => Some(serde_json::from_value(p.clone()).map_err(|_| "A part of this plate cannot be placed.")?) };
                let s = crate::layout::solid(&m, pose, most)?;
                (json!({"size": s.size, "unit": s.unit}), s.corners)
            }
            _ => return Err(format!("unknown command {name}")),
        };
        // The numbers begin where a number can.
        head["n"] = json!(numbers.len());
        let mut head = head.to_string();
        while head.len() % 4 != 0 {
            head.push(' ');
        }
        let mut b = Vec::with_capacity(4 + head.len() + numbers.len() * 2);
        b.extend((head.len() as u32).to_le_bytes());
        b.extend(head.as_bytes());
        numbers.iter().for_each(|n| b.extend(n.to_le_bytes()));
        Ok(b)
    }

    fn answer(self: &Arc<Self>, name: &str, a: &Value) -> Res<Value> {
        let t = now();
        match name {
            "snapshot" => {
                let mut v = self.engine().snapshot(t)?;
                v["update"] = self.update_view();
                v["backup"] = self.backup_view();
                return Ok(v);
            }
            n if n.starts_with("update_") => return self.update_call(n, a),
            n if n.starts_with("backup_") => return self.backup_call(n, a),
            "search" => {
                let found = crate::connect::search(Duration::from_secs(3));
                let known = self.engine().printers()?;
                return Ok(json!(found
                    .into_iter()
                    .filter(|f| !known.iter().any(|k| k.serial == f.serial || k.host == f.host))
                    .map(|f| f.json())
                    .collect::<Vec<_>>()));
            }
            "add_printer" => return self.add_printer(a),
            // OctoPrint asks its user, and gives the key to the app without anybody copying it.
            "ask_access" => return crate::connect::ask_access(&text(a, "address")?).map(|(host, sign)| json!({"address": host, "sign": sign})),
            "access" => return crate::connect::allowed(&text(a, "address")?, &text(a, "sign")?).map(|k| json!(k)),
            "edit_printer" => {
                let mut p = self.engine().printer(id(a, "printer")?)?;
                if a["name"].is_string() {
                    p.name = text(a, "name")?;
                    if self.engine().printers()?.iter().any(|o| o.id != p.id && o.name.eq_ignore_ascii_case(&p.name)) {
                        return Err("Another printer has this name already.".into());
                    }
                }
                if a["host"].is_string() {
                    p.host = buddy_recorder::rest::Place::read(&text(a, "host")?).ok_or("Give an address such as 192.168.1.20.")?.to_string();
                }
                if let Some(on) = a["link"].as_bool() {
                    p.link = on;
                }
                if a["code"].as_str().is_some_and(|c| !c.trim().is_empty()) {
                    self.secrets.set(&p.serial, &text(a, "code")?)?;
                }
                self.engine().led.db.execute("UPDATE printers SET name=?2, host=?3, link=?4 WHERE id=?1", params![p.id, p.name, p.host, p.link]).map_err(e)?;
                // Only the name changed: keep the connection.
                if ["host", "link", "code"].iter().any(|k| !a[*k].is_null()) {
                    self.link(p);
                }
                return Ok(Value::Null);
            }
            "remove_printer" => {
                let p = self.engine().printer(id(a, "printer")?)?;
                self.unlink(p.id);
                self.secrets.forget(&p.serial);
                let en = self.engine();
                if en.led.loaded(p.id)?.is_some() {
                    en.led.load(t, p.id, None, When::Now)?;
                }
                en.log(t, "link", Some(p.id), "removed from the app")?;
                en.led.db.execute("UPDATE printers SET removed=1 WHERE id=?1", [p.id]).map_err(e)?;
                return Ok(Value::Null);
            }
            "add_folder" => {
                let path = text(a, "path")?;
                self.engine().led.add_folder(&path, a["deep"].as_bool().unwrap_or(true))?;
                self.rescan();
                return Ok(Value::Null);
            }
            "remove_folder" => {
                let f = id(a, "folder")?;
                let mut en = self.engine();
                en.led.remove_folder(f)?;
                en.files.retain(|x| x.folder != f);
                en.closed.remove(&f);
                return Ok(Value::Null);
            }
            "rescan" => {
                self.rescan();
                return Ok(Value::Null);
            }
            "preview" => {
                let (path, plate) = (text(a, "path")?, a["plate"].as_str().unwrap_or(""));
                let m = self.model(&path, plate)?;
                let turn = |k: &str, usual: f32| a[k].as_f64().filter(|v| v.is_finite()).map_or(usual, |v| v as f32);
                let size = a["size"].as_u64().unwrap_or(420).clamp(64, 900) as usize;
                let paint = u32::from_str_radix(a["color"].as_str().unwrap_or("").trim_start_matches('#'), 16).map_or([178, 196, 222], |c| [(c >> 16) as u8, (c >> 8) as u8, c as u8]);
                let picture = model::picture(&m, size, turn("yaw", model::VIEW.0), turn("pitch", model::VIEW.1), paint);
                return Ok(json!({"picture": picture, "turns": m.picture.is_none() && !m.parts.is_empty(), "triangles": m.parts.iter().map(|p| p.tris.len()).sum::<usize>()}));
            }
            "tune" => {
                let path = text(a, "path")?;
                let who = a["printer"].as_i64();
                let (base, mut set) = self.usual_for(who, &path, None)?;
                if let Some(f) = a["filament"].as_str() {
                    let f = (Some(f) != base.tune.filament.as_deref()).then(|| f.to_string());
                    // Temperatures that were set for another filament do not suit this one.
                    if f != set.filament {
                        set = Tune { filament: f, nozzle: None, bed: None, ..set };
                        set.more.retain(|k, _| !Make::ALL.iter().any(|m| options::row(*m, k).is_some_and(|r| r.0.of_filament())));
                    }
                }
                let u = match &set.filament { Some(f) => self.usual_for(who, &path, Some(f))?.0, None => base.clone() };
                return Ok(json!({"usual": u, "set": set, "filament": base.tune.filament}));
            }
            "filaments" => {
                let (s, p) = self.settings_now(a["printer"].as_i64())?;
                return Ok(json!(slicer::filaments(&s, &p)));
            }
            "machines" => {
                let s = { let en = self.engine(); en.bench.setup(&en.target(a["printer"].as_i64())?).map(|s| s.slicer.clone()) };
                return Ok(json!(s.map(|s| slicer::machines(&s)).unwrap_or_default()));
            }
            // One filament for all files that have none of their own.
            "set_filament" => {
                let name = a["name"].as_str().unwrap_or("");
                if !name.is_empty() {
                    let (s, p) = self.settings_now(a["printer"].as_i64())?;
                    slicer::with_filament(&s, (*p).clone(), name)?;
                }
                let en = self.engine();
                let target = en.target(a["printer"].as_i64())?;
                if let Some(s) = en.bench.setup(&target) {
                    en.led.set_for(&s.slicer.make.setting("filament"), &target, name)?;
                }
                drop(en);
                self.slice_soon();
                return Ok(Value::Null);
            }
            "set_tune" => {
                let path = text(a, "path")?;
                let t: Tune = serde_json::from_value(a["tune"].clone()).map_err(|_| "Give whole numbers for the temperatures, the infill and the walls.")?;
                let who = a["printer"].as_i64();
                let base = self.usual_for(who, &path, None)?.0;
                let other = t.filament.clone().filter(|f| Some(f) != base.tune.filament.as_ref());
                let u = match &other { Some(f) => self.usual_for(who, &path, Some(f))?.0, None => base };
                let mut t = Tune { filament: other, ..t.only_changes(&u) };
                t.check(&u)?;
                self.clean_more(who, &path, &mut t)?;
                let mut en = self.engine();
                let k = (en.target(who)?, path);
                en.led.save_tune(&k, &t)?;
                if t.is_empty() { en.tunes.remove(&k); } else { en.tunes.insert(k.clone(), t); }
                en.bench.ask(&k);
                drop(en);
                self.slice_soon();
                return Ok(Value::Null);
            }
            // Every setting that the chosen slicer has. The list is as long as that slicer's own.
            "options" => {
                let path = text(a, "path")?;
                let who = a["printer"].as_i64();
                let mut tune = self.usual_for(who, &path, None)?.1;
                if let Some(f) = a["filament"].as_str() {
                    tune.filament = Some(f.into());
                }
                let (list, whole, make) = self.options_for(who, &path, &tune)?;
                // What was set while another slicer was chosen.
                let idle = tune.more.keys().filter(|k| options::row(make, k).is_none()).count();
                return Ok(json!({"list": list, "whole": whole, "idle": idle}));
            }
            // A sliced file layer by layer. Only one is open at a time, and only until its view is closed.
            "layers" => {
                let (path, plate) = (text(a, "path")?, a["plate"].as_str().unwrap_or(""));
                let (file, room) = {
                    let en = self.engine();
                    let f = en.files.iter().find(|f| f.path == path && f.plate == plate).ok_or("This file is no longer in your folders.")?;
                    let who = a["printer"].as_i64();
                    let file = en.ready(&en.target(who)?, f).ok_or("This file has to be sliced first.")?.0;
                    let room = match who { Some(p) => en.room(&en.printer(p)?, true), None => None };
                    (file, room)
                };
                let open = Arc::new(Open::read(&file)?);
                *self.open.lock().unwrap_or_else(|p| p.into_inner()) = Some(open.clone());
                return Ok(json!({"heights": open.index.heights(), "reach": open.index.reach, "width": open.index.width, "room": room.as_ref().map(|r| [r.x, r.y]), "round": room.as_ref().is_some_and(|r| r.is_round())}));
            }
            "layer" => {
                let open = self.open.lock().unwrap_or_else(|p| p.into_inner()).clone().ok_or("This file is not open any more.")?;
                let f = std::fs::File::open(&open.file).map_err(|x| x.to_string())?;
                return Ok(json!(open.index.layer(std::io::BufReader::with_capacity(1 << 16, f), a["n"].as_u64().unwrap_or(0) as usize).map_err(|x| x.to_string())?));
            }
            "layers_close" => {
                *self.open.lock().unwrap_or_else(|p| p.into_inner()) = None;
                return Ok(Value::Null);
            }
            "presets" => {
                let make = self.settings_now(a["printer"].as_i64())?.0.make;
                let all = self.engine().presets();
                return Ok(json!(all.into_iter().filter(|p| p.family == family(make)).collect::<Vec<_>>()));
            }
            "save_preset" => {
                let (path, name) = (text(a, "path")?, text(a, "name")?);
                if name.chars().count() > 60 {
                    return Err("Give a shorter name.".into());
                }
                let who = a["printer"].as_i64();
                let make = self.settings_now(who)?.0.make;
                // The size and the place belong to the one file.
                let tune = Tune { scale: None, turn: None, ..self.usual_for(who, &path, None)?.1 };
                if tune.is_empty() {
                    return Err("This file has no settings of its own yet.".into());
                }
                let en = self.engine();
                let mut all = en.presets();
                all.retain(|p| p.family != family(make) || !p.name.eq_ignore_ascii_case(&name));
                if all.len() >= 100 {
                    return Err("There are 100 presets. Remove one first.".into());
                }
                all.push(Preset { name, family: family(make).into(), tune });
                all.sort_by_key(|p| p.name.to_lowercase());
                en.led.set("presets", &json!(all).to_string())?;
                return Ok(Value::Null);
            }
            "remove_preset" => {
                let name = text(a, "name")?;
                let make = self.settings_now(a["printer"].as_i64())?.0.make;
                let en = self.engine();
                let mut all = en.presets();
                all.retain(|p| p.family != family(make) || p.name != name);
                en.led.set("presets", &json!(all).to_string())?;
                return Ok(Value::Null);
            }
            "plate_look" => return self.plate_look(a),
            "plate_sides" => return self.plate_sides(a),
            "plate_open" => return self.plate_open(a),
            "plate_save" => return self.plate_save(a),
            "plate_remove" => return self.plate_remove(a),
            "file_place" => {
                // Only what is in the user's folders is shown in Explorer.
                let path = a["path"].as_str().unwrap_or("").to_string();
                let place = self.engine().files.iter().any(|f| f.path == path).then(|| std::path::PathBuf::from(&path)).ok_or("This file is no longer in your folders.")?;
                return if place.is_file() { Ok(json!(path)) } else { Err("This file cannot be found. Is the drive connected?".into()) };
            }
            "open_slicer" => return self.open_in_slicer(a),
            "use_original" => return self.use_original(a["printer"].as_i64(), &text(a, "path")?),
            "print_check" => return self.print_check(a),
            "print" => return self.print(a),
            "order" => return self.order_from(a),
            "care" => return self.care_view(id(a, "printer")?),
            "light" => return self.light(id(a, "printer")?, a["on"].as_bool().ok_or("On or off?")?),
            "print_cancel" => return self.print_cancel(id(a, "printer")?),
            "language" => return Ok(json!(self.engine().led.setting("language"))),
            "report" => return self.report(&a["view"]),
            "report_page" => return Ok(json!(crate::report::page("problem"))),
            "feedback_page" => return Ok(json!(crate::report::page("feedback"))),
            // What went wrong in the window.
            "trace" => {
                crate::trace::note("window", &a["text"].as_str().unwrap_or("").chars().take(2000).collect::<String>());
                return Ok(Value::Null);
            }
            "log_folder" => return Ok(json!(self.dir.join("logs"))),
            _ => {}
        }
        #[allow(unused_mut)]
        let mut en = self.engine();
        if let Some(r) = en.project_call(name, a, t) {
            return r;
        }
        if let Some(r) = en.care_call(name, a, t) {
            return r;
        }
        let led = &en.led;
        match name {
            "add_spool" => {
                let nominal = a["nominal"].as_f64().unwrap_or(1000.0);
                let left = match a["left"].as_str() {
                    Some("new") => Some(nominal),
                    Some(_) => None,
                    None => a["left"].as_f64(),
                };
                let count = a["count"].as_i64().unwrap_or(1);
                if !(1..=50).contains(&count) {
                    return Err("Add 1 to 50 spools at once.".into());
                }
                let first = led.atomic(|l| {
                    let mut first = None;
                    for _ in 0..count {
                        let name = l.free_name(&text(a, "name")?)?;
                        let sp = l.add_spool(t, &name, &text(a, "material")?, &text(a, "color")?, nominal, left, a["reel"].as_f64())?;
                        retype(l, sp, a)?;
                        specs(l, sp, a, true)?;
                        if let Some(k) = a["reel_kind"].as_i64() {
                            l.use_reel(sp, k)?;
                        }
                        // More of a filament that has its own line shares it.
                        let s = l.spool(sp)?;
                        let own = l.spools()?.into_iter().find(|x| x.id != sp && key_of(x) == key_of(&s)).and_then(|x| x.low);
                        l.db.execute("UPDATE spools SET low=?2 WHERE id=?1", params![sp, own]).map_err(e)?;
                        en.log(t, "spool", a["printer"].as_i64().filter(|_| first.is_none()), &format!("{name} added"))?;
                        first = first.or(Some(sp));
                    }
                    let sp = first.expect("at least one");
                    if let Some(p) = a["printer"].as_i64() {
                        l.load(t, p, Some(sp), When::Now)?;
                    }
                    if let Some(q) = a["question"].as_i64() {
                        l.answer(q, Some(sp))?;
                    }
                    Ok(sp)
                })?;
                Ok(json!(first))
            }
            "edit_spool" => {
                let sp = led.spool(id(a, "spool")?)?;
                let (n, m, c) = (text(a, "name")?, text(a, "material")?, text(a, "color")?);
                led.atomic(|l| {
                    l.db.execute("UPDATE spools SET name=?2, material=?3, color=?4 WHERE id=?1", params![sp.id, n, m, c]).map_err(e)?;
                    retype(l, sp.id, a)?;
                    specs(l, sp.id, a, true)?;
                    if a["all"] == true {
                        // The others of the same filament; their names and batches are their own.
                        let key = key_of(&sp);
                        for s in l.spools()?.iter().filter(|s| s.id != sp.id && s.finished.is_none() && key_of(s) == key) {
                            l.db.execute("UPDATE spools SET material=?2, color=?3 WHERE id=?1", params![s.id, m, c]).map_err(e)?;
                            retype(l, s.id, a)?;
                            specs(l, s.id, a, false)?;
                        }
                    }
                    Ok(())
                })?;
                Ok(Value::Null)
            }
            // The line below which a filament is low. It counts for all spools of it.
            "set_low" => {
                let sp = led.spool(id(a, "spool")?)?;
                let low = a["low"].as_f64();
                if low.is_some_and(|g| !(0.0..=100000.0).contains(&g)) {
                    return Err("Give the grams, or 0 for no warning.".into());
                }
                let key = key_of(&sp);
                led.atomic(|l| {
                    for s in l.spools()?.iter().filter(|s| key_of(s) == key) {
                        l.db.execute("UPDATE spools SET low=?2 WHERE id=?1", params![s.id, low]).map_err(e)?;
                    }
                    Ok(())
                })?;
                Ok(Value::Null)
            }
            "add_reel" => Ok(json!(led.add_reel(&text(a, "name")?, a["gross"].as_f64(), a["nominal"].as_f64().unwrap_or(1000.0))?)),
            "use_reel" => {
                led.use_reel(id(a, "spool")?, id(a, "reel_kind")?)?;
                Ok(Value::Null)
            }
            "measure" => {
                let sp = led.spool(id(a, "spool")?)?;
                let mm = |k: &str| a[k].as_f64().ok_or("Give all four sizes in millimetres.");
                let (g, err, new) = led.atomic(|l| {
                    let kind = match a["reel_new"].is_string() && a["save"] == true {
                        true => Some(l.add_reel(&text(a, "reel_new")?, None, sp.nominal)?),
                        false => a["reel_kind"].as_i64(),
                    };
                    if let Some(k) = kind.filter(|_| a["save"] == true) {
                        l.use_reel(sp.id, k)?;
                    }
                    l.measure(t, sp.id, mm("outer")?, mm("hub")?, mm("full")?, mm("now")?, a["save"] == true)
                })?;
                if new && a["save"] == true {
                    en.log(t, "spool", None, &format!("{} measured with a caliper: {g:.0} g left, give or take {err:.0} g", sp.name))?;
                }
                Ok(json!({"left": g, "err": err, "new": new}))
            }
            "weigh" => {
                let sp = led.spool(id(a, "spool")?)?;
                let before = led.balance(sp.id)?.left;
                let gross = a["gross"].as_f64().ok_or("Give the scale reading in grams.")?;
                let b = led.atomic(|l| {
                    // The kind of reel can come from a full spool that was weighed just now.
                    let new = &a["reel_new"];
                    let kind = match new["name"].is_string() {
                        true => Some(l.add_reel(&text(new, "name")?, Some(new["gross"].as_f64().ok_or("Give the weight of the full spool in grams.")?), new["nominal"].as_f64().unwrap_or(sp.nominal))?),
                        false => a["reel_kind"].as_i64(),
                    };
                    if let Some(k) = kind {
                        l.use_reel(sp.id, k)?;
                    }
                    l.weigh(t, sp.id, gross, a["reel"].as_f64())
                })?;
                let left = b.left.unwrap_or(0.0);
                let change = before.map(|o| format!(", {:+.0} g from the count", left - o)).unwrap_or_default();
                en.log(t, "spool", None, &format!("{} weighed: {gross:.0} g with its reel, {left:.0} g left{change}", sp.name))?;
                let odd = b.odd.map(|_| "This is far from the count. A print may be missing, or it is another spool.");
                if let Some(o) = odd {
                    en.log(t, "warn", None, &format!("{}: {o}", sp.name))?;
                }
                Ok(json!({"left": left, "err": b.err, "odd": odd}))
            }
            "set_reel" => {
                let sp = led.spool(id(a, "spool")?)?;
                let g = a["reel"].as_f64().ok_or("Give the weight of the empty reel in grams.")?;
                led.set_reel(sp.id, g)?;
                let others = led.learn_reel(sp.id, g)?;
                let more = if others > 0 { format!("; {others} other spool{} on this kind of reel corrected", if others == 1 { "" } else { "s" }) } else { String::new() };
                en.log(t, "spool", None, &format!("{}: empty reel weighs {g:.0} g{more}", sp.name))?;
                Ok(json!(others))
            }
            "finish_spool" => {
                let sp = led.spool(id(a, "spool")?)?;
                led.finish_spool(t, sp.id, "Marked as empty")?;
                en.log(t, "spool", None, &format!("{} marked as empty", sp.name))?;
                Ok(Value::Null)
            }
            "load" => {
                let p = en.printer(id(a, "printer")?)?;
                let sp = a["spool"].as_i64();
                led.load(t, p.id, sp, if a["from"] == "start" { When::JobStart } else { When::Now })?;
                let text = match sp {
                    Some(s) => format!("{} is on the printer", led.spool(s)?.name),
                    None => "no spool on the printer".into(),
                };
                en.log(t, "spool", Some(p.id), &text)?;
                Ok(Value::Null)
            }
            "answer" => {
                let q = led.question(id(a, "question")?)?;
                let sp = a["spool"].as_i64();
                led.answer(q.id, sp)?;
                let text = match sp {
                    Some(s) => format!("spool change: {} went on", led.spool(s)?.name),
                    None => "the same spool went back on".into(),
                };
                en.log(t, "spool", Some(q.printer), &text)?;
                Ok(Value::Null)
            }
            "ledger" => {
                let b = led.balance(id(a, "spool")?)?;
                let mut lines = b.lines;
                lines.reverse();
                Ok(json!({"lines": lines, "factor": b.factor, "learned": b.learned}))
            }
            "picture" => Ok(json!(led.picture(&text(a, "path")?, a["plate"].as_str().unwrap_or("")))),
            "slice" => {
                let path = text(a, "path")?;
                if !en.files.iter().any(|f| f.path == path && f.problem.as_deref() == Some(files::UNSLICED)) {
                    return Err("This file is no longer in your folders.".into());
                }
                let k = (en.target(a["printer"].as_i64())?, path);
                en.bench.ask_once(&k);
                drop(en);
                self.slice_soon();
                Ok(Value::Null)
            }
            // Everything that changed since it was sliced.
            "slice_old" => {
                let who = a["printer"].as_i64();
                let (rows, target) = (en.file_list(who, now())?, en.target(who)?);
                let old = rows["files"].as_array().into_iter().flatten().filter(|r| matches!(r["sliced"].as_str(), Some("file" | "settings")));
                en.bench.ask_all(&target, old.filter_map(|r| r["path"].as_str().map(Into::into)));
                drop(en);
                self.slice_soon();
                Ok(Value::Null)
            }
            // Exact numbers for every file of a project that has none, or old ones.
            "project_slice" => {
                let who = a["printer"].as_i64();
                let (all, target) = (en.file_list(who, now())?, en.target(who)?);
                let p = en.projects()?.into_iter().find(|p| a["project"] == p.id).ok_or("This project does not exist any more.")?;
                let open: std::collections::HashSet<&str> = p.parts.iter().filter(|x| x.done < x.count).map(|x| x.path.as_str()).collect();
                let new = all["files"].as_array().into_iter().flatten().filter(|r| r["slices"] == true && r["sliced"] != "yes" && r["slicing"] == "");
                let n = en.bench.ask_all(&target, new.filter_map(|r| r["path"].as_str().filter(|x| open.contains(x)).map(Into::into)));
                drop(en);
                self.slice_soon();
                Ok(json!(n))
            }
            "test_slicer" => {
                let k = (en.target(a["printer"].as_i64())?, TEST.to_string());
                if en.bench.now.as_ref() != Some(&k) && !en.bench.asked.contains(&k) {
                    en.bench.asked.push_front(k);
                }
                en.bench.test = None;
                drop(en);
                self.slice_soon();
                Ok(Value::Null)
            }
            // The path of a slicer that was not found, or which one to use.
            "set_slicer" => {
                let target = en.target(a["printer"].as_i64())?;
                if let Some(id) = a["make"].as_str() {
                    let make = Make::read(id).filter(|m| en.bench.all.contains(m)).ok_or("This slicer is not on this computer.")?;
                    led.set_for("slicer make", &target, make.id())?;
                } else {
                    let p = a["path"].as_str().unwrap_or("").trim().trim_matches('"').to_string();
                    if !std::path::Path::new(&p).is_file() {
                        return Err("There is no program at that place. Give the full path of the slicer's program, with its file name.".into());
                    }
                    // This program will be started, so nothing else can be put here.
                    let make = Make::of(&p).ok_or("Choose the program of ELEGOO Slicer, Orca Slicer, Bambu Studio, PrusaSlicer or Cura.")?;
                    led.set(&make.setting("slicer"), &p)?;
                    led.set_for("slicer make", &target, make.id())?;
                }
                en.bench.test = None;
                drop(en);
                self.slice_soon();
                Ok(Value::Null)
            }
            // Which of the slicer's printers is this one? Empty: the app finds out.
            "set_machine" => {
                let p = en.printer(id(a, "printer")?)?;
                let make = en.bench.setup(&en.target(Some(p.id))?).map(|s| s.slicer.make).ok_or("The settings of the slicer are not known yet.")?;
                en.set_machine(p.id, make, a["name"].as_str().unwrap_or("").trim())?;
                en.bench.test = None;
                drop(en);
                self.slice_soon();
                Ok(Value::Null)
            }
            "set_fill" => {
                let f: Fill = serde_json::from_value(a.clone()).map_err(|_| "Give numbers.")?;
                if !(1.0..=20.0).contains(&f.walls) || !(0.0..=100.0).contains(&f.infill) || !(0.04..=1.0).contains(&f.layer) {
                    return Err("Give 1 to 20 walls, 0 to 100% infill and a layer height from 0.04 to 1 mm.".into());
                }
                led.set("fill", &serde_json::to_string(&f).map_err(e)?)?;
                drop(en);
                self.look_again();
                Ok(Value::Null)
            }
            "files" => en.file_list(a["printer"].as_i64(), t),
            "fitting" => en.fitting(id(a, "printer")?, t),
            "targets" => en.targets(&text(a, "path")?, a["plate"].as_str().unwrap_or(""), t),
            "history" => en.history(a["printer"].as_i64(), t),
            "temperatures" => Ok(en.temperatures(id(a, "printer")?, t)),
            "events" => en.events(a["kind"].as_str().unwrap_or(""), a["find"].as_str().unwrap_or(""), a["printer"].as_i64(), 500),
            "set" => {
                let k = text(a, "key")?;
                if !SETTINGS.contains(&k.as_str()) {
                    return Err(format!("unknown setting {k}"));
                }
                if k == "low" && !a["value"].as_str().and_then(|v| v.parse::<f64>().ok()).is_some_and(|g| (0.0..=100000.0).contains(&g)) {
                    return Err("Give the grams, or 0 for no warning.".into());
                }
                led.set(&k, a["value"].as_str().unwrap_or(""))?;
                Ok(Value::Null)
            }
            _ => Err(format!("unknown action {name}")),
        }
    }

    /// What a file is sliced with, and what the user set for it.
    fn usual_for(&self, printer: Option<i64>, path: &str, filament: Option<&str>) -> Res<(Usual, Tune)> {
        let (set, source) = {
            let en = self.engine();
            if !en.files.iter().any(|f| f.path == path && f.problem.as_deref() == Some(files::UNSLICED)) {
                return Err("This file is no longer in your folders.".into());
            }
            let k = (en.target(printer)?, path.to_string());
            (en.tunes.get(&k).cloned().unwrap_or_default(), en.source(&k))
        };
        let (s, p) = self.settings_now(printer)?;
        Ok((slicer::usual(&s, &p, &source, filament)?, set))
    }

    /// The settings of the slicer for a file, and whether the slicer itself has listed them.
    fn options_for(&self, printer: Option<i64>, path: &str, tune: &Tune) -> Res<(Vec<options::Opt>, bool, Make)> {
        let source = { let en = self.engine(); en.source(&(en.target(printer)?, path.to_string())) };
        let (s, p) = self.settings_now(printer)?;
        // Another version of the slicer can have others.
        let stamp = std::fs::metadata(&s.exe).and_then(|m| m.modified()).ok();
        let mut all = self.known.lock().unwrap_or_else(|p| p.into_inner());
        let there = all.iter().find(|k| k.exe == s.exe && k.stamp == stamp && k.key == p.key).map(|k| k.all.clone());
        let known = match there {
            Some(k) => k,
            None => {
                let stop = || self.closing.load(std::sync::atomic::Ordering::Relaxed);
                let found = slicer::known(&s, &p, &self.dir.join("listing"), &stop);
                if let Err(why) = &found {
                    let _ = self.engine().log(now(), "warn", None, &format!("{why}. The app shows only the settings of the chosen profile."));
                }
                let k = found.ok().map(Arc::new);
                all.retain(|x| x.exe != s.exe || x.stamp == stamp);
                if all.len() >= 8 {
                    all.remove(0);
                }
                all.push(Known { exe: s.exe.clone(), stamp, key: p.key.clone(), all: k.clone() });
                k
            }
        };
        drop(all);
        Ok((slicer::options(&s, &p, &source, tune, known.as_deref().unwrap_or(&serde_json::Map::new()))?, known.is_some(), s.make))
    }

    /// Checks the other settings, and leaves out those that change nothing.
    fn clean_more(&self, printer: Option<i64>, path: &str, t: &mut Tune) -> Res<()> {
        if t.more.is_empty() {
            return Ok(());
        }
        let (list, _, make) = self.options_for(printer, path, t)?;
        let mut more = std::collections::BTreeMap::new();
        for (k, v) in std::mem::take(&mut t.more) {
            if let Some(o) = list.iter().find(|o| o.key == k) {
                let v = o.clean(&v)?;
                if !o.value.as_deref().is_some_and(|is| options::same(is, &v)) {
                    more.insert(k, v);
                }
            } else if options::row(make, &k).is_none() && Make::ALL.iter().any(|m| options::row(*m, &k).is_some()) && v.len() < 60 {
                // For another slicer, where it counts again when that one is chosen.
                more.insert(k, v);
            }
        }
        t.more = more;
        Ok(())
    }

    fn settings_now(&self, printer: Option<i64>) -> Res<(Slicer, Arc<Profile>)> {
        const NOT_YET: &str = "The settings of the slicer are not known yet.";
        let there = { let en = self.engine(); en.bench.setup(&en.target(printer)?).cloned() };
        let s = match there {
            Some(s) => s,
            // A printer that has only just told its model: they are looked up now, not at the next round.
            None => {
                let (target, given, wishes) = {
                    let mut en = self.engine();
                    let _ = en.adopt();
                    (en.target(printer)?, Make::ALL.map(|m| en.led.setting(&m.setting("slicer"))), en.wishes()?)
                };
                let mut found = crate::setup::find_all(&Slicer::all(|m| given[m as usize].clone()), &wishes);
                let s = found.remove(&target).ok_or(NOT_YET)?;
                self.engine().bench.setups.insert(target, s.clone());
                s
            }
        };
        Ok((s.slicer, s.profile?))
    }

    fn add_printer(self: &Arc<Self>, a: &Value) -> Res<Value> {
        let code = a["code"].as_str().unwrap_or("").trim().to_string();
        let found = crate::connect::ask(&text(a, "address")?, &code, self.ports)?;
        if found.needs_code && found.kind == Kind::Octoprint {
            return Err(if code.is_empty() { "OctoPrint asks for a key. Press \"Ask OctoPrint for access\", or copy an API key from its settings." } else { "The printer refused this API key." }.into());
        }
        if found.needs_code && found.kind == Kind::Klipper {
            return Err(if code.is_empty() { "This printer asks for an API key. Its web page shows it, for example Mainsail under Settings." } else { "The printer refused this API key." }.into());
        }
        if found.needs_code && found.kind == Kind::Prusa {
            return Err(if code.is_empty() { "PrusaLink asks for its password. The printer shows it under Settings, Network, PrusaLink. On a Raspberry Pi, use the API key from its settings." } else { "PrusaLink refused this password or API key." }.into());
        }
        if found.needs_code && found.kind == Kind::Bambu {
            return Err(if code.is_empty() { "Enter the access code. The printer shows it in its network settings, under LAN Only on some models." } else { "The printer refused this access code." }.into());
        }
        if found.needs_code && code.is_empty() {
            return Err("Enter the access code. The printer shows it in its network settings.".into());
        }
        let known = self.engine().printers()?;
        if known.iter().any(|k| k.serial == found.serial) {
            return Err("This printer is already in the app.".into());
        }
        if !code.is_empty() {
            self.secrets.set(&found.serial, &code)?;
        }
        // Two printers with the same name could not be told apart on any page.
        let name = text(a, "name").unwrap_or(found.name);
        let taken = |n: &str| known.iter().any(|k| k.name.eq_ignore_ascii_case(n));
        let name = if taken(&name) { (2..).map(|n| format!("{name} {n}")).find(|n| !taken(n)).unwrap_or(name) } else { name };
        let p = {
            let en = self.engine();
            let old: Option<i64> = en.led.db.query_row("SELECT id FROM printers WHERE serial=?1", [&found.serial], |r| r.get(0)).ok();
            let (sql, key) = match old {
                Some(i) => ("UPDATE printers SET name=?2, host=?3, serial=?4, model=?5, needs_code=?6, added=?7, kind=?8, link=1, removed=0 WHERE id=?1", Some(i)),
                None => ("INSERT INTO printers(id, name, host, serial, model, needs_code, added, kind) VALUES(?1,?2,?3,?4,?5,?6,?7,?8)", None),
            };
            en.led.db.execute(sql, params![key, name, found.host, found.serial, found.model, !code.is_empty() || found.needs_code, now(), found.kind.name()]).map_err(e)?;
            let new = old.unwrap_or_else(|| en.led.db.last_insert_rowid());
            en.log(now(), "link", Some(new), &format!("added at {}", found.host))?;
            en.printer(new)?
        };
        let new = p.id;
        self.link(p);
        Ok(json!(new))
    }
}

fn num(v: &Value) -> Value {
    v.as_f64().or_else(|| v.as_str().and_then(|s| s.parse().ok())).map_or(Value::Null, |n| json!(n))
}

impl Engine {
    /// Grams free for the next print on a printer's spool, once the running print is done.
    pub(crate) fn free(&self, p: i64, t: i64) -> Res<(Option<f64>, f64, f64)> {
        let Some(sp) = self.led.loaded(p)? else { return Ok((None, 0.0, 1.0)) };
        let b = self.balance(sp)?;
        let need = match self.led.jobs_where("live=1 AND +printer=?1", [p])?.first() {
            Some(j) => self.forecast(j, t)?.map_or(0.0, |f| f.need),
            None => 0.0,
        };
        Ok((b.left.map(|l| (l - need).max(0.0)), b.err + need * 0.03, b.factor))
    }

    fn printer_view(&self, p: &Printer, t: i64) -> Res<Value> {
        let none = crate::engine::Live::default();
        let live = self.live.get(&p.id).unwrap_or(&none);
        let s = live.tracker.state();
        let on = live.link == Link::Connected;
        let status = s["machine_status"]["status"].as_i64();
        let paused = s["print_status"]["state"] == "paused";
        let spool = self.led.loaded(p.id)?;
        let fan = |k: &str| s["fans"][k]["speed"].as_f64().map(|v| (v / 2.55).round());
        let job = match self.led.jobs_where("live=1 AND +printer=?1", [p.id])?.pop() {
            None => Value::Null,
            Some(j) => {
                let density = match spool { Some(x) => self.led.spool(x)?.feed(), None => 1.24 };
                let left_s = s["print_status"]["remaining_time_sec"].as_f64().filter(|_| on);
                json!({
                    "file": j.file, "layer": j.mark.layer, "layers": j.layers, "progress": j.mark.progress, "started": j.started,
                    "left_s": left_s, "used": j.used(density).0, "planned": j.total_g(), "exact": j.info.is_some(),
                    "color": j.color, "material": j.material, "forecast": self.forecast(&j, t)?,
                    "parts": self.led.split(&j)?.len(),
                })
            }
        };
        let state = match (live.link, status) {
            (Link::Connected, _) if paused => "paused",
            (Link::Connected, _) if !job.is_null() => "printing",
            (Link::Connected, Some(1)) => "ready",
            (Link::Connected, Some(buddy_recorder::protocol::NOT_READY)) => "fault",
            (Link::Connected, _) => "busy",
            (Link::Connecting, _) => "connecting",
            (Link::WrongCode, _) => "wrong access code",
            (Link::Lost, _) => "not reachable",
            (Link::Off, _) => "disconnected",
        };
        // What the last print came to. Nothing while one runs.
        let last = if job.is_null() { self.led.jobs_where("printer=?1 AND id=(SELECT max(id) FROM jobs WHERE printer=?1)", [p.id])?.pop() } else { None };
        let left = self.free(p.id, t)?.0;
        Ok(json!({
            "id": p.id, "kind": p.kind, "obeys": p.kind.obeys(), "prints": p.kind.prints(), "tested": p.kind.tested(), "fault": live.fault().filter(|_| on), "lens": live.lens, "name": p.name, "model": p.model, "host": p.host, "needs_code": p.needs_code, "link": p.link,
            "on": on, "state": state, "note": live.note, "heard": live.heard, "rate": live.rate(t), "firmware": live.firmware, "status": status.map(buddy_recorder::protocol::status_name),
            "step": s["machine_status"]["sub_status"].as_i64().and_then(buddy_recorder::protocol::sub_status_name),
            "last": last.and_then(|j| Some(json!({"ended": j.ended?, "result": j.result}))),
            "nozzle": [num(&s["extruder"]["temperature"]), num(&s["extruder"]["target"])],
            "bed": [num(&s["heater_bed"]["temperature"]), num(&s["heater_bed"]["target"])],
            "chamber": num(&s["ztemperature_sensor"]["temperature"]),
            "fans": [fan("fan"), fan("aux_fan"), fan("box_fan")],
            "light": crate::light::is_on(live), "care": self.care_due(p.id, t)?,
            "camera": live.camera.unwrap_or_else(|| self.led.setting(&format!("camera {}", p.id)).as_deref() == Some("yes")),
            "filament": s["extruder"]["filament_detected"].as_i64().map(|v| v != 0),
            "alarms": s["machine_status"]["exception_status"],
            "spool": spool, "job": job, "sending": self.sends.get(&p.id), "free": left,
        }))
    }

    pub fn snapshot(&self, t: i64) -> Res<Value> {
        let printers = self.printers()?;
        // First, because the printers' views take their spools from it.
        let shelf = self.shelf()?;
        let mut views = Vec::new();
        for p in &printers {
            views.push(self.printer_view(p, t)?);
        }
        let mut spools = Vec::new();
        let on: Vec<_> = printers.iter().map(|p| Ok((p.id, self.led.loaded(p.id)?))).collect::<Res<_>>()?;
        let stock = stock(self.led.usual_low(), &shelf);
        for (s, b) in shelf.iter() {
            let mut v = json!(s);
            v["balance"] = json!(b);
            v["metres"] = json!(b.left.map(|l| l / buddy_recorder::gcode::grams(1000.0, s.density, s.diameter)));
            if let Some((p, _)) = on.iter().rev().find(|x| x.1 == Some(s.id)) {
                v["printer"] = json!(p);
            }
            spools.push(v);
        }
        // In the order of the shelf, with those used up at the end.
        let order: Vec<i64> = stock.iter().flat_map(|g| g.spools.iter().copied()).collect();
        spools.sort_by_key(|v: &Value| (!v["finished"].is_null(), order.iter().position(|x| v["id"] == *x)));
        let mut questions = Vec::new();
        for q in self.led.questions()? {
            if printers.iter().any(|p| p.id == q.printer) {
                let (title, body) = self.question_text(&q)?;
                let mut v = json!(q);
                v["title"] = json!(title);
                v["text"] = json!(body);
                questions.push(v);
            }
        }
        let mut folders = self.led.folders()?;
        for f in &mut folders {
            f.problem = self.closed.get(&f.id).cloned();
        }
        let folders: Vec<Value> = folders.into_iter().map(|f| {
            let n = self.files.iter().filter(|x| x.folder == f.id).count();
            let mut v = json!(f);
            v["files"] = json!(n);
            v["full"] = json!(n >= crate::files::MAX_FILES);
            v["reading"] = json!(self.reading == Some(f.id));
            v["checked"] = json!(self.checked.get(&f.id));
            v
        }).collect();
        Ok(json!({
            "now": t, "version": env!("CARGO_PKG_VERSION"), "printers": views, "spools": spools, "stock": stock, "reels": self.led.reels()?, "low": self.led.usual_low(), "questions": questions, "folders": folders, "files_state": self.files_state(),
            "slicers": self.slicers(&printers), "work": self.work(t),
            "events": self.events("", "", None, 50)?, "firmware_checked": self.led.setting("fw checked").and_then(|x| x.parse::<i64>().ok()), "settings": settings(&self.led),
        }))
    }

    /// All files as one printer sees them, with what is free on its spool.
    pub(crate) fn seen_from(&self, printer: Option<i64>, t: i64) -> Res<(Vec<Value>, Option<f64>, f64)> {
        let printers = self.printers()?;
        self.rows(printer.and_then(|p| printers.iter().find(|x| x.id == p)), &self.target(printer)?, &printers, self.files.iter(), t)
    }

    /// What the window shows of the files, seen from one printer.
    fn file_list(&self, printer: Option<i64>, t: i64) -> Res<Value> {
        let target = self.target(printer)?;
        let (mut rows, left, err) = self.seen_from(printer, t)?;
        let projects = self.project_views(&rows, left, err)?;
        rows.sort_by_cached_key(|v| (v["order"].as_i64(), -(v["need"].as_f64().unwrap_or(0.0) * 100.0) as i64, v["name"].as_str().map(str::to_lowercase)));
        let b = &self.bench;
        let setup = b.setup(&target);
        let ready = setup.and_then(|s| s.profile.as_ref().ok());
        let test = (target.clone(), TEST.to_string());
        Ok(json!({"files": rows, "projects": projects, "free": left, "err": err, "usual": self.led.usual_fill(),
            "slicer": {"name": b.name(&target), "make": setup.map(|s| s.slicer.make), "all": b.all.iter().map(|m| json!({"id": m, "name": m.name()})).collect::<Vec<_>>(), "exe": setup.map(|s| s.slicer.exe.to_string_lossy()), "names": ready.map(|p| p.names()),
                "sure": setup.is_none_or(|s| s.sure), "machine": printer.zip(setup).and_then(|(p, s)| self.machine(p, s.slicer.make)),
                "problem": setup.and_then(|s| s.profile.as_ref().err()), "testing": b.now.as_ref() == Some(&test) || b.asked.contains(&test), "test": b.test.as_ref().filter(|t| t.0 == target).map(|t| &t.1), "close": self.led.setting("slice_close").as_deref() != Some("off"), "filament": setup.and_then(|s| self.filament_for(s.slicer.make, &target))}}))
    }

    /// One file as every printer sees it.
    fn targets(&self, path: &str, plate: &str, t: i64) -> Res<Value> {
        let printers = self.printers()?;
        let mut out = Vec::new();
        for p in &printers {
            let one = self.files.iter().filter(|f| f.path == path && f.plate == plate).take(1);
            let mut row = self.rows(Some(p), &self.target(Some(p.id))?, &printers, one, t)?.0.pop().ok_or("This file is no longer in your folders.")?;
            row["id"] = json!(p.id);
            row["busy"] = json!(self.not_free(p));
            out.push(row);
        }
        Ok(json!(out))
    }

    /// What the slicer does now, for every page; for some seconds also what it has just done.
    fn work(&self, t: i64) -> Value {
        let b = &self.bench;
        let name = |p: &str| if p == TEST { "a test cube".to_string() } else { std::path::Path::new(p).file_name().map_or_else(|| p.into(), |n| n.to_string_lossy().into_owned()) };
        let who = |target: &str| self.printers().ok().and_then(|all| all.into_iter().find(|p| self.target(Some(p.id)).is_ok_and(|t| t == target))).map(|p| p.id);
        json!({
            "now": b.now.as_ref().map(|k| json!({"path": k.1, "name": name(&k.1), "by": b.name(&k.0), "printer": who(&k.0), "part": b.part(), "said": b.heard.is_some()})),
            "waiting": b.asked.iter().map(|k| name(&k.1)).collect::<Vec<_>>(),
            "done": b.done.as_ref().filter(|d| b.now.is_none() && t - d.2 < 12_000).map(|d| json!({"name": d.0, "good": d.1})),
        })
    }

    /// The slicers that are used, each with what it does.
    fn slicers(&self, printers: &[Printer]) -> Vec<Value> {
        let b = &self.bench;
        let mut out = Vec::new();
        for m in Make::ALL {
            let mine: Vec<_> = b.setups.iter().filter(|x| x.1.slicer.make == m).collect();
            if mine.is_empty() {
                continue;
            }
            let of = |k: &crate::setup::Key| mine.iter().any(|x| *x.0 == k.0);
            let names: Vec<&str> = printers.iter().filter(|p| self.target(Some(p.id)).is_ok_and(|t| mine.iter().any(|x| *x.0 == t))).map(|p| p.name.as_str()).collect();
            out.push(json!({"id": m, "name": m.name(), "problem": mine.iter().find_map(|x| x.1.profile.as_ref().err()), "waiting": b.asked.iter().filter(|k| of(k)).count(), "for": names,
                "now": b.now.as_ref().filter(|k| of(k)).map(|k| if k.1 == TEST { "a test cube".into() } else { std::path::Path::new(&k.1).file_name().map_or(k.1.as_str().into(), |n| n.to_string_lossy()) })}));
        }
        out
    }

    fn rows<'a>(&self, printer: Option<&Printer>, target: &str, printers: &[Printer], files: impl Iterator<Item = &'a PrintFile>, t: i64) -> Res<(Vec<Value>, Option<f64>, f64)> {
        let (left, err, factor) = match printer { Some(p) => self.free(p.id, t)?, None => (None, 0.0, 1.0) };
        let spool = match printer { Some(p) => self.led.loaded(p.id)?, None => None };
        let sp = match spool { Some(s) => Some(self.led.spool(s)?), None => None };
        let rooms: Vec<_> = printers.iter().map(|p| (p, self.room(p, false), self.room(p, true))).collect();
        let waiting: std::collections::HashSet<&crate::setup::Key> = self.bench.asked.iter().collect();
        let mut rows: Vec<Value> = Vec::new();
        for f in files {
            let k = (target.to_string(), f.path.clone());
            let stamp = self.stamp(target, f);
            let shape = self.shapes.get(&(f.path.clone(), f.plate.clone()));
            let facts = shape.map(|s| &s.facts);
            let exact = self.exact.get(&k).filter(|_| f.problem.as_deref() == Some(files::UNSLICED));
            // Sliced before the file changed: the numbers no longer count, but the user should know.
            let drift = exact.is_some_and(|x| !x.is_for(stamp) && x.problem.is_none());
            let exact = exact.filter(|x| x.is_for(stamp));
            let old = exact.is_some_and(|x| x.problem.is_none() && self.outdated(&k, x));
            let info = f.info.as_ref().or(exact.and_then(|x| x.info.as_ref()));
            let mut row = json!({"folder": f.folder, "path": f.path, "plate": f.plate, "name": f.name(), "changed": stamp.1, "added": f.added, "resizes": crate::model::resizes(std::path::Path::new(&f.path)) && self.links.get(&k).is_none_or(|l| l.project.is_none()), "bytes": stamp.0,
                "picture": shape.is_some_and(|s| s.picture), "box": facts.and_then(|x| x.size), "fill": facts.and_then(|x| x.fill), "own": facts.is_some_and(|x| x.own), "problem": facts.and_then(|x| x.problem.clone()),
                "slices": f.problem.as_deref() == Some(files::UNSLICED), "slicing": if self.bench.now.as_ref() == Some(&k) { "now" } else if waiting.contains(&k) { "waiting" } else { "" },
                "exact": exact.map(|x| json!({"by": x.by.as_deref().unwrap_or("ELEGOO Slicer"), "names": x.names, "took": x.took_s, "peak": x.peak_mb, "problem": x.problem, "old": old, "plates": x.plates})),
                "sliced": if drift { "file" } else if old { "settings" } else if exact.is_some_and(|x| x.problem.is_some()) { "failed" } else if info.is_some() { "yes" } else { "" },
                "ready": self.ready(target, f).is_some(), "tuned": self.tunes.contains_key(&k),
                "linked": self.links.get(&k).map(|l| json!({"project": l.project.is_some(), "moved": l.moved}))});
            let size = facts.and_then(|x| x.size);
            let tune = self.tunes.get(&k).filter(|_| crate::model::resizes(std::path::Path::new(&f.path)));
            let scale = tune.and_then(|t| t.scale).unwrap_or(100.0) / 100.0;
            row["box"] = json!(size.map(|s| s.map(|v| v * scale)));
            // The shape as it lies on the plate, turned as it was set.
            let parts: Vec<[f64; 3]> = match facts { Some(x) if !x.parts.is_empty() => x.parts.clone(), _ => size.into_iter().collect() };
            let parts: Vec<[f64; 3]> = parts.into_iter().map(|[w, d, h]| {
                let (s, c) = tune.and_then(|t| t.turn).unwrap_or(0.0).to_radians().sin_cos();
                [(w * c.abs() + d * s.abs()) * scale, (w * s.abs() + d * c.abs()) * scale, h * scale]
            }).collect();
            // A sliced file says where it prints; for a model its size counts.
            let own = self.layouts.get(&f.path);
            let check = |r: &(&Printer, Option<crate::plate::Room>, Option<crate::plate::Room>)| match &f.info {
                Some(i) => r.2.as_ref().map(|room| i.reach.as_ref().and_then(|x| room.check_reach(x))),
                None => r.1.as_ref().map(|room| room.check(&parts)),
            };
            // Of a plate that was made here, it is known where each part lies.
            let wrong = own.and_then(|l| match printer.and_then(|p| rooms.iter().find(|r| r.0.id == p.id)).and_then(|r| r.1.as_ref()) {
                _ if l.touch => Some("Parts touch each other"),
                Some(room) if !l.fits(room) => Some("Parts reach beyond the plate"),
                _ => None,
            });
            if let Some(l) = own {
                row["set"] = json!({"parts": l.items.len(), "wrong": wrong});
            }
            let trouble = printer.filter(|_| own.is_none()).and_then(|p| rooms.iter().find(|r| r.0.id == p.id)).and_then(check).flatten();
            if let Some(x) = &trouble {
                row["trouble"] = json!(x);
                row["trouble"]["others"] = rooms.iter().filter(|r| check(r) == Some(None)).map(|r| json!(r.0.id)).collect();
            }
            let density = sp.as_ref().map_or(1.24, |s| s.density);
            // The slicer's own numbers where there are any, else the estimate from the shape.
            let known = match (info, facts) {
                // Some slicers count filament that the start of the print feeds without saying so in the file.
                (Some(i), _) => Some((i.grams_at(density).max(i.slicer_g.unwrap_or(0.0)), i.time_s.map(|s| s as f64), i.material.clone(), None)),
                (None, Some(x)) if f.problem.as_deref() == Some(files::UNSLICED) => match (x.sliced, x.cm3) {
                    (Some((g, s)), _) => Some((g, Some(s), x.material.clone(), None)),
                    (None, Some(v)) => Some((v * scale.powi(3) * density, x.time_s.map(|t| t * scale.powi(3)), x.material.clone(), Some(if x.fill.is_some_and(|f| f.supports) { 0.25 } else { 0.12 }))),
                    _ => None,
                },
                _ => None,
            };
            let more = match known {
                None => json!({"order": 90, "label": if shape.is_none() && f.problem.as_deref() == Some(files::UNSLICED) { "Reading..." } else { f.problem.as_deref().unwrap_or("") }, "level": "none"}),
                Some((need, time, material, doubt)) => {
                    let need = need * factor;
                    let about = doubt.is_some();
                    let (level, label, order) = match &sp {
                        _ if info.is_some_and(|i| i.filaments > 1) => ("none", "Needs several filaments".to_string(), 80),
                        _ if printer.zip(info.and_then(|i| i.printer.as_deref())).is_some_and(|(p, x)| self.not_for(p, printers, x)) => ("none", format!("Sliced for {}", info.and_then(|i| i.printer.clone()).unwrap_or_default()), 65),
                        _ if wrong.is_some() => ("none", wrong.unwrap_or_default().to_string(), 69),
                        _ if trouble.as_ref().is_some_and(|x| x.beside) => ("none", "Prints beside the plate".to_string(), 67),
                        _ if trouble.as_ref().is_some_and(|x| x.turn.is_some()) => ("none", "Fits the plate only when turned".to_string(), 66),
                        _ if trouble.is_some() => ("none", "Too large for the plate".to_string(), 68),
                        None => ("none", "No spool chosen".to_string(), 70),
                        Some(s) if !suits(material.as_deref(), &s.material) => ("none", format!("{} for {}", if about { "Set up" } else { "Sliced" }, material.clone().unwrap_or_default()), 60),
                        Some(_) => match fit(need, left, err + need * doubt.unwrap_or(0.0)) {
                            Fit::Fits => ("fits", if about { "Likely fits" } else { "Fits" }.to_string(), 0),
                            Fit::Tight => ("tight", "Barely enough filament".to_string(), if about { 11 } else { 10 }),
                            Fit::Change => ("change", if about { "Probably not enough filament" } else { "Not enough filament" }.to_string(), if about { 21 } else { 20 }),
                            Fit::Unknown => ("unknown", "Weigh the spool first".to_string(), 30),
                        },
                    };
                    // Where the spool would be empty.
                    let out = info.filter(|i| level == "change" && !i.layer_start_mm.is_empty()).map(|i| i.layer_at(i.total_mm * left.unwrap_or(0.0).max(0.0) / need.max(0.001)));
                    json!({"out": out, "need": need, "time": time, "about": about, "doubt": doubt, "material": material, "level": level, "label": label, "order": order + i64::from(about), "after": left.map(|l| l - need),
                        "printer": info.and_then(|i| i.printer.clone()), "slicer": info.and_then(|i| i.slicer.clone()), "layers": info.map(|i| i.layer_start_mm.len())})
                }
            };
            if let (Value::Object(r), Value::Object(m)) = (&mut row, more) {
                r.extend(m);
            }
            rows.push(row);
        }
        Ok((rows, left, err))
    }

    fn events(&self, kind: &str, find: &str, printer: Option<i64>, limit: i64) -> Res<Value> {
        let names = self.printers()?;
        let mut q = self.led.db.prepare_cached("SELECT id, t, kind, printer, text FROM events WHERE (?1='' OR kind=?1 OR (?1='main' AND kind IN ('print','spool','warn','care') AND text NOT LIKE 'following %' AND text NOT LIKE 'layer %')) AND (?3 IS NULL OR printer=?3) ORDER BY id DESC LIMIT ?2").map_err(e)?;
        // A search looks further back than what is shown.
        let depth = if find.is_empty() { limit } else { 50_000 };
        let find = find.to_lowercase();
        let rows = q
            .query_map(params![kind, depth, printer], |r| Ok((r.get::<_, i64>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?, r.get::<_, Option<i64>>(3)?, r.get::<_, String>(4)?)))
            .map_err(e)?;
        let mut out = Vec::new();
        for r in rows {
            let (id, t, kind, p, text) = r.map_err(e)?;
            let name = p.and_then(|p| names.iter().find(|n| n.id == p)).map(|n| format!("{}: ", n.name)).unwrap_or_default();
            let text = format!("{name}{text}");
            if find.is_empty() || format!("{kind} {text}").to_lowercase().contains(&find) {
                out.push(json!({"id": id, "t": t, "kind": kind, "text": text}));
                if out.len() as i64 >= limit {
                    break;
                }
            }
        }
        Ok(json!(out))
    }
}

/// The exact type of a spool, and the density that the slicer has for it.
fn retype(l: &Ledger, spool: i64, a: &Value) -> Res<()> {
    let Some(v) = a["variant"].as_str() else { return Ok(()) };
    let v = v.trim();
    if v.chars().count() > 60 {
        return Err("Use at most 60 characters for the exact type.".into());
    }
    let s = l.spool(spool)?;
    let v = if v.eq_ignore_ascii_case(&s.material) { "" } else { v };
    let density = a["density"].as_f64().filter(|d| (0.5..5.0).contains(d)).unwrap_or(if v == s.variant { s.density } else { density_of(&s.material) });
    l.db.execute("UPDATE spools SET variant=?2, density=?3 WHERE id=?1", params![spool, v, density]).map_err(e)?;
    Ok(())
}

/// What the label of a spool says. Only what is given changes.
fn specs(l: &Ledger, spool: i64, a: &Value, batch: bool) -> Res<()> {
    let s = l.spool(spool)?;
    let word = |k: &str, old: &str, name: &str| match a[k].as_str().map(str::trim) {
        Some(v) if v.chars().count() > 60 => Err(format!("Use at most 60 characters for the {name}.")),
        Some(v) => Ok(v.to_string()),
        None => Ok(old.to_string()),
    };
    // "210", "190-230", "190 to 230 °C"
    let warm = |k: &str, old: &str, name: &str, most: f64| {
        let v = word(k, old, name)?;
        let v = v.trim_end_matches(['C', 'c', '°', ' ']);
        if v.is_empty() {
            return Ok(String::new());
        }
        let v = v.replace(['–', '−'], "-").replace("to", "-");
        let n: Option<Vec<f64>> = v.split('-').map(|x| x.trim().trim_end_matches(['C', 'c', '°', ' ']).parse().ok()).collect();
        match n.as_deref() {
            Some([x]) if (0.0..=most).contains(x) => Ok(format!("{x}")),
            Some([x, y]) if 0.0 <= *x && x <= y && *y <= most => Ok(format!("{x}-{y}")),
            _ => Err(format!("Give the {name} as 210 or as a range such as 190-230, up to {most} °C.")),
        }
    };
    let diameter = if a["diameter"].is_null() { s.diameter } else { a["diameter"].as_f64().filter(|d| (1.0..=4.0).contains(d)).ok_or("The diameter is usually 1.75 or 2.85 mm.")? };
    let lot = if batch { word("batch", &s.batch, "batch number")? } else { s.batch.clone() };
    l.db.execute("UPDATE spools SET brand=?2, maker=?3, batch=?4, nozzle=?5, bed=?6, diameter=?7 WHERE id=?1",
        params![spool, word("brand", &s.brand, "brand")?, word("maker", &s.maker, "manufacturer")?, lot, warm("nozzle", &s.nozzle, "print temperature", 500.0)?, warm("bed", &s.bed, "plate temperature", 200.0)?, diameter]).map_err(e)?;
    Ok(())
}

fn settings(l: &Ledger) -> Value {
    SETTINGS.iter().map(|k| (k.to_string(), json!(l.setting(k)))).collect::<serde_json::Map<_, _>>().into()
}

/// "PLA+" and "PLA Silk" suit PLA; an unknown material is not held against a file.
impl Engine {
    /// A file whose estimate is too close to call on a loaded spool, and that the slicer has not seen.
    pub(crate) fn close_call(&self) -> Option<(String, PrintFile)> {
        if self.led.setting("slice_close").as_deref() == Some("off") {
            return None;
        }
        let printers = self.printers().ok()?;
        // Going through all files is only worth it when something has changed.
        let free: Vec<_> = printers.iter().map(|p| self.free(p.id, now()).ok().map(|f| (f.0.map(f64::round), f.1.round() as i64, (f.2 * 1000.0) as i64))).collect();
        let state = format!("{} {:?} {free:?}", self.files_state(), printers.iter().map(|p| (p.id, self.led.loaded(p.id))).collect::<Vec<_>>());
        if *self.no_call.borrow() == state {
            return None;
        }
        for p in printers {
            let target = self.target(Some(p.id)).ok()?;
            // Settings for another printer would give the wrong numbers.
            if !self.bench.setup(&target).is_some_and(|s| s.sure && s.profile.is_ok()) {
                continue;
            }
            let rows = self.file_list(Some(p.id), now()).ok()?;
            let close = rows["files"].as_array()?.iter().find(|r| r["about"] == true && r["level"] == "tight" && r["exact"].is_null());
            if let Some(f) = close.and_then(|r| self.files.iter().find(|f| r["path"] == f.path.as_str())) {
                return Some((target, f.clone()));
            }
        }
        *self.no_call.borrow_mut() = state;
        None
    }
}

pub(crate) fn suits(file: Option<&str>, spool: &str) -> bool {
    let base = |s: &str| {
        let s = s.to_ascii_uppercase().split(|c: char| !c.is_ascii_alphanumeric()).next().unwrap_or("").to_string();
        // PA6, PA12 and PAHT are kinds of nylon.
        if s == "PAHT" || s.strip_prefix("PA").is_some_and(|n| n.starts_with(|c: char| c.is_ascii_digit())) { "PA".into() } else { s }
    };
    match file {
        Some(f) if !spool.is_empty() => base(f) == base(spool),
        _ => true,
    }
}
