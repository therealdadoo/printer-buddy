//! Copies of the database: one a day, one before a new version first touches it, and one before a copy is
//! brought back. A copy is a whole database of its own, made while the app goes on, and checked before it counts.
use crate::app::{now, App};
use crate::ledger::{e, Ledger, Ms, Res};
use chrono::{Local, NaiveDateTime, TimeZone};
use rusqlite::{Connection, ErrorCode, OpenFlags};
use serde_json::{json, Value};
use std::path::{Path, PathBuf};
use std::sync::MutexGuard;
use std::time::{Duration, Instant, UNIX_EPOCH};

pub(crate) const DATA: &str = "buddy.db";
const FOLDER: &str = "backups";
/// Names the copy that takes the place of the data at the next start.
const WISH: &str = "restore.txt";
const VERSION: &str = env!("CARGO_PKG_VERSION");
const DAY: Ms = 24 * 3600 * 1000;
/// After a failure.
const AGAIN: Duration = Duration::from_secs(3600);
/// Why a copy was made, and how many of that kind are kept.
const KINDS: [(&str, usize); 4] = [("day", 10), ("version", 5), ("restore", 5), ("asked", 10)];
const SHAPE: &str = "%Y-%m-%d-%H%M%S";

/// How the data came to be what it is, if a copy was brought back at this start.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Back { pub made: Ms, /// The data could not be read any more, so nobody was asked.
    pub damaged: bool }

#[derive(Default)]
pub(crate) struct Backups { last: Option<Ms>, tried: Option<Instant>, problem: Option<String>, pub back: Option<Back>, /// What went wrong when a copy was to be brought back.
    pub failed: Option<String> }

fn folder(dir: &Path) -> PathBuf {
    dir.join(FOLDER)
}

/// When and why, from the name of a copy. Files that the user put there have other names, and are never removed.
fn read_name(name: &str) -> Option<(Ms, &'static str)> {
    let (time, why) = name.strip_prefix("buddy-")?.strip_suffix(".db")?.split_at_checked(17)?;
    // Two in one second get a number.
    let why = why.strip_prefix('-')?.split('-').next()?;
    let why = KINDS.iter().find(|k| k.0 == why)?.0;
    let t = NaiveDateTime::parse_from_str(time, SHAPE).ok()?;
    Some((Local.from_local_datetime(&t).earliest()?.timestamp_millis(), why))
}

/// The app's own copies, the newest first.
fn own(dir: &Path) -> Vec<(Ms, &'static str, PathBuf)> {
    let mut all: Vec<_> = std::fs::read_dir(folder(dir)).into_iter().flatten().flatten()
        .filter_map(|f| read_name(f.file_name().to_str()?).map(|(t, w)| (t, w, f.path()))).collect();
    all.sort_by(|a, b| b.cmp(a));
    all
}

fn open(path: &Path, flags: OpenFlags) -> rusqlite::Result<Connection> {
    let db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_timeout(Duration::from_secs(5))?;
    Ok(db)
}

/// Reads all of it. An error says what is wrong.
fn sound(db: &Connection) -> rusqlite::Result<bool> {
    Ok(db.query_row("PRAGMA quick_check(1)", [], |r| r.get::<_, String>(0))? == "ok")
}

fn is_damage(x: &rusqlite::Error) -> bool {
    matches!(x.sqlite_error_code(), Some(ErrorCode::DatabaseCorrupt | ErrorCode::NotADatabase))
}

const DAMAGED: &str = "The data file is damaged, so no copy of it can be made. Bring an older copy back.";

