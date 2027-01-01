//! Opens files in the slicer and follows what is saved there.
//!
//! A project for this printer is opened as it is. For everything else the slicer first makes a
//! project that holds the settings of the app. It is kept in the app's own folder and stands for the
//! file from then on, so that nothing in the user's folders changes.
use crate::app::{now, App};
use crate::engine::Engine;
use crate::files::{PrintFile, UNSLICED};
use crate::ledger::{e, Ledger, Ms, Res};
use crate::setup::{join, split, Key};
use crate::slicer::{self, Tune};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::UNIX_EPOCH;

/// The slicer may still be writing.
const SETTLE_MS: Ms = 3000;

#[derive(Debug, Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Linked {
    /// Place of the project in the app's folder; none if the slicer has the file itself.
    pub project: Option<String>,
    /// Size and time of what the slicer has, when it was last read.
    pub seen: (u64, Ms),
    /// Size and time of the user's file when the project was made.
    pub from: (u64, Ms),
    /// The user's file is another one now.
    pub moved: bool,
    /// Opened since the app was started, so it is looked at more often.
    #[serde(skip)]
    pub open: bool,
}

/// Built part by part, so that Windows gets a path with its own separators only.
fn place(projects: &Path, p: &str) -> PathBuf {
    p.split('/').fold(projects.into(), |a: PathBuf, x| a.join(x))
}

fn stat(p: &Path) -> Option<(u64, Ms)> {
    let m = std::fs::metadata(p).ok()?;
    Some((m.len(), m.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as Ms))
}

impl Ledger {
    pub fn links(&self) -> Res<HashMap<Key, Linked>> {
        let mut q = self.db.prepare_cached("SELECT path, data FROM links").map_err(e)?;
        let r = q.query_map([], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))).map_err(e)?;
        Ok(r.flatten().filter_map(|(p, x)| Some((split(p), serde_json::from_str(&x).ok()?))).collect())
    }

    fn save_link(&self, k: &Key, l: Option<&Linked>) -> Res<()> {
        match l {
            Some(l) => self.db.execute("INSERT OR REPLACE INTO links VALUES(?1,?2)", [&join(k), &serde_json::to_string(l).map_err(e)?]),
            None => self.db.execute("DELETE FROM links WHERE path=?1", [join(k)]),
        }.map_err(e)?;
        Ok(())
    }
}

impl Engine {
    /// The file that is really read and sliced for a line in the list.
    pub fn source(&self, k: &Key) -> PathBuf {
        self.links.get(k).and_then(|l| l.project.as_ref()).map(|p| place(&self.projects, p)).filter(|p| p.is_file()).unwrap_or_else(|| k.1.clone().into())
    }

    /// The version whose shape is shown: what was saved last for any printer. With its size and time.
    pub fn shown(&self, f: &PrintFile) -> (PathBuf, (u64, Ms)) {
        let last = self.links.iter().filter(|(k, l)| k.1 == f.path && l.project.is_some()).max_by_key(|(_, l)| l.seen.1);
        last.map_or_else(|| (f.path.clone().into(), (f.size, f.mtime)), |(k, l)| (self.source(k), l.seen))
    }

    fn drop_tune(&mut self, k: &Key) {
        self.tunes.remove(k);
        let _ = self.led.save_tune(k, &Tune::default());
    }

    /// Looks what was saved in the slicer since the last time, for the files that were found. Returns the
    /// files that this is about.
    pub(crate) fn catch_up(&mut self, found: &[PrintFile]) -> Vec<Key> {
        let mut saved = Vec::new();
        // Most files are never opened from here.
        let linked: Vec<Key> = self.links.keys().cloned().collect();
        for k in linked {
            let Some(f) = found.iter().find(|f| f.path == k.1 && f.problem.as_deref() == Some(UNSLICED)) else { continue };
            let Some(mut l) = self.links.get(&k).cloned() else { continue };
            let before = l.clone();
            let is = match &l.project {
                Some(p) => {
                    let Some(is) = stat(&place(&self.projects, p)) else {
                        // Someone emptied the app's folder.
                        self.links.remove(&k);
                        let _ = self.led.save_link(&k, None);
                        continue;
                    };
                    l.moved = (f.size, f.mtime) != l.from;
                    if (now() - is.1).abs() < SETTLE_MS { l.seen } else { is }
                }
                None => (f.size, f.mtime),
            };
            if is != l.seen {
                l.seen = is;
                saved.push(k.clone());
            }
            if l != before {
                let _ = self.led.save_link(&k, Some(&l));
                self.links.insert(k, l);
            }
        }
        for k in &saved {
            // The last word counts: the slicer was opened with the app's settings in the file.
            self.drop_tune(k);
            self.bench.ask(k);
            let name = Path::new(&k.1).file_name().unwrap_or_default().to_string_lossy().into_owned();
            let _ = self.log(now(), "files", None, &format!("{name}: saved in the slicer, slicing it again"));
        }
        saved
    }

