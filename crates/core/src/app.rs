//! Runs everything: one thread per printer, one for the print folders.
use crate::engine::{ms, Engine, Link, Printer};
use crate::files::{self, Exact, PrintFile, Shape};
use crate::ledger::{Ms, Res};
use crate::model::{self, Facts, Model};
use crate::secrets::Secrets;
use crate::slicer::{self, Slicer};
use crate::plates::PLATES;
use crate::watch::Watch;
use crate::connect::Way;
use buddy_recorder::session::{Command, Update};
use buddy_recorder::{discovery, gcode, protocol};
use chrono::Local;
use serde_json::json;
use std::collections::HashMap;
use std::io::BufReader;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{channel, sync_channel, Receiver, RecvTimeoutError, Sender, TryRecvError};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::thread::JoinHandle;
use std::time::{Duration, Instant};

/// Pictures in the list, in points.
const SMALL: usize = 112;
/// Light, so that they can be seen on every theme.
const PAINT: [u8; 3] = [178, 196, 222];
/// How often to look for files that are too close to call.
const BENCH: Duration = Duration::from_secs(30);
/// Stands for the test cube in the list of files to slice.
pub(crate) const TEST: &str = "*test*";
/// How often to read the folders again that Windows does not watch for the app, and those that it does.
const RESCAN: Duration = Duration::from_secs(10);
const RESCAN_WATCHED: Duration = Duration::from_secs(300);
/// A slicer or a copy changes a file many times in a row; this long without a change is the end of it.
const CALM: Duration = Duration::from_millis(250);
/// How often to look at the few files that are open in the slicer.
const GLANCE: Duration = Duration::from_secs(2);
/// How often the amounts on the shelf are checked while prints use them.
const SHELF: Duration = Duration::from_secs(30);

#[derive(Clone, Copy)]
pub struct Ports {
    pub mqtt: u16,
    pub http: u16,
    pub camera: u16,
    pub discovery: u16,
}

impl Default for Ports {
    fn default() -> Self {
        Ports { mqtt: 1883, http: 80, camera: 8080, discovery: discovery::PORT }
    }
}

pub struct App {
    pub(crate) engine: Mutex<Engine>,
    pub(crate) secrets: Secrets,
    pub(crate) ports: Ports,
    pub(crate) dir: PathBuf,
    links: Mutex<HashMap<i64, Sender<()>>>,
    rescan: Mutex<Option<Sender<()>>>,
    threads: Mutex<Vec<JoinHandle<()>>>,
    look: Mutex<Option<Sender<()>>>,
    bench: Mutex<Option<Sender<()>>>,
    pub(crate) open: Mutex<Option<Arc<crate::api::Open>>>,
    pub(crate) known: Mutex<Vec<crate::api::Known>>,
    pub(crate) closing: AtomicBool,
    pub(crate) opening: Mutex<()>,
    /// Where to put requests for each printer.
    asks: Mutex<HashMap<i64, Sender<Command>>>,
    /// The models that were looked at last, so that turning one does not read it again.
    pub(crate) cameras: Mutex<HashMap<i64, Arc<crate::camera::View>>>,
    models: Mutex<Vec<(ModelKey, Arc<Model>)>>,
    /// The same for the shadows of the parts on a plate.
    pub(crate) feet: Mutex<Vec<(crate::plates::FootKey, Arc<crate::layout::Foot>)>>,
    /// Only one plate is written at a time.
    pub(crate) plating: Mutex<()>,
    pub(crate) updates: crate::updates::Updates,
    pub(crate) backups: Mutex<crate::backup::Backups>,
    /// Shows a message outside the window.
    pub tell: OnceLock<Box<dyn Fn(&str) + Send + Sync>>,
}

type ModelKey = (String, String, Ms, String);

pub fn now() -> Ms {
    ms(Local::now())
}

impl App {
    pub fn start(dir: &Path, ports: Ports) -> Res<Arc<App>> {
        Self::start_with(dir, ports, Secrets::new(dir))
    }