/// Makes a copy, and removes the oldest ones of its kind.
fn copy(dir: &Path, why: &'static str) -> Res<PathBuf> {
    let to = folder(dir);
    let told = |x: std::io::Error| format!("No copy of the data could be made: {x}");
    std::fs::create_dir_all(&to).map_err(told)?;
    let time = Local::now().format(SHAPE).to_string();
    let done = (1..).map(|n| to.join(if n == 1 { format!("buddy-{time}-{why}.db") } else { format!("buddy-{time}-{why}-{n}.db") })).find(|p| !p.exists()).unwrap_or_default();
    let part = done.with_extension("part");
    let _ = std::fs::remove_file(&part);
    let made = (|| {
        let db = open(&dir.join(DATA), OpenFlags::SQLITE_OPEN_READ_WRITE)?;
        db.execute("VACUUM INTO ?1", [part.to_string_lossy()])?;
        sound(&open(&part, OpenFlags::SQLITE_OPEN_READ_ONLY)?)
    })();
    let made = match made {
        Ok(true) => std::fs::File::options().write(true).open(&part).and_then(|f| f.sync_all()).and_then(|()| std::fs::rename(&part, &done)).map_err(told),
        Ok(false) => Err(DAMAGED.into()),
        Err(x) if is_damage(&x) => Err(DAMAGED.into()),
        Err(x) => Err(format!("No copy of the data could be made: {x}")),
    };
    if made.is_err() {
        let _ = std::fs::remove_file(&part);
        return made.map(|()| done);
    }
    let most = KINDS.iter().find(|k| k.0 == why).map_or(1, |k| k.1);
    for (_, _, old) in own(dir).into_iter().filter(|c| c.1 == why).skip(most) {
        let _ = std::fs::remove_file(old);
    }
    Ok(done)
}

fn number(version: &str) -> Vec<u32> {
    version.split('.').map(|n| n.parse().unwrap_or(0)).collect()
}

/// What is in a copy. An error is for the user.
fn look(path: &Path) -> Res<Value> {
    const NO: &str = "This file is not a copy of the app's data, or it is damaged.";
    let db = open(path, OpenFlags::SQLITE_OPEN_READ_ONLY).map_err(|_| NO)?;
    let count = |q: &str| db.query_row(q, [], |r| r.get::<_, i64>(0)).map_err(|_| NO);
    let (spools, prints, printers) = (count("SELECT count(*) FROM spools")?, count("SELECT count(*) FROM jobs")?, count("SELECT count(*) FROM printers")?);
    let version: Option<String> = db.query_row("SELECT value FROM settings WHERE key='version'", [], |r| r.get(0)).ok();
    if version.as_ref().is_some_and(|v| number(v) > number(VERSION)) {
        return Err("This copy was made by a newer version of the app.".into());
    }
    if !sound(&db).unwrap_or(false) {
        return Err(NO.into());
    }
    Ok(json!({"spools": spools, "prints": prints, "printers": printers, "version": version}))
}

fn made(path: &Path) -> Ms {
    let name = path.file_name().and_then(|n| n.to_str()).and_then(read_name);
    name.map(|n| n.0).or_else(|| Some(path.metadata().ok()?.modified().ok()?.duration_since(UNIX_EPOCH).ok()?.as_millis() as Ms)).unwrap_or(0)
}

/// The data with what SQLite keeps beside it.
fn parts(db: &Path) -> [PathBuf; 3] {
    ["", "-wal", "-shm"].map(|x| { let mut p = db.as_os_str().to_owned(); p.push(x); p.into() })
}

/// Puts a copy in the place of the data. What was there stays under another name.
fn put(dir: &Path, from: &Path, damaged: bool) -> Res<Back> {
    let (db, new) = (dir.join(DATA), dir.join("buddy.new"));
    let told = |x: std::io::Error| format!("The copy could not be brought back: {x}");
    // A new file, and complete before anything is moved.
    std::fs::copy(from, &new).and_then(|_| std::fs::File::options().write(true).open(&new)?.sync_all()).map_err(told)?;
    let kept = if damaged || copy(dir, "restore").is_err() {
        Some(dir.join(format!("buddy-damaged-{}.db", Local::now().format(SHAPE))))
    } else { None };
    let (old, aside) = (parts(&db), kept.as_ref().map(|k| parts(k)));
    // The file itself goes first: if that fails, nothing has changed.
    for (n, p) in old.iter().enumerate().filter(|(_, p)| p.exists()) {
        match &aside {
            Some(to) => std::fs::rename(p, &to[n]),
            // It is among the copies now.
            None if n > 0 => std::fs::remove_file(p),
            None => Ok(()),
        }.map_err(told)?;
    }
    std::fs::rename(&new, &db).map_err(told)?;
    Ok(Back { made: made(from), damaged })
}

