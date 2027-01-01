//! New versions of this app: when to look for one, what to tell, and when it may be installed. Looking, loading
//! and installing are done by the window's side, which gives a `Source`; the tests give one of their own.
use crate::app::{now, App};
use crate::ledger::{Ms, Res};
use serde::Deserialize;
use serde_json::{json, Value};
use std::sync::atomic::Ordering;
use std::sync::mpsc::{channel, RecvTimeoutError, Sender};
use std::sync::{Arc, Mutex, MutexGuard, OnceLock};
use std::time::{Duration, Instant};

const VERSION: &str = env!("CARGO_PKG_VERSION");
/// How often to look, and how long to wait after a try that failed.
const DAY: Ms = 86_400_000;
const AGAIN: Duration = Duration::from_secs(3600);
const TURN: Duration = Duration::from_secs(60);
/// More of a text about a version is not shown.
const NOTES: usize = 6000;

/// Where the app is published. While `publish.json` is empty, the app looks nowhere.
#[derive(Deserialize)]
struct Home { repository: String, update_key: String }

fn home() -> &'static Home {
    static HOME: OnceLock<Home> = OnceLock::new();
    HOME.get_or_init(|| serde_json::from_str(include_str!("../../../publish.json")).expect("publish.json"))
}

/// "https://github.com/name/repository" and nothing else.
fn repository(text: &str) -> Option<String> {
    let page = text.trim_end_matches('/');
    let mut parts = page.strip_prefix("https://github.com/")?.split('/');
    let fine = |p: Option<&str>| p.is_some_and(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || "-_.".contains(c)));
    (fine(parts.next()) && fine(parts.next()) && parts.next().is_none()).then(|| page.into())
}

/// The project's page on GitHub, if it has one. Tests give a page.
pub(crate) fn page() -> Option<String> {
    repository(&std::env::var("PRINTER_BUDDY_PAGE").unwrap_or_else(|_| home().repository.clone()))
}

/// The address of the list that names the newest version, and the key that its file must be signed with.
pub fn address() -> Option<(String, String)> {
    let key = home().update_key.trim();
    repository(&home().repository).filter(|_| !key.is_empty()).map(|r| (format!("{r}/releases/latest/download/latest.json"), key.into()))
}

#[derive(Debug, Clone, PartialEq)]
pub struct Release { pub version: String, pub notes: String }

pub trait Source: Send + Sync {
    /// The newest version, if it is newer than this one.
    fn look(&self) -> Res<Option<Release>>;
    /// Loads the version that was found last and checks its signature. `heard` is told the part that is done.
    fn load(&self, heard: &dyn Fn(f64)) -> Res<()>;
    /// Starts the installer and ends the app. It only comes back if that failed.
    fn install(&self) -> Res<()>;
    /// Starts the app again, after its counting part has ended for an installer that then did not start.
    fn restart(&self);
}

#[derive(Debug, Clone, Copy, PartialEq, Default)]
enum Step { #[default] Rest, Looking, Loading, /// Loaded and checked.
    Loaded, Installing }

enum Ask { Look, Install }

#[derive(Default)]
struct State { step: Step, part: f64, new: Option<Release>, problem: Option<String>, /// The version before this one, if the app was just updated.
    from: Option<String> }

#[derive(Default)]
pub(crate) struct Updates { state: Mutex<State>, ask: Mutex<Option<Sender<Ask>>> }

impl Updates {
    fn state(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(|p| p.into_inner())
    }
}

/// What this version brought, from the list of changes that is part of the app.
fn notes_of(version: &str) -> String {
    include_str!("../../../CHANGELOG.md").split("\n## ").skip(1).find(|p| p.split_whitespace().next() == Some(version)).and_then(|p| p.split_once('\n')).map(|p| p.1.trim().into()).unwrap_or_default()
}

