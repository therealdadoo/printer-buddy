//! The picture of a printer's camera, while someone looks at it.
//!
//! The Centauri Carbon 2 usually lets one program watch at a time, so the app connects only while the
//! window asks for pictures, and afterwards turns the camera off again unless someone else is watching.
use crate::app::App;
use crate::engine::Link;
use crate::ledger::Res;
use buddy_recorder::{protocol, session::Command};
use serde_json::json;
use std::sync::atomic::Ordering;
use std::sync::{Arc, Condvar, Mutex, MutexGuard};
use std::time::{Duration, Instant};

/// Nobody has asked for a picture for this long: they have gone.
const GONE: Duration = Duration::from_secs(3);
/// The printer needs a moment to notice that a program has stopped watching.
const SETTLE: Duration = Duration::from_secs(3);
/// Pause between attempts to connect.
const AGAIN: Duration = Duration::from_secs(1);

/// How long a question waits for the next picture.
const PATIENCE: Duration = Duration::from_millis(400);

pub struct View(Mutex<State>, Condvar);

struct State {
    asked: Instant,
    /// Counts the pictures, so that none is sent to the window twice.
    n: u64,
    jpeg: Vec<u8>,
    problem: Option<String>,
}

impl View {
    fn state(&self) -> MutexGuard<'_, State> {
        self.0.lock().unwrap_or_else(|p| p.into_inner())
    }
}

impl App {
    /// Waits a moment for a picture that is not number `seen`. Asking keeps the camera on for a few seconds.
    ///
    /// The answer is the number of the picture in 4 bytes, little endian, one byte that tells what follows
    /// (0 nothing new, 1 a JPEG, 2 the reason why there is no picture), and then that.
    pub fn film(self: &Arc<Self>, printer: i64, seen: u64) -> Res<Vec<u8>> {
        self.engine().printer(printer)?;
        let mut all = self.cameras.lock().unwrap_or_else(|p| p.into_inner());
        if self.closing.load(Ordering::Relaxed) {
            return Err("The app is closing.".into());
        }
        let v = all.entry(printer).or_insert_with(|| {
            let v = Arc::new(View(Mutex::new(State { asked: Instant::now(), n: 0, jpeg: Vec::new(), problem: None }), Condvar::new()));
            let (app, view) = (self.clone(), v.clone());
            self.run(move || app.watch(printer, &view));
            v
        }).clone();
        // Before the list is free again: the thread looks at this time when it wants to end.
        v.state().asked = Instant::now();
        drop(all);
        // A window that was opened again may have counted further than this view, so any other number will do.
        let old = |s: &mut State| s.n == seen || s.jpeg.is_empty();
        let (s, _) = v.1.wait_timeout_while(v.state(), PATIENCE, old).unwrap_or_else(|p| p.into_inner());
        let (kind, body) = match &s.problem {
            Some(why) => (2, why.as_bytes()),
            None if s.n == seen || s.jpeg.is_empty() => (0, &[][..]),
            None => (1, &s.jpeg[..]),
        };
        let mut b = Vec::with_capacity(5 + body.len());
        b.extend((s.n as u32).to_le_bytes());
        b.push(kind);
        b.extend(body);
        Ok(b)
    }

    fn wanted(&self, v: &View) -> bool {
        !self.closing.load(Ordering::Relaxed) && v.state().asked.elapsed() < GONE
    }

    /// Waits, but not longer than someone looks. False when they have gone.
    fn pause(&self, v: &View, time: Duration) -> bool {
        let until = Instant::now() + time;
        while Instant::now() < until && self.wanted(v) {
            std::thread::sleep(Duration::from_millis(50));
        }
        self.wanted(v)
    }

    fn tell(&self, printer: i64, c: Command) {
        if let Some(ask) = self.asks().get(&printer) {
            let _ = ask.send(c);
        }
    }