    /// As `start`, but the access codes stay in `dir` too: for tests and simulated printers.
    pub fn start_in_folder(dir: &Path, ports: Ports) -> Res<Arc<App>> {
        Self::start_with(dir, ports, Secrets::in_folder(dir))
    }

    fn start_with(dir: &Path, ports: Ports, secrets: Secrets) -> Res<Arc<App>> {
        std::fs::create_dir_all(dir).map_err(|e| format!("{} cannot be created: {e}", dir.display()))?;
        crate::trace::open(&dir.join("logs"));
        let (led, backups) = crate::backup::open_data(dir)?;
        let mut engine = Engine::new(led, Some(dir.join("logs")))?;
        engine.ready = dir.join("ready");
        engine.projects = dir.join("projects");
        engine.plates = dir.join("plates");
        let app = Arc::new(App { engine: Mutex::new(engine), secrets, ports, dir: dir.into(), links: Default::default(), rescan: Default::default(), threads: Default::default(), look: Default::default(), bench: Default::default(), closing: Default::default(), opening: Default::default(), asks: Default::default(), models: Default::default(), feet: Default::default(), plating: Default::default(), known: Default::default(), open: Default::default(), updates: Default::default(), backups: Mutex::new(backups), tell: OnceLock::new(), cameras: Default::default() });
        app.tell_backup();
        // Taken out first: a loop over it would hold the lock that `link` needs.
        let printers = app.engine().printers()?;
        for p in printers {
            app.link(p);
        }
        let (tx, rx) = channel();
        *app.rescan.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx.clone());
        let a = app.clone();
        let mut looked = Instant::now();
        let mut watch = Watch::new(tx);
        let mut tries = 0u32;
        app.run(move || loop {
            if a.closing.load(Ordering::Relaxed) {
                return;
            }
            let there = a.folders_there();
            // Watched first and read then, so that nothing falls in between.
            let folders = a.engine().led.folders().unwrap_or_default();
            let watched = watch.follow(&folders);
            let usual = if watched { RESCAN_WATCHED } else { RESCAN };
            // A file that is still being written is looked at again as soon as it can be finished.
            let next = if a.scan_folders() {
                tries += 1;
                (Duration::from_millis(files::SETTLE_MS as u64 + 100) * (1 << (tries / 4).min(4))).min(usual)
            } else {
                tries = 0;
                usual
            };
            let began = Instant::now();
            while let Some(left) = next.checked_sub(began.elapsed()) {
                if looked.elapsed() > SHELF {
                    looked = Instant::now();
                    a.check_stock();
                    a.cool_down(false);
                    a.back_up_daily();
                }
                match rx.recv_timeout(GLANCE.min(left)) {
                    Err(RecvTimeoutError::Disconnected) => return,
                    Err(RecvTimeoutError::Timeout) if !a.engine().saved_in_slicer() && a.folders_there() == there => {}
                    _ => break,
                }
            }
            let began = Instant::now();
            while began.elapsed() < CALM * 8 && rx.recv_timeout(CALM).is_ok() {}
        });
        let (tx, rx) = channel();
        *app.look.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        let a = app.clone();
        app.run(move || {
            loop {
                // What came in while it read is looked at at once.
                while a.read_shapes(&rx) {}
                if rx.recv().is_err() {
                    return;
                }
                while rx.try_recv().is_ok() {}
            }
        });
        let (tx, rx) = channel();
        *app.bench.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        let a = app.clone();
        app.run(move || loop {
            while a.slice_next() {}
            match rx.recv_timeout(BENCH) {
                Err(RecvTimeoutError::Disconnected) => return,
                _ => while rx.try_recv().is_ok() {},
            }
        });
        Ok(app)
    }

    /// Warns about filament that has become low.
    pub(crate) fn check_stock(&self) {
        let (news, quiet, language) = {
            let en = self.engine();
            let mut news = en.check_low(now()).unwrap_or_default();
            news.extend(en.check_care(now()).unwrap_or_default());
            // Prints that ended while the app was closed.
            let _ = en.count_prints(now());
            (news, en.led.setting("notify").as_deref() == Some("off"), en.led.setting("language").unwrap_or_default())
        };
        if let Some(tell) = self.tell.get().filter(|_| !quiet) {
            news.iter().for_each(|n| tell(&crate::lang::say(&language, n)));
        }
    }

    /// Wakes the thread that runs the slicer.
    pub(crate) fn slice_soon(&self) {
        if let Some(tx) = &*self.bench.lock().unwrap_or_else(|p| p.into_inner()) {
            let _ = tx.send(());
        }
    }

    /// Slices the next file that needs it. False when there is nothing to do.
    fn slice_next(&self) -> bool {
        if self.closing.load(Ordering::Relaxed) {
            return false;
        }
        let (given, wishes) = {
            let mut en = self.engine();
            let _ = en.adopt();
            (slicer::Make::ALL.map(|m| en.led.setting(&m.setting("slicer"))), en.wishes().unwrap_or_default())
        };
        let all = Slicer::all(|m| given[m as usize].clone());
        let setups = crate::setup::find_all(&all, &wishes);
        let (target, file, slicer, profile, tune, source, stamp) = {
            let mut en = self.engine();
            en.bench.all = all.iter().map(|s| s.make).collect();
            en.bench.setups = setups;
            let mut next = None;
            // What is asked for a printer without usable settings is dropped; the window tells why.
            while let Some(k) = en.bench.asked.pop_front() {
                let ready = en.bench.setup(&k.0).is_some_and(|s| s.profile.is_ok());
                next = if !ready { None } else if k.1 == TEST { Some((k.0, None)) } else { en.files.iter().find(|f| f.path == k.1).cloned().map(|f| (k.0, Some(f))) };
                if next.is_some() {
                    break;
                }
            }
            let Some((t, f)) = next.or_else(|| en.close_call().map(|(t, f)| (t, Some(f)))) else { return false };
            let k = (t, f.as_ref().map_or(TEST.into(), |f| f.path.clone()));
            let Some(s) = en.bench.setup(&k.0).cloned() else { return true };
            let Ok(p) = s.profile else { return true };
            let tune = f.as_ref().and_then(|_| en.tunes.get(&k).cloned()).unwrap_or_default();
            let source = f.as_ref().map(|_| en.source(&k)).unwrap_or_default();
            let stamp = f.as_ref().map(|f| en.stamp(&k.0, f)).unwrap_or_default();
            en.bench.now = Some(k.clone());
            let seconds = f.as_ref().and_then(|f| en.usual_time(f));
            en.bench.begin(seconds);
            (k.0, f, s.slicer, p, tune, source, stamp)
        };
        let work = self.dir.join("slicing");
        let progress = std::cell::RefCell::new(slicer::Progress::new(&work, &source));
        // Asked some times a second while the slicer runs.
        let stop = || {
            if let Some(part) = progress.borrow_mut().look() {
                self.engine().bench.heard = Some(part);
            }
            self.closing.load(Ordering::Relaxed)
        };
        let Some(f) = file else {
            let cube = self.dir.join("test-cube.stl");
            let r = std::fs::write(&cube, model::cube(40.0)).map_err(|x| x.to_string()).and_then(|()| slicer::slice(&slicer, &profile, &cube, &tune, &work, None, &stop));
            let _ = std::fs::remove_file(&cube);
            let mut en = self.engine();
            en.bench.end("", r.is_ok());
            en.bench.test = Some((target, match r {
                Ok(r) => json!({"grams": r.info.slicer_g.unwrap_or_else(|| r.info.grams_at(1.24)), "time": r.info.time_s, "took": r.took_s, "peak": r.peak_mb}),
                Err(why) => json!({"problem": why}),
            }));
            return true;
        };
        let ready = self.dir.join("ready");
        let _ = std::fs::create_dir_all(&ready);
        let mut h = std::hash::DefaultHasher::new();
        let key = (target, f.path.clone());
        std::hash::Hash::hash(&crate::setup::join(&key), &mut h);
        // A new name each time: the old one may be on its way to a printer.
        let mark = format!("{:016x}", std::hash::Hasher::finish(&h));
        let name = format!("{mark}-{}.gcode", now());
        let path = source.as_path();
        // The filament may have been changed since these were set.
        let fine = if tune.is_empty() { Ok(()) } else { slicer::usual(&slicer, &profile, path, tune.filament.as_deref()).and_then(|u| tune.check(&u)) };
        let r = fine.and_then(|()| slicer::slice(&slicer, &profile, path, &tune, &work, Some(&ready.join(&name)), &stop));
        if r.as_ref().is_ok_and(|r| r.kept) {
            tidy(&ready, &mark, &name);
        }
        let mut en = self.engine();
        en.bench.end(&f.name(), r.is_ok());
        if r.as_ref().is_err_and(|why| why == slicer::STOPPED) {
            return false;
        }
        let own = r.as_ref().is_ok_and(|r| r.own);
        if r.as_ref().is_ok_and(|r| r.disarmed) {
            let _ = en.log(now(), "warn", None, &format!("{}: this file names a program to start after slicing. The app sliced it without starting that program.", f.name()));
        }
        let [_, mut process, mut filament] = profile.names();
        if let Some(f) = &tune.filament {
            filament.clone_from(f);
        }
        if r.as_ref().is_ok_and(|r| r.mixed) {
            process += " (changed as set in the file)";
        }
        let x = Exact {
            size: stamp.0,
            mtime: stamp.1,
            key: (!own).then(|| profile.key.clone()),
            names: (!own).then_some([process, filament]),
            took_s: r.as_ref().map_or(0.0, |r| r.took_s),
            peak_mb: r.as_ref().ok().and_then(|r| r.peak_mb),
            tune,
            way: 1,
            by: Some(slicer.make.name().into()),
            plates: r.as_ref().map_or(0, |r| r.plates),
            kept: r.as_ref().is_ok_and(|r| r.kept).then_some(name),
            problem: r.as_ref().err().cloned(),
            info: r.ok().map(|r| r.info),
        };
        let _ = en.led.save_exact(&key, &x);
        en.exact.insert(key, x);
        en.touch();
        true
    }

    /// Reads the shapes that are new or changed, or were read with other settings.
    pub(crate) fn look_again(&self) {
        if let Some(tx) = &*self.look.lock().unwrap_or_else(|p| p.into_inner()) {
            let _ = tx.send(());
        }
    }

    fn read_shapes(&self, calls: &Receiver<()>) -> bool {
        let mut more = false;
        self.renew_plates();
        let (todo, usual) = {
            let en = self.engine();
            let fill = en.led.usual_fill();
            // A new way to estimate gets a new number here, so that all files are read again.
            let key = format!("2 {}", serde_json::to_string(&fill).unwrap_or_default());
            let old = |f: &&PrintFile| en.shapes.get(&(f.path.clone(), f.plate.clone())).is_none_or(|s| (s.size, s.mtime) != en.shown(f).1 || s.usual != key);
            let mut todo: Vec<PrintFile> = en.files.iter().filter(old).cloned().collect();
            // The newest files first; they are the ones someone is waiting for.
            todo.sort_by_key(|f| -f.mtime);
            (todo, (fill, key))
        };
        for f in todo {
            match calls.try_recv() {
                Err(TryRecvError::Disconnected) => return false,
                Ok(()) => more = true,
                Err(TryRecvError::Empty) => {}
            }
            let (source, stamp) = {
                let mut en = self.engine();
                en.reading = Some(f.folder);
                en.shown(&f)
            };
            // A damaged file must not end the reading of the others.
            let read = std::panic::catch_unwind(|| {
                let m = model::load(&source, &f.plate, usual.0)?;
                Ok::<_, String>((model::facts(&m), model::picture(&m, SMALL, model::VIEW.0, model::VIEW.1, PAINT)))
            });
            let (facts, picture) = match read {
                Ok(Ok(r)) => r,
                Ok(Err(why)) if !source.exists() || why == model::CLOSED => continue,
                Ok(Err(why)) => (Facts { problem: Some(why), ..Default::default() }, None),
                Err(_) => (Facts { problem: Some("The shape in this file cannot be read".into()), ..Default::default() }, None),
            };
            let shape = Shape { size: stamp.0, mtime: stamp.1, usual: usual.1.clone(), facts, picture: picture.is_some() };
            let mut en = self.engine();
            let key = (f.path, f.plate);
            if en.led.save_shape(&key, &shape, picture.as_deref()).is_ok() {
                en.shapes.insert(key, shape);
                en.touch();
            }
        }
        self.slice_soon();
        // Forget files that are gone.
        let mut en = self.engine();
        en.reading = None;
        let here: std::collections::HashSet<(String, String)> = en.files.iter().map(|f| (f.path.clone(), f.plate.clone())).collect();
        let gone: Vec<_> = en.shapes.keys().filter(|k| !here.contains(*k)).cloned().collect();
        // Together: a folder that is taken out can have held thousands.
        let _ = en.led.atomic(|l| gone.iter().try_for_each(|k| l.db.execute("DELETE FROM shapes WHERE path=?1 AND plate=?2", [&k.0, &k.1]).map(|_| ()).map_err(crate::ledger::e)));
        for k in gone {
            en.shapes.remove(&k);
        }
        let paths: std::collections::HashSet<&str> = en.files.iter().map(|f| f.path.as_str()).collect();
        let gone: Vec<_> = en.exact.keys().filter(|k| !paths.contains(k.1.as_str())).cloned().collect();
        let _ = en.led.atomic(|l| gone.iter().try_for_each(|k| l.db.execute("DELETE FROM exact WHERE path=?1", [crate::setup::join(k)]).map(|_| ()).map_err(crate::ledger::e)));
        for k in gone {
            en.exact.remove(&k);
        }
        more
    }

    /// A model that is in the print folders. Nothing else on the computer can be read this way.
    pub(crate) fn model(&self, path: &str, plate: &str) -> Res<Arc<Model>> {
        let (key, fill, source) = {
            let en = self.engine();
            let f = en.files.iter().find(|f| f.path == path && f.plate == plate).ok_or("This file is no longer in your folders.")?;
            let fill = en.led.usual_fill();
            let (source, stamp) = en.shown(f);
            ((f.path.clone(), f.plate.clone(), stamp.1, format!("{fill:?}")), fill, source)
        };
        let kept = |a: &App| a.models.lock().unwrap_or_else(|p| p.into_inner()).iter().find(|m| m.0 == key).map(|m| m.1.clone());
        if let Some(m) = kept(self) {
            return Ok(m);
        }
        let m = Arc::new(std::panic::catch_unwind(|| model::load(&source, plate, fill)).unwrap_or_else(|_| Err("The shape in this file cannot be read".into()))?);
        let mut all = self.models.lock().unwrap_or_else(|p| p.into_inner());
        all.retain(|x| x.0 != key);
        all.insert(0, (key, m.clone()));
        all.truncate(3);
        Ok(m)
    }

    /// A panic in one thread must not stop the counting in the others.
    #[doc(hidden)]
    pub fn engine(&self) -> MutexGuard<'_, Engine> {
        self.engine.lock().unwrap_or_else(|p| p.into_inner())
    }

    fn links(&self) -> MutexGuard<'_, HashMap<i64, Sender<()>>> {
        self.links.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn asks(&self) -> MutexGuard<'_, HashMap<i64, Sender<Command>>> {
        self.asks.lock().unwrap_or_else(|p| p.into_inner())
    }

    pub(crate) fn rescan(&self) {
        if let Some(tx) = &*self.rescan.lock().unwrap_or_else(|p| p.into_inner()) {
            let _ = tx.send(());
        }
    }

    /// Which print folders are there. One that is unplugged or comes back should show at once.
    fn folders_there(&self) -> Vec<(i64, bool)> {
        // Asking a network drive can take long, so nothing is locked meanwhile.
        let folders = self.engine().all_folders();
        folders.iter().map(|f| (f.id, Path::new(&f.path).is_dir())).collect()
    }

    /// True if a file is still being written.
    pub(crate) fn scan_folders(&self) -> bool {
        let folders = self.engine().all_folders();
        self.scan_in(folders)
    }

    /// The app has just written or removed a plate, which shows at once.
    pub(crate) fn scan_plates(&self) {
        let own = self.engine().all_folders().into_iter().filter(|f| f.id == PLATES).collect();
        self.scan_in(own);
        // One that began before must not have the last word.
        self.rescan();
    }

    fn scan_in(&self, folders: Vec<files::Folder>) -> bool {
        let mut soon = false;
        let known = self.engine().files.clone();
        for f in folders {
            // The app's own files are complete as soon as they are there.
            let at = if f.id == PLATES { Ms::MAX / 2 } else { now() };
            // Reading files takes time, so nothing is locked meanwhile.
            // A malicious file must not end the reading of all the others.
            let found = std::panic::catch_unwind(|| files::scan(&f, &known, at)).unwrap_or_else(|_| Err("A file in this folder cannot be read.".into()));
            let mut en = self.engine();
            // Removed while it was being read.
            if !en.all_folders().iter().any(|x| x.id == f.id) {
                continue;
            }
            en.checked.insert(f.id, now());
            match found {
                Err(why) => {
                    if en.closed.insert(f.id, why.clone()).is_none() {
                        en.touch();
                        let _ = en.log(now(), "warn", None, &format!("{}: {why}", f.path));
                    }
                }
                Ok((list, wait)) => {
                    soon |= wait;
                    if !en.catch_up(&list).is_empty() {
                        en.touch();
                        self.slice_soon();
                        self.look_again();
                    }
                    if en.closed.remove(&f.id).is_some() {
                        en.touch();
                    }
                    let old: Vec<_> = known.iter().filter(|x| x.folder == f.id).collect();
                    if old.len() == list.len() && old.iter().zip(&list).all(|(a, b)| **a == *b) {
                        continue;
                    }
                    // After a start only the time of arrival is new, which is not stored.
                    let same = old.len() == list.len() && old.iter().zip(&list).all(|(a, b)| **a == PrintFile { added: a.added, ..b.clone() });
                    let stamps: std::collections::HashSet<_> = old.iter().map(|x| (&x.path, &x.plate, x.size, x.mtime)).collect();
                    let fresh: Vec<_> = list.iter().filter(|x| x.info.is_some() && !stamps.contains(&(&x.path, &x.plate, x.size, x.mtime))).map(|x| x.name()).collect();
                    let saved = if same { Ok(()) } else { en.led.save_files(f.id, &en.files, &list) };
                    en.files.retain(|x| x.folder != f.id);
                    en.files.extend(list);
                    if let Err(why) = saved {
                        let _ = en.log(now(), "warn", None, &format!("print files were not stored: {why}"));
                    }
                    if !fresh.is_empty() {
                        let more = if fresh.len() > 3 { format!(" and {} more", fresh.len() - 3) } else { String::new() };
                        let _ = en.log(now(), "files", None, &format!("{}: new or changed: {}{more}", f.path, fresh[..fresh.len().min(3)].join(", ")));
                    }
                    let _ = en.match_running();
                    en.touch();
                    drop(en);
                    self.look_again();
                }
            }
        }
        soon
    }

    pub(crate) fn unlink(&self, id: i64) {
        // Dropping the sender ends the printer's thread.
        self.links().remove(&id);
        self.asks().remove(&id);
        let _ = self.engine().set_link(id, now(), Link::Off, "");
    }

    pub(crate) fn link(self: &Arc<Self>, p: Printer) {
        self.unlink(p.id);
        if !p.link {
            return;
        }
        let (tx, rx) = channel();
        self.links().insert(p.id, tx);
        let app = self.clone();
        self.run(move || app.follow(p, &rx));
    }

    pub(crate) fn run(&self, f: impl FnOnce() + Send + 'static) {
        let mut t = self.threads.lock().unwrap_or_else(|p| p.into_inner());
        t.retain(|h| !h.is_finished());
        t.push(std::thread::spawn(f));
    }

    /// Says goodbye to the printers, so that they free their few connections at once.
    pub fn stop(&self) {
        self.closing.store(true, Ordering::Relaxed);
        // The cameras go first: turning them off needs the connections.
        self.leave_cameras();
        self.cool_down(true);
        self.links().clear();
        // The watcher holds a sender too, so the thread is woken to see that the app closes.
        self.rescan();
        *self.rescan.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.look.lock().unwrap_or_else(|p| p.into_inner()) = None;
        *self.bench.lock().unwrap_or_else(|p| p.into_inner()) = None;
        let threads = std::mem::take(&mut *self.threads.lock().unwrap_or_else(|p| p.into_inner()));
        // A thread can hang on a device that does not answer. The app ends nevertheless; the data is safe at any moment.
        let until = Instant::now() + Duration::from_secs(8);
        while Instant::now() < until && threads.iter().any(|h| !h.is_finished()) {
            std::thread::sleep(Duration::from_millis(10));
        }
        crate::trace::close();
    }

    fn follow(self: &Arc<Self>, mut p: Printer, stop: &Receiver<()>) {
        let downloading = Arc::new(AtomicBool::new(false));
        let number = self.number();
        loop {
            let way = self.way(&p);
            let own = way.clone();
            let (ask, commands) = channel();
            // A printer that sends more than the app can take has to wait.
            let (emit, updates) = sync_channel(buddy_recorder::session::WAITING);
            self.asks().insert(p.id, ask.clone());
            let session = std::thread::spawn(move || own.run(number, &commands, &emit));
            if self.engine().live.get(&p.id).is_none_or(|l| l.link != Link::Lost) {
                self.note(&p, Link::Connecting, "");
            }
            let moved = self.listen(&p, &way, stop, &ask, &updates, &downloading);
            let _ = ask.send(Command::Stop);
            drop(updates);
            match moved {
                Some(host) => {
                    let en = self.engine();
                    let _ = en.led.db.execute("UPDATE printers SET host=?2 WHERE id=?1", rusqlite::params![p.id, host]);
                    let _ = en.log(now(), "link", Some(p.id), &format!("found at a new address, {host}"));
                    p.host = host;
                }
                None => {
                    let _ = session.join();
                    return;
                }
            }
        }
    }

    /// How to reach a printer, with its access code.
    pub(crate) fn way(&self, p: &Printer) -> Way {
        Way::to(p, self.secrets.get(&p.serial), self.ports)
    }

    /// Under this number the printers know this installation, also after a restart or an update.
    fn number(&self) -> u16 {
        let en = self.engine();
        en.led.setting("number").and_then(|n| n.parse().ok()).unwrap_or_else(|| {
            let n = (std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos() / 1000) % 9000) as u16;
            let _ = en.led.set("number", &n.to_string());
            n
        })
    }

    fn note(&self, p: &Printer, link: Link, note: &str) {
        let _ = self.engine().set_link(p.id, now(), link, note);
    }

    /// Returns a new address if the printer moved, or None when the connection should end.
    fn listen(self: &Arc<Self>, p: &Printer, way: &Way, stop: &Receiver<()>, ask: &Sender<Command>, updates: &Receiver<Update>, downloading: &Arc<AtomicBool>) -> Option<String> {
        let mut failures = 0;
        let (mut since, mut many) = (Instant::now(), 0);
        loop {
            if let Err(TryRecvError::Disconnected) = stop.try_recv() {
                return None;
            }
            match updates.recv_timeout(Duration::from_millis(300)) {
                Ok(Update::Connected) => {
                    failures = 0;
                    self.note(p, Link::Connected, "");
                    // Sent after the status request that every connection starts with.
                    let _ = ask.send(Command::Ask(protocol::GET_HISTORY, json!({})));
                }
                Ok(Update::Disconnected(why)) => {
                    failures += 1;
                    self.note(p, Link::Lost, &plain(&why));
                    if failures % 3 == 0 {
                        if let Some(host) = way.moved() {
                            return Some(host);
                        }
                    }
                }
                Ok(Update::WrongCode) => {
                    self.note(p, Link::WrongCode, if !p.kind.known() { "The printer asks for an API key, or refused the one it got." } else { "The printer refused the access code." });
                    let _ = stop.recv();
                    return None;
                }
                Ok(Update::Message(m)) => {
                    // Real printers send a few in a second. A flood must not keep the computer busy.
                    many += 1;
                    if many >= RUSH {
                        std::thread::sleep(Duration::from_secs(1).saturating_sub(since.elapsed()));
                    }
                    if many >= RUSH || since.elapsed() >= Duration::from_secs(1) {
                        (since, many) = (Instant::now(), 0);
                    }
                    let r = self.engine().on_message(p.id, Local::now(), &m);
                    match r {
                        Ok(asks) => {
                            for (method, params) in asks {
                                let _ = ask.send(Command::Ask(method, params));
                            }
                        }
                        Err(why) => {
                            let _ = self.engine().log(now(), "warn", Some(p.id), &format!("a message could not be stored: {why}"));
                        }
                    }
                }
                Err(RecvTimeoutError::Timeout) => {}
                Err(RecvTimeoutError::Disconnected) => return None,
            }
            if !downloading.load(Ordering::Relaxed) {
                let wanted = self.engine().wanted_file(p.id, now());
                if let Ok(Some((job, file))) = wanted {
                    downloading.store(true, Ordering::Relaxed);
                    let (app, busy, way) = (self.clone(), downloading.clone(), way.clone());
                    std::thread::spawn(move || {
                        let r = way.download(&file)
                            .and_then(|r| gcode::analyse(BufReader::with_capacity(1 << 18, r)))
                            .map_err(|e| e.to_string());
                        let _ = app.engine().on_file(job, now(), r);
                        busy.store(false, Ordering::Relaxed);
                    });
                }
            }
        }
    }
}

