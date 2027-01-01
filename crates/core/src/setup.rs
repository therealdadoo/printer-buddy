//! Which slicer and which settings are used for each printer.
//!
//! Printers of the same model share them, and with them the sliced files. What belongs to one such kind
//! of printer is kept under its `target`. Before 0.2.25 there was one target for all, the empty one.
use crate::connect::Kind;
use crate::engine::{Bench, Engine, Printer};
use crate::ledger::{e, Ledger, Ms, Res};
use crate::slicer::{self, Make, Profile, Slicer};
use rusqlite::params;
use std::collections::{HashMap, HashSet};
use std::sync::Arc;

/// Something that is kept for a target and a file.
pub type Key = (String, String);

/// As it is in the database. Paths have no line breaks.
pub(crate) fn join(k: &Key) -> String {
    if k.0.is_empty() { k.1.clone() } else { format!("{}\n{}", k.0, k.1) }
}

pub(crate) fn split(s: String) -> Key {
    match s.split_once('\n') { Some((t, p)) => (t.into(), p.into()), None => (String::new(), s) }
}

/// The slicer for one kind of printer, and what is chosen in it.
#[derive(Clone)]
pub struct Setup {
    pub slicer: Slicer,
    pub profile: Result<Arc<Profile>, String>,
    /// The settings are for this printer. Otherwise the slicer has none, and they are for another one.
    pub sure: bool,
}

impl Setup {
    pub fn key(&self) -> Option<&str> {
        self.profile.as_ref().ok().map(|p| p.key.as_str())
    }
}

/// What has to be known to find the settings for a printer.
pub(crate) struct Wish {
    target: String,
    models: Vec<String>,
    /// The slicer that the user chose for this printer, and the one for all.
    make: Option<Make>,
    usual: Option<Make>,
    machines: HashMap<&'static str, String>,
    filaments: HashMap<&'static str, String>,
    /// The models of the user's other printers, and whether the app does not know the model of one of them.
    others: Vec<String>,
    puzzle: bool,
}

/// The model by the name that slicers use, if the app knows it.
fn model(p: &Printer) -> Option<&str> {
    matches!(p.kind, Kind::Cc2 | Kind::Bambu).then_some(p.model.as_str()).filter(|m| !m.is_empty())
}

fn machine_key(make: Make, printer: i64) -> String {
    format!("machine {} {printer}", make.id())
}

impl Ledger {
    /// A setting for one kind of printer, or else the one for all. Empty: chosen to be none.
    fn setting_for(&self, name: &str, target: &str) -> Option<String> {
        self.setting(&format!("{name} @{target}")).filter(|_| !target.is_empty()).or_else(|| self.setting(name)).filter(|v| !v.is_empty())
    }

    pub(crate) fn set_for(&self, name: &str, target: &str, value: &str) -> Res<()> {
        self.set(&if target.is_empty() { name.to_string() } else { format!("{name} @{target}") }, value)
    }
}

impl Engine {
    /// The printer settings that the user named, in any of the slicers.
    pub(crate) fn machine(&self, printer: i64, make: Make) -> Option<String> {
        self.led.setting(&machine_key(make, printer)).filter(|m| !m.is_empty())
    }

    fn target_for(&self, p: &Printer) -> String {
        let base = model(p).map_or_else(|| format!("#{}", p.id), str::to_lowercase);
        // Two printers of a model with different nozzles are told apart by the settings that were chosen.
        let own: Vec<String> = Make::ALL.iter().filter_map(|m| self.machine(p.id, *m)).collect();
        if own.is_empty() || base.starts_with('#') { base } else { format!("{base} | {}", own.join(" | ")) }
    }

    /// What belongs together for a printer; for the first one if none is named.
    pub(crate) fn target(&self, printer: Option<i64>) -> Res<String> {
        let all = self.printers()?;
        Ok(all.iter().find(|p| Some(p.id) == printer).or(all.first()).map(|p| self.target_for(p)).unwrap_or_default())
    }