impl App {
    /// Sees at the start how the last update ended. True: the window is shown, because the user was in it.
    pub fn after_update(&self) -> bool {
        let en = self.engine();
        let take = |k: &str| en.led.setting(k).filter(|v| !v.is_empty()).inspect(|_| { let _ = en.led.set(k, ""); });
        let (from, to, why) = (take("update from"), take("update to"), take("update problem"));
        let Some(from) = from else { return false };
        let mut s = self.updates.state();
        if from == VERSION {
            s.problem = Some(why.unwrap_or_else(|| format!("Version {} was not installed. This is still version {VERSION}.", to.unwrap_or_default())));
        } else {
            let _ = en.log(now(), "status", None, &format!("Printer Buddy was updated from {from} to {VERSION}"));
            s.from = Some(from);
        }
        true
    }

    /// Looks for new versions from now on: `first` after the start, and then once a day.
    pub fn follow_updates(self: &Arc<Self>, source: Box<dyn Source>, first: Duration) {
        let (tx, rx) = channel();
        *self.updates.ask.lock().unwrap_or_else(|p| p.into_inner()) = Some(tx);
        let a = Arc::downgrade(self);
        // Not among the threads that `stop` waits for, because this one calls it.
        std::thread::spawn(move || {
            let (mut wait, mut tried) = (first, None::<Instant>);
            loop {
                let ask = rx.recv_timeout(wait);
                let Some(a) = a.upgrade().filter(|a| !a.closing.load(Ordering::Relaxed)) else { return };
                match ask {
                    Err(RecvTimeoutError::Disconnected) => return,
                    Ok(Ask::Look) => a.look_for_update(&*source, true),
                    Ok(Ask::Install) => a.install_update(&*source),
                    Err(RecvTimeoutError::Timeout) => {
                        wait = TURN;
                        let last = a.engine().led.setting("update checked").and_then(|x| x.parse::<Ms>().ok()).unwrap_or(0);
                        // At the start too: what was found before is not known any more.
                        let due = tried.is_none_or(|t| t.elapsed() > AGAIN && !(0..DAY).contains(&(now() - last)));
                        if due && a.engine().led.setting("updates").as_deref() != Some("off") && a.updates.state().step == Step::Rest {
                            tried = Some(Instant::now());
                            a.look_for_update(&*source, false);
                        }
                    }
                }
            }
        });
    }

    fn look_for_update(&self, source: &dyn Source, asked: bool) {
        self.updates.state().step = Step::Looking;
        let found = source.look();
        let mut s = self.updates.state();
        s.step = Step::Rest;
        match found {
            Err(why) => {
                crate::trace::note("update", &why);
                // Nobody waits for the answer when the app looks by itself.
                if asked {
                    s.problem = Some(why);
                }
            }
            Ok(new) => {
                s.problem = None;
                s.new = new.map(|r| Release { notes: r.notes.chars().take(NOTES).collect(), ..r });
                let version = s.new.as_ref().map(|r| r.version.clone());
                drop(s);
                let (told, skipped, quiet, language) = {
                    let en = self.engine();
                    let _ = en.led.set("update checked", &now().to_string());
                    let set = |k: &str| en.led.setting(k);
                    let r = (set("update told"), set("update skipped"), set("notify").as_deref() == Some("off"), set("language").unwrap_or_default());
                    if let Some(v) = version.as_ref().filter(|v| r.0.as_ref() != Some(v)) {
                        let _ = en.led.set("update told", v);
                        let _ = en.log(now(), "status", None, &format!("Printer Buddy {v} is out"));
                    }
                    r
                };
                if let (Some(v), Some(tell)) = (version.filter(|v| !asked && !quiet && Some(v) != told.as_ref() && Some(v) != skipped.as_ref()), self.tell.get()) {
                    tell(&crate::lang::say(&language, &format!("Printer Buddy {v} is out. Open the app to see what is new.")));
                }
            }
        }
    }