/// Keeps the newest sliced files for printing, within limits. Everything here can be made again.
fn tidy(dir: &Path, mark: &str, name: &str) {
    const MOST: usize = 20;
    const BYTES: u64 = 1 << 30;
    let mut all: Vec<_> = std::fs::read_dir(dir).into_iter().flatten().flatten().filter_map(|x| {
        let m = x.metadata().ok().filter(|m| m.is_file())?;
        Some((m.modified().ok()?, m.len(), x.path(), x.file_name().to_string_lossy().into_owned()))
    }).collect();
    all.sort_by_key(|x| (x.3 != name, std::cmp::Reverse(x.0)));
    let (mut n, mut bytes) = (0, 0);
    for (_, size, path, file) in all {
        n += 1;
        bytes += size;
        if file != name && (file.starts_with(mark) || n > MOST || bytes > BYTES) {
            let _ = std::fs::remove_file(path);
        }
    }
}

/// Messages of one printer that are handled within a second.
const RUSH: u32 = 50;

/// Network errors in words.
fn plain(why: &str) -> String {
    let w = why.to_ascii_lowercase();
    if w.contains("refused") && !w.contains("printer refused") {
        "The printer's address answers, but not on the printer connection. Is LAN Only mode on?".into()
    } else if w.contains("timed out") || w.contains("timeout") || w.contains("unreachable") || w.contains("no route") {
        "No answer at this address. Is the printer on?".into()
    } else {
        why.into()
    }
}