    pub(crate) fn filament_for(&self, make: Make, target: &str) -> Option<String> {
        self.led.setting_for(&make.setting("filament"), target)
    }

    /// Does a file name another printer than this one, as far as the app can tell?
    pub(crate) fn not_for(&self, p: &Printer, all: &[Printer], made_for: &str) -> bool {
        let is = |m: &str| made_for.to_lowercase().ends_with(&m.to_lowercase());
        match model(p) {
            Some(m) => !is(m),
            None => self.sliced_for(p.id).as_deref() != Some(made_for) && all.iter().filter_map(model).any(is),
        }
    }

    pub(crate) fn wishes(&self) -> Res<Vec<Wish>> {
        let all = self.printers()?;
        let usual = self.led.setting("slicer make").and_then(|m| Make::read(&m));
        let mut out: Vec<Wish> = Vec::new();
        for p in all.iter().map(Some).chain(all.is_empty().then_some(None)) {
            let target = p.map(|p| self.target_for(p)).unwrap_or_default();
            if out.iter().any(|w| w.target == target) {
                continue;
            }
            let models: Vec<String> = p.and_then(|p| model(p).map(Into::into).or_else(|| self.sliced_for(p.id))).into_iter().collect();
            out.push(Wish {
                make: self.led.setting(&format!("slicer make @{target}")).and_then(|m| Make::read(&m)),
                usual,
                machines: Make::ALL.iter().filter_map(|m| Some((m.id(), self.machine(p?.id, *m)?))).collect(),
                filaments: Make::ALL.iter().filter_map(|m| Some((m.id(), self.filament_for(*m, &target)?))).collect(),
                others: all.iter().filter(|o| Some(o.id) != p.map(|p| p.id)).filter_map(model).filter(|m| !models.iter().any(|x| x == m)).map(Into::into).collect(),
                puzzle: p.is_some_and(|p| all.iter().any(|o| o.id != p.id && model(o).is_none() && self.sliced_for(o.id).is_none())),
                models, target,
            });
        }
        Ok(out)
    }

    /// Gives everything that is kept under one target to another that has nothing yet.
    pub(crate) fn hand_over(&mut self, from: &str, to: &str) -> Res<()> {
        if from == to {
            return Ok(());
        }
        fn go<T: Clone>(all: &mut HashMap<Key, T>, from: &str, to: &str) -> Vec<(Key, Key)> {
            let old: Vec<Key> = all.keys().filter(|k| k.0 == from).cloned().collect();
            old.into_iter().filter_map(|k| {
                let new = (to.to_string(), k.1.clone());
                let v = all.remove(&k)?;
                all.entry(new.clone()).or_insert(v);
                Some((k, new))
            }).collect()
        }
        let moved = [("exact", go(&mut self.exact, from, to)), ("tunes", go(&mut self.tunes, from, to)), ("links", go(&mut self.links, from, to))];
        if moved.iter().any(|m| !m.1.is_empty()) {
            self.led.atomic(|l| {
                for (table, keys) in &moved {
                    for (old, new) in keys {
                        l.db.execute(&format!("UPDATE OR IGNORE {table} SET path=?2 WHERE path=?1"), params![join(old), join(new)]).map_err(e)?;
                        l.db.execute(&format!("DELETE FROM {table} WHERE path=?1"), [join(old)]).map_err(e)?;
                    }
                }
                Ok(())
            })?;
            self.touch();
        }
        Ok(())
    }

    /// What was kept for all printers together belongs to the first of them.
    pub(crate) fn adopt(&mut self) -> Res<()> {
        let first = self.target(None)?;
        self.hand_over("", &first)
    }