    /// Whether something that is open in the slicer was saved there.
    pub(crate) fn saved_in_slicer(&self) -> bool {
        self.links.iter().filter(|(_, l)| l.open).any(|(k, l)| {
            let p = l.project.as_ref().map_or_else(|| k.1.clone().into(), |p| place(&self.projects, p));
            stat(&p).is_some_and(|is| is != l.seen && (now() - is.1).abs() >= SETTLE_MS)
        })
    }
}

impl App {
    pub(crate) fn open_in_slicer(&self, a: &Value) -> Res<Value> {
        // Two clicks must not make the same project at once.
        let _one = self.opening.lock().unwrap_or_else(|p| p.into_inner());
        let path = a["path"].as_str().unwrap_or("").to_string();
        let (k, f, slicer, profile, tune, source, linked) = {
            let en = self.engine();
            let k = (en.target(a["printer"].as_i64())?, path.clone());
            // Only what is in the user's folders is given to the slicer.
            let f = en.files.iter().find(|f| f.path == path).cloned().ok_or("This file is no longer in your folders.")?;
            let s = en.bench.setup(&k.0).cloned().ok_or("No slicer was found that the app can use. Give its place under Settings on the Files screen.")?;
            let more = (en.tunes.get(&k).cloned().unwrap_or_default(), en.source(&k), en.links.get(&k).cloned());
            (k, f, s.slicer, s.profile.ok(), more.0, more.1, more.2)
        };
        if !source.is_file() {
            return Err("This file cannot be found. Is the drive connected?".into());
        }
        // Sliced files hold their settings already.
        if f.problem.as_deref() != Some(UNSLICED) {
            slicer::launch(&slicer, &source)?;
            return Ok(Value::Null);
        }
        let own = profile.as_ref().is_some_and(|p| slicer::is_own(p, &source));
        // Cura makes no project without its window, so there is nothing that could stay in step.
        if slicer.make == slicer::Make::Cura && tune.is_empty() && !own {
            slicer::launch(&slicer, &source)?;
            return Ok(Value::Null);
        }
        let mut note = Value::Null;
        let mut open = source.clone();
        if own && tune.is_empty() {
            let mut en = self.engine();
            let l = Linked { open: true, ..linked.unwrap_or(Linked { seen: (f.size, f.mtime), from: (f.size, f.mtime), ..Default::default() }) };
            en.led.save_link(&k, Some(&l))?;
            en.links.insert(k.clone(), l);
        } else {
            let name = linked.as_ref().and_then(|l| l.project.clone()).unwrap_or_else(|| {
                let stem = Path::new(&path).file_stem().unwrap_or_default().to_string_lossy();
                format!("{}/{stem}.3mf", now())
            });
            let to = place(&self.dir.join("projects"), &name);
            let made = match &profile {
                Some(p) => slicer::project_for(&slicer, p, &source, &tune, &self.dir.join("opening"), &to, &|| self.closing.load(std::sync::atomic::Ordering::Relaxed)),
                None => Err("the settings of the slicer are not known".into()),
            };
            match made.and_then(|()| stat(&to).ok_or_else(|| "the project was not written".into())) {
                Err(why) => {
                    let _ = self.engine().log(now(), "warn", None, &format!("{}: opened in the slicer without the settings of the app: {why}", f.name()));
                    note = json!(format!("Opened without the settings from Printer Buddy, and it will not stay in step: {why}"));
                }
                Ok(is) => {
                    let mut en = self.engine();
                    let good = en.exact.get(&k).filter(|x| x.is_for(en.stamp(&k.0, &f)) && x.problem.is_none() && !en.outdated(&k, x)).cloned();
                    let l = Linked { project: Some(name), seen: is, from: linked.filter(|l| l.project.is_some()).map_or((f.size, f.mtime), |l| l.from), moved: false, open: true };
                    en.led.save_link(&k, Some(&l))?;
                    en.links.insert(k.clone(), l);
                    // The same settings, now in the project, so the numbers and the sliced file still count.
                    if let Some(mut x) = good {
                        (x.size, x.mtime, x.key, x.names, x.tune) = (is.0, is.1, None, None, Tune::default());
                        let _ = en.led.save_exact(&k, &x);
                        en.exact.insert(k.clone(), x);
                    }
                    en.drop_tune(&k);
                    en.touch();
                    drop(en);
                    self.look_again();
                    open = to;
                }
            }
        }
        slicer::launch(&slicer, &open)?;
        self.rescan();
        Ok(note)
    }

    /// The line shows the user's own file again. The project stays where it is.
    pub(crate) fn use_original(&self, printer: Option<i64>, path: &str) -> Res<Value> {
        let mut en = self.engine();
        let k = (en.target(printer)?, path.to_string());
        en.led.save_link(&k, None)?;
        en.links.remove(&k);
        en.led.db.execute("DELETE FROM exact WHERE path=?1", [join(&k)]).map_err(e)?;
        en.exact.remove(&k);
        en.drop_tune(&k);
        drop(en);
        self.look_again();
        self.rescan();
        Ok(Value::Null)
    }
}
