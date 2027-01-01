//! The technical log: what went wrong inside the app, for whoever has to find the reason. It lies beside the
//! daily logs, on this computer only, and stays small. `report.rs` makes a file of it that can be given away.
use chrono::Local;
use std::fs::{self, OpenOptions};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, Once, TryLockError};

const FILE: &str = "technical.log";
const OLD: &str = "technical.old.log";
/// It is there while the app runs. If it is there at the start, the last run did not end properly.
const RUNS: &str = "running";
/// A full file becomes the old one, so there are never more than two.
const MOST: u64 = 1_000_000;

struct Log {
    dir: PathBuf,
    /// The last line, and how often it came again.
    last: String,
    times: u32,
}
static LOG: Mutex<Option<Log>> = Mutex::new(None);

impl Log {
    fn write(&self, text: &str) {
        let file = self.dir.join(FILE);
        if fs::metadata(&file).is_ok_and(|m| m.len() > MOST) {
            let _ = fs::rename(&file, self.dir.join(OLD));
        }
        // A full disk must not stop the app.
        let _ = OpenOptions::new().create(true).append(true).open(&file).and_then(|mut f| f.write_all(format!("{}  {text}\r\n", Local::now().format("%Y-%m-%d %H:%M:%S")).as_bytes()));
    }
}

/// Begins the log in this folder. From then on, crashes of any thread are noted too.
pub fn open(dir: &Path) {
    let _ = fs::create_dir_all(dir);
    let broken = dir.join(RUNS).exists();
    let _ = fs::write(dir.join(RUNS), "");
    *LOG.lock().unwrap_or_else(|p| p.into_inner()) = Some(Log { dir: dir.into(), last: String::new(), times: 0 });
    static HOOK: Once = Once::new();
    HOOK.call_once(|| {
        let before = std::panic::take_hook();
        std::panic::set_hook(Box::new(move |p| {
            let what = p.payload().downcast_ref::<&str>().map(|s| s.to_string()).or_else(|| p.payload().downcast_ref::<String>().cloned()).unwrap_or_default();
            note("crash", &format!("{what} at {}", p.location().map(|l| l.to_string()).unwrap_or_default()));
            before(p);
        }));
    });
    note("start", &format!("version {}", env!("CARGO_PKG_VERSION")));
    if broken {
        note("start", "The last run did not end properly: a crash, or the computer was switched off.");
    }
}

/// The app ends as it should.
pub fn close() {
    note("end", "closed");
    if let Some(l) = &*LOG.lock().unwrap_or_else(|p| p.into_inner()) {
        let _ = fs::remove_file(l.dir.join(RUNS));
    }
}

/// One thing that happened. The same thing again and again takes one line.
pub fn note(area: &str, text: &str) {
    // A crash while a line is being written must not wait for itself.
    let mut log = match LOG.try_lock() {
        Ok(l) => l,
        Err(TryLockError::Poisoned(p)) => p.into_inner(),
        Err(TryLockError::WouldBlock) if area == "crash" => return,
        Err(TryLockError::WouldBlock) => LOG.lock().unwrap_or_else(|p| p.into_inner()),
    };
    let Some(l) = log.as_mut() else { return };
    let text: String = text.chars().take(8000).collect();
    let line = format!("{area:<8} {}", text.lines().map(|x| x.replace(char::is_control, " ")).collect::<Vec<_>>().join("\r\n                              "));
    if line == l.last {
        l.times += 1;
        return;
    }
    if l.times > 0 {
        l.write(&format!("{:<8} the line above came {} more times", "", l.times));
    }
    l.write(&line);
    (l.last, l.times) = (line, 0);
}

/// The newest part of the log, up to `most` bytes, from the beginning of a line.
pub fn read(dir: &Path, most: usize) -> String {
    let get = |n: &str| fs::read(dir.join(n)).map(|b| String::from_utf8_lossy(&b).into_owned()).unwrap_or_default();
    let all = get(OLD) + &get(FILE);
    let Some(mut from) = all.len().checked_sub(most) else { return all };
    while !all.is_char_boundary(from) {
        from += 1;
    }
    all[from..].split_once('\n').map(|x| x.1.to_string()).unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use super::*;

    /// One test for all, because there is one log for the whole program.
    #[test]
    fn it_notes_what_went_wrong_and_stays_small() {
        let d = tempfile::tempdir().unwrap();
        open(d.path());
        (0..3).for_each(|_| note("call", "the same"));
        note("slicer", "two\nlines\u{7}");
        let _ = std::thread::spawn(|| panic!("a test {}", 1 + 1)).join();
        let all = read(d.path(), 1_000_000);
        for want in ["start    version", "call     the same", "came 2 more times", "slicer   two", "lines ", "crash    a test 2 at ", "trace.rs"] {
            assert!(all.contains(want), "{want}: {all}");
        }
        assert_eq!(all.matches("the same").count(), 1);
        assert!(!all.contains("did not end properly"));
        // As after a crash, and after a proper end.
        open(d.path());
        assert!(read(d.path(), 300).contains("did not end properly"));
        close();
        open(d.path());
        assert!(!read(d.path(), 80).contains("did not end properly"));
        for n in 0..400 {
            note("call", &format!("{n} {}", "long ".repeat(1500)));
        }
        let size = |n: &str| fs::metadata(d.path().join(n)).unwrap().len();
        assert!(size(FILE) < MOST + 10_000 && size(OLD) < MOST + 10_000);
        assert!(read(d.path(), 1000).len() <= 1000);
        close();
        *LOG.lock().unwrap() = None;
    }
}