    /// Names the settings of a slicer that are for this printer; none lets the app find them.
    pub(crate) fn set_machine(&mut self, printer: i64, make: Make, name: &str) -> Res<()> {
        let before = self.target(Some(printer))?;
        self.led.set(&machine_key(make, printer), name)?;
        let after = self.target(Some(printer))?;
        let all = self.printers()?;
        // Nobody else needs what was set for the files.
        if !all.iter().any(|p| self.target_for(p) == before) {
            for m in Make::ALL {
                for k in ["slicer make".to_string(), m.setting("filament")] {
                    if let Some(v) = self.led.setting(&format!("{k} @{before}")) {
                        self.led.set_for(&k, &after, &v)?;
                    }
                }
            }
            self.hand_over(&before, &after)?;
        }
        Ok(())
    }

    /// Size and time of the file that is sliced for this target: the project that the slicer has, or the file.
    pub(crate) fn stamp(&self, target: &str, f: &crate::files::PrintFile) -> (u64, Ms) {
        self.links.get(&(target.into(), f.path.clone())).filter(|l| l.project.is_some()).map_or((f.size, f.mtime), |l| l.seen)
    }
}

/// Finds the slicer and the settings for one kind of printer.
pub(crate) fn find(all: &[Slicer], w: &Wish) -> Option<Setup> {
    let of = |s: &Slicer| {
        let machine = w.machines.get(s.make.id()).map(String::as_str);
        match slicer::choose(s, &w.models, machine) {
            Err(why) => Setup { slicer: s.clone(), profile: Err(why), sure: false },
            Ok((p, sure)) => {
                // Without a known model, the printer chosen in the slicer may be another one that the user has.
                let made_for = p.machine["printer_model"].as_str().unwrap_or("").to_lowercase();
                let sure = sure && (machine.is_some() || !w.models.is_empty() || !w.puzzle && !w.others.iter().any(|m| made_for.ends_with(&m.to_lowercase())));
                // Settings that are gone from the slicer do not count any more.
                let p = match w.filaments.get(s.make.id()) { Some(f) => slicer::with_filament(s, p.clone(), f).unwrap_or(p), None => p };
                Setup { slicer: s.clone(), profile: Ok(Arc::new(p)), sure }
            }
        }
    };
    if let Some(s) = w.make.and_then(|m| all.iter().find(|s| s.make == m)) {
        return Some(of(s));
    }
    let first = of(&Slicer::pick(all, w.usual)?);
    if first.sure || w.models.is_empty() && w.others.is_empty() {
        return Some(first);
    }
    // Another slicer may be the one for this printer.
    Some(all.iter().filter(|s| s.make != first.slicer.make).map(of).find(|x| x.sure).unwrap_or(first))
}

pub(crate) type Setups = HashMap<String, Setup>;

pub(crate) fn find_all(all: &[Slicer], wishes: &[Wish]) -> Setups {
    wishes.iter().filter_map(|w| Some((w.target.clone(), find(all, w)?))).collect()
}

impl Bench {
    pub fn setup(&self, target: &str) -> Option<&Setup> {
        self.setups.get(target)
    }

    /// What the slicer for these files is called in messages.
    pub fn name(&self, target: &str) -> &'static str {
        self.setup(target).map_or("the slicer", |s| s.slicer.make.name())
    }

    /// Slices a file whose settings are new. If it is being sliced right now, that is with the old
    /// ones, so it gets another turn.
    pub fn ask(&mut self, k: &Key) {
        if !self.asked.contains(k) {
            self.asked.push_back(k.clone());
        }
    }

    /// Slices a file, unless that is happening already.
    pub fn ask_once(&mut self, k: &Key) {
        if self.now.as_ref() != Some(k) {
            self.ask(k);
        }
    }

    /// The same for many at once, which can be all files of a large folder.
    pub fn ask_all(&mut self, target: &str, paths: impl IntoIterator<Item = String>) -> usize {
        let mut there: HashSet<Key> = self.asked.iter().cloned().chain(self.now.clone()).collect();
        let before = self.asked.len();
        for k in paths.into_iter().map(|p| (target.to_string(), p)) {
            if there.insert(k.clone()) {
                self.asked.push_back(k);
            }
        }
        self.asked.len() - before
    }
}