/// Opens the data. Before that, a copy is brought back if the user asked for it, and one is made if another version
/// of the app wrote the data last, because this one may change how it is kept.
pub(crate) fn open_data(dir: &Path) -> Res<(Ledger, Backups)> {
    let (db, wish) = (dir.join(DATA), dir.join(WISH));
    let mut b = Backups::default();
    if let Ok(name) = std::fs::read_to_string(&wish) {
        // Once only, whatever comes of it.
        std::fs::remove_file(&wish).map_err(|x| format!("{} cannot be removed: {x}", wish.display()))?;
        let from = folder(dir).join(name.trim());
        match look(&from).and_then(|_| put(dir, &from, false)) {
            Ok(back) => b.back = Some(back),
            Err(why) => b.failed = Some(why),
        }
    }
    if db.exists() {
        let wrote = open(&db, OpenFlags::SQLITE_OPEN_READ_WRITE).and_then(|c| c.query_row("SELECT value FROM settings WHERE key='version'", [], |r| r.get::<_, String>(0))).ok();
        if wrote.as_deref() != Some(VERSION) && b.back.is_none() {
            if let Err(why) = copy(dir, "version") {
                crate::trace::note("backup", &why);
                b.problem = Some(why);
            }
        }
    }
    let led = match Ledger::open(&db) {
        Ok(l) => l,
        Err(why) => {
            let bad = open(&db, OpenFlags::SQLITE_OPEN_READ_WRITE).and_then(|c| sound(&c));
            if !(matches!(bad, Ok(false)) || bad.as_ref().is_err_and(is_damage)) {
                return Err(why);
            }
            crate::trace::note("backup", &format!("the data cannot be read: {why}"));
            let good = own(dir).into_iter().map(|c| c.2).find(|p| look(p).is_ok()).ok_or(why)?;
            b.back = Some(put(dir, &good, true)?);
            b.problem = None;
            Ledger::open(&db)?
        }
    };
    led.set("version", VERSION)?;
    b.last = own(dir).first().map(|c| c.0);
    Ok((led, b))
}