    /// Why the app must not end now.
    fn busy(&self) -> Option<&'static str> {
        let en = self.engine();
        if en.sends.values().any(|s| s.problem.is_none()) {
            return Some("A file is on its way to a printer. Install the update when it has arrived.");
        }
        (en.bench.now.is_some() || !en.bench.asked.is_empty()).then_some("The slicer is still working. Install the update when it is done.")
    }

    fn install_update(&self, source: &dyn Source) {
        let u = &self.updates;
        let fail = |step: Step, why: String| {
            crate::trace::note("update", &why);
            let mut s = u.state();
            (s.step, s.problem) = (step, Some(why));
        };
        let was = u.state().step;
        let Some(new) = u.state().new.clone() else { return };
        if let Some(why) = self.busy() {
            return fail(was, why.into());
        }
        if was != Step::Loaded {
            {
                let mut s = u.state();
                (s.step, s.part, s.problem) = (Step::Loading, 0.0, None);
            }
            if let Err(why) = source.load(&|part| u.state().part = part.clamp(0.0, 1.0)) {
                return fail(Step::Rest, why);
            }
        }
        // Something may have begun in the meantime.
        if let Some(why) = self.busy() {
            return fail(Step::Loaded, why.into());
        }
        {
            let mut s = u.state();
            (s.step, s.problem) = (Step::Installing, None);
        }
        let note = |k: &str, v: &str| { let _ = self.engine().led.set(k, v); };
        note("update to", &new.version);
        note("update from", VERSION);
        let Err(why) = source.install() else { return };
        if self.closing.load(Ordering::Relaxed) {
            note("update problem", &why);
            return source.restart();
        }
        note("update from", "");
        fail(Step::Rest, why);
    }

    /// For the window. `there`: this copy can look for new versions and install them.
    pub(crate) fn update_view(&self) -> Value {
        let there = self.updates.ask.lock().unwrap_or_else(|p| p.into_inner()).is_some();
        let (auto, skipped, checked) = {
            let en = self.engine();
            (en.led.setting("updates").as_deref() != Some("off"), en.led.setting("update skipped"), en.led.setting("update checked").and_then(|x| x.parse::<Ms>().ok()))
        };
        let s = self.updates.state();
        let step = match s.step { Step::Rest => "", Step::Looking => "looking", Step::Loading => "loading", Step::Loaded => "loaded", Step::Installing => "installing" };
        json!({"there": there, "page": page().is_some(), "auto": auto, "checked": checked, "step": step, "part": s.part, "problem": s.problem, "from": s.from,
            "new": s.new.as_ref().map(|r| json!({"version": r.version, "notes": r.notes, "skipped": skipped.as_ref() == Some(&r.version)}))})
    }

    pub(crate) fn update_call(&self, name: &str, a: &Value) -> Res<Value> {
        let ask = |what: Ask| {
            let tx = self.updates.ask.lock().unwrap_or_else(|p| p.into_inner());
            tx.as_ref().and_then(|tx| tx.send(what).ok()).ok_or("This copy of the app cannot look for new versions.")
        };
        // Two clicks are one wish.
        let idle = matches!(self.updates.state().step, Step::Rest | Step::Loaded);
        match name {
            "update_look" if idle => ask(Ask::Look)?,
            "update_install" if idle => ask(Ask::Install)?,
            "update_skip" => self.engine().led.set("update skipped", a["version"].as_str().unwrap_or(""))?,
            "update_seen" => {
                let mut s = self.updates.state();
                (s.from, s.problem) = (None, None);
            }
            "update_notes" => return Ok(json!(notes_of(VERSION))),
            "update_page" => return Ok(json!(page().map(|p| p + "/releases"))),
            _ => {}
        }
        Ok(Value::Null)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn only_a_repository_on_github_counts() {
        assert_eq!(repository("https://github.com/name/printer-buddy/").as_deref(), Some("https://github.com/name/printer-buddy"));
        for bad in ["", "http://github.com/a/b", "https://github.com/a", "https://github.com/a/", "https://github.com/a/b/c", "https://github.com.evil.example/a/b", "https://github.com/a/b?x", "https://example.com/a/b"] {
            assert_eq!(repository(bad), None, "{bad}");
        }
        // Both or none, so that no version is published that looks for updates and can not check them.
        let h = home();
        assert_eq!(h.repository.is_empty(), h.update_key.is_empty());
        assert_eq!(address().is_some(), !h.repository.is_empty());
    }

    #[test]
    fn this_version_tells_what_is_new() {
        assert!(!notes_of(VERSION).is_empty(), "CHANGELOG.md has no part for {VERSION}");
        assert_eq!(notes_of("0.0.1"), "");
    }
}