    fn watch(self: Arc<Self>, printer: i64, v: &View) {
        loop {
            let seen = self.show(printer, v);
            self.release(printer, v, seen);
            let mut all = self.cameras.lock().unwrap_or_else(|p| p.into_inner());
            if !self.wanted(v) {
                all.remove(&printer);
                return;
            }
        }
    }

    /// Passes on pictures until nobody looks any more. True if there was one.
    fn show(&self, printer: i64, v: &View) -> bool {
        let (mut failures, mut seen) = (0, false);
        while self.wanted(v) {
            let Ok(p) = self.engine().printer(printer) else { break };
            self.tell(printer, Command::Camera(true));
            // The order goes another way than the picture and needs a head start.
            if !self.pause(v, Duration::from_millis(400)) {
                break;
            }
            let lens = self.engine().live.get(&printer).map(|l| l.lens.clone()).unwrap_or_default();
            let r = self.way(&p).camera(&lens, &mut |jpeg| {
                (failures, seen) = (0, true);
                let mut s = v.state();
                s.n += 1;
                s.jpeg = jpeg;
                s.problem = None;
                drop(s);
                v.1.notify_all();
                self.wanted(v)
            });
            let Err(why) = r else { break };
            failures += 1;
            // The answer to this tells who is watching. It is there by the next attempt.
            self.tell(printer, Command::Ask(protocol::GET_ATTRIBUTES, json!({})));
            if failures > 2 {
                let watching = self.engine().live.get(&printer).and_then(|l| l.watching);
                let mut s = v.state();
                s.jpeg.clear();
                s.problem = Some(match watching {
                    Some((now, most)) if most > 0 && now >= most => "Another program is showing this camera, and the printer has no room for one more. Close the camera view in ELEGOO Slicer or the phone app, and the picture appears here.".into(),
                    _ => format!("No picture comes from the camera. The app keeps trying. ({why})"),
                });
            }
            self.pause(v, AGAIN * failures.min(5));
        }
        seen
    }

    /// Turns the camera off, unless another program is watching or someone looks here again.
    fn release(&self, printer: i64, v: &View, seen: bool) {
        let watching = |app: &App| app.engine().live.get(&printer).filter(|l| l.link == Link::Connected).and_then(|l| l.watching);
        if self.closing.load(Ordering::Relaxed) {
            // No time to ask. With room for only one, and a picture here, nobody else was watching.
            if seen && watching(self).is_some_and(|(_, most)| most == 1) {
                self.tell(printer, Command::Camera(false));
            }
            return;
        }
        let wait = |time: Duration, done: &dyn Fn() -> bool| {
            let until = Instant::now() + time;
            while Instant::now() < until && !done() && !self.closing.load(Ordering::Relaxed) && !self.wanted(v) {
                std::thread::sleep(Duration::from_millis(50));
            }
        };
        wait(SETTLE, &|| false);
        if let Some(l) = self.engine().live.get_mut(&printer) {
            l.watching = l.watching.map(|(_, most)| (-1, most));
        }
        self.tell(printer, Command::Ask(protocol::GET_ATTRIBUTES, json!({})));
        wait(Duration::from_secs(5), &|| watching(self).is_none_or(|w| w.0 >= 0));
        // While the list is locked, nobody can begin to look.
        let _all = self.cameras.lock().unwrap_or_else(|p| p.into_inner());
        let last = self.closing.load(Ordering::Relaxed) && seen && watching(self).is_some_and(|w| w.1 == 1);
        if !self.wanted(v) && (last || watching(self).is_some_and(|w| w.0 == 0)) {
            self.tell(printer, Command::Camera(false));
        }
    }

    /// Before the app ends: waits until the cameras are off.
    pub(crate) fn leave_cameras(&self) {
        let until = Instant::now() + Duration::from_secs(6);
        while Instant::now() < until && !self.cameras.lock().unwrap_or_else(|p| p.into_inner()).is_empty() {
            std::thread::sleep(Duration::from_millis(20));
        }
    }
}