impl App {
    fn backups(&self) -> MutexGuard<'_, Backups> {
        self.backups.lock().unwrap_or_else(|p| p.into_inner())
    }

    /// Writes into the log how this start went.
    pub(crate) fn tell_backup(&self) {
        let (back, failed) = { let b = self.backups(); (b.back.clone(), b.failed.clone()) };
        let en = self.engine();
        if let Some(b) = back {
            let of = Local.timestamp_millis_opt(b.made).earliest().map(|t| t.format("%Y-%m-%d %H:%M").to_string()).unwrap_or_default();
            let _ = if b.damaged { en.log(now(), "warn", None, &format!("The data file was damaged. The copy of {of} took its place.")) } else { en.log(now(), "status", None, &format!("The copy of {of} was brought back")) };
        }
        if let Some(why) = failed {
            let _ = en.log(now(), "warn", None, &why);
        }
    }

    /// True if this start brought a copy back, or should have: then the window is shown.
    pub fn restored(&self) -> bool {
        let b = self.backups();
        b.back.is_some() || b.failed.is_some()
    }

    fn back_up(&self, why: &'static str) -> Res<()> {
        // Not under the lock of the engine: counting goes on, because a copy only reads.
        self.backups().tried = Some(Instant::now());
        let r = copy(&self.dir, why);
        let news = {
            let mut b = self.backups();
            let was = b.problem.take();
            match &r {
                Ok(p) => b.last = Some(made(p)),
                Err(x) => b.problem = Some(x.clone()),
            }
            b.problem.clone().filter(|p| was.as_ref() != Some(p))
        };
        if let Some(x) = news {
            crate::trace::note("backup", &x);
            let _ = self.engine().log(now(), "warn", None, &x);
        }
        r.map(|_| ())
    }

    /// Once a day, as soon as there is something to lose.
    pub(crate) fn back_up_daily(&self) {
        {
            let b = self.backups();
            if b.last.is_some_and(|t| (0..DAY).contains(&(now() - t))) || b.tried.is_some_and(|t| t.elapsed() < AGAIN) {
                return;
            }
        }
        let some = self.engine().led.db.query_row("SELECT EXISTS(SELECT 1 FROM spools) OR EXISTS(SELECT 1 FROM printers)", [], |r| r.get::<_, bool>(0));
        // A damaged file answers with an error, and then the copy tells what is wrong.
        if some.unwrap_or(true) {
            let _ = self.back_up("day");
        }
    }

    pub(crate) fn backup_view(&self) -> Value {
        let b = self.backups();
        json!({"last": b.last, "problem": b.problem, "failed": b.failed, "back": b.back.as_ref().map(|x| json!({"made": x.made, "damaged": x.damaged}))})
    }

    pub(crate) fn backup_call(&self, name: &str, a: &Value) -> Res<Value> {
        let to = folder(&self.dir);
        match name {
            "backup_list" => {
                let mut all: Vec<_> = std::fs::read_dir(&to).into_iter().flatten().flatten().map(|f| f.path()).filter(|p| p.extension().is_some_and(|x| x == "db")).map(|p| {
                    let name = p.file_name().unwrap_or_default().to_string_lossy().into_owned();
                    let mut v = look(&p).unwrap_or_else(|why| json!({"problem": why}));
                    v["why"] = json!(read_name(&name).map(|n| n.1));
                    v["made"] = json!(made(&p));
                    v["size"] = json!(p.metadata().map_or(0, |m| m.len()));
                    v["file"] = json!(name);
                    v
                }).collect();
                all.sort_by_key(|v| std::cmp::Reverse(v["made"].as_i64()));
                Ok(json!(all))
            }
            "backup_now" => self.back_up("asked").map(|()| Value::Null),
            "backup_folder" => {
                std::fs::create_dir_all(&to).map_err(e)?;
                Ok(json!(to))
            }
            "backup_seen" => {
                let mut b = self.backups();
                (b.back, b.failed) = (None, None);
                Ok(Value::Null)
            }
            // The app has to start again after this: until then it works with the data as it is.
            "backup_restore" => {
                let file = a["file"].as_str().unwrap_or("");
                // A name only, never a path to somewhere else.
                if Path::new(file).file_name().is_none_or(|n| n != file) || !to.join(file).is_file() {
                    return Err("This copy is no longer there.".into());
                }
                look(&to.join(file))?;
                {
                    let en = self.engine();
                    if en.sends.values().any(|s| s.problem.is_none()) {
                        return Err("A file is on its way to a printer. Bring the copy back when it has arrived.".into());
                    }
                }
                std::fs::write(self.dir.join(WISH), file).map_err(e)?;
                Ok(Value::Null)
            }
            _ => Err(format!("unknown command {name}")),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_its_own_names_are_known() {
        assert_eq!(read_name("buddy-2026-12-31-211500-day.db").unwrap().1, "day");
        assert_eq!(read_name("buddy-2026-12-31-211500-version-2.db").unwrap().1, "version");
        for other in ["buddy.db", "buddy-2026-12-31-211500-mine.db", "my copy.db", "buddy-2026-13-31-211500-day.db", "buddy-2026-12-31-211500-day.part", "buddy-ä026-12-31-21150ö-day.db"] {
            assert_eq!(read_name(other), None, "{other}");
        }
        assert!(number("0.2.37") > number("0.2.9") && number("0.3.0") > number("0.2.37"));
    }

    fn start(dir: &Path) -> std::sync::Arc<App> {
        App::start_in_folder(dir, crate::app::Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap()
    }
    fn spool(app: &std::sync::Arc<App>, name: &str) {
        app.call("add_spool", &json!({"name": name, "material": "PLA", "color": "#ffffff", "net": 1000.0})).unwrap();
    }
    fn names(app: &std::sync::Arc<App>) -> Vec<String> {
        let mut n: Vec<_> = app.call("snapshot", &Value::Null).unwrap()["spools"].as_array().unwrap().iter().map(|s| s["name"].as_str().unwrap().to_string()).collect();
        n.sort();
        n
    }
    fn kinds(dir: &Path) -> Vec<&'static str> {
        own(dir).iter().map(|c| c.1).collect()
    }

    #[test]
    fn a_day_a_version_and_a_way_back() {
        let d = tempfile::tempdir().unwrap();
        let app = start(d.path());
        app.back_up_daily();
        assert!(own(d.path()).is_empty(), "nothing to lose yet");
        spool(&app, "White");
        app.back_up_daily();
        app.back_up_daily();
        assert_eq!(kinds(d.path()), ["day"], "one a day");
        spool(&app, "Red");
        let all = app.call("backup_list", &Value::Null).unwrap();
        assert_eq!((&all[0]["spools"], &all[0]["version"], &all[0]["why"]), (&json!(1), &json!(VERSION), &json!("day")));
        for bad in ["../buddy.db", "", "..", "none.db"] {
            assert!(app.call("backup_restore", &json!({"file": bad})).is_err(), "{bad}");
        }
        std::fs::write(folder(d.path()).join("mine.db"), "no database").unwrap();
        assert!(app.call("backup_restore", &json!({"file": "mine.db"})).unwrap_err().contains("not a copy"));
        app.call("backup_restore", &json!({"file": all[0]["file"]})).unwrap();
        assert_eq!(names(&app), ["Red", "White"], "nothing changes before the next start");
        app.stop();
        drop(app);
        let app = start(d.path());
        assert!(app.restored());
        assert_eq!(names(&app), ["White"]);
        assert_eq!(app.call("snapshot", &Value::Null).unwrap()["backup"]["back"], json!({"made": all[0]["made"], "damaged": false}));
        assert_eq!(kinds(d.path()).iter().filter(|k| **k == "restore").count(), 1, "what was there is a copy now");
        // And back again.
        let last = own(d.path()).into_iter().find(|c| c.1 == "restore").unwrap().2;
        app.call("backup_restore", &json!({"file": last.file_name().unwrap().to_str()})).unwrap();
        app.stop();
        drop(app);
        let app = start(d.path());
        assert_eq!(names(&app), ["Red", "White"]);
        // Another version wrote the data last.
        app.engine().led.set("version", "0.2.1").unwrap();
        app.stop();
        drop(app);
        let app = start(d.path());
        assert!(!app.restored());
        let v = own(d.path()).into_iter().find(|c| c.1 == "version").unwrap().2;
        assert_eq!(look(&v).unwrap()["version"], "0.2.1");
        assert_eq!(app.engine().led.setting("version").as_deref(), Some(VERSION));
        app.stop();
        drop(app);
        // A start of the same version makes none.
        let n = own(d.path()).len();
        start(d.path()).stop();
        assert_eq!(own(d.path()).len(), n);
    }

    #[test]
    fn damaged_data_gives_way_to_the_newest_good_copy() {
        let d = tempfile::tempdir().unwrap();
        let app = start(d.path());
        spool(&app, "White");
        app.call("backup_now", &Value::Null).unwrap();
        app.stop();
        drop(app);
        std::fs::write(folder(d.path()).join("buddy-2099-01-01-000000-day.db"), "broken too").unwrap();
        std::fs::write(d.path().join(DATA), vec![7; 9000]).unwrap();
        let app = start(d.path());
        assert!(app.restored());
        assert_eq!(names(&app), ["White"]);
        assert_eq!(app.call("snapshot", &Value::Null).unwrap()["backup"]["back"]["damaged"], true);
        assert!(std::fs::read_dir(d.path()).unwrap().flatten().any(|f| f.file_name().to_string_lossy().starts_with("buddy-damaged-")), "the damaged file is kept");
        app.stop();
        drop(app);
        // Without any copy the app says what is wrong, and touches nothing.
        std::fs::remove_dir_all(folder(d.path())).unwrap();
        std::fs::write(d.path().join(DATA), vec![7; 9000]).unwrap();
        assert!(App::start_in_folder(d.path(), Default::default()).is_err());
        assert_eq!(std::fs::read(d.path().join(DATA)).unwrap(), vec![7; 9000]);
    }

    #[test]
    fn only_the_newest_are_kept_and_the_users_own_stay() {
        let d = tempfile::tempdir().unwrap();
        let app = start(d.path());
        spool(&app, "White");
        std::fs::create_dir_all(folder(d.path())).unwrap();
        for n in 10..28 {
            std::fs::write(folder(d.path()).join(format!("buddy-2026-01-{n}-120000-day.db")), "old").unwrap();
        }
        std::fs::write(folder(d.path()).join("before the move.db"), "mine").unwrap();
        app.back_up_daily();
        let all = own(d.path());
        assert_eq!(all.len(), 10);
        assert!(look(&all[0].2).is_ok());
        assert!(folder(d.path()).join("before the move.db").is_file());
        app.stop();
    }
}
