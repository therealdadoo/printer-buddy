//! Tells when something changes in the print folders, so that a new file shows at once.
use crate::files::{is_print_file, Folder};
use notify::{event::AccessKind, Config, EventKind, RecommendedWatcher, RecursiveMode, Watcher};
use std::collections::HashMap;
use std::path::Path;
use std::sync::mpsc::Sender;

/// Windows reports changes for the folders here. The others have to be looked at again and again.
pub struct Watch {
    watcher: Option<RecommendedWatcher>,
    on: HashMap<i64, (String, bool)>,
}

impl Watch {
    /// `tell` gets a message for every change that can matter.
    pub fn new(tell: Sender<()>) -> Self {
        let on_event = move |r: notify::Result<notify::Event>| {
            let matters = match r {
                // Reading a file, as this app does, changes nothing.
                Ok(e) if matches!(e.kind, EventKind::Access(a) if !matches!(a, AccessKind::Close(notify::event::AccessMode::Write))) => false,
                // A name without a kind can be a folder.
                Ok(e) => e.need_rescan() || e.paths.is_empty() || e.paths.iter().any(|p| p.extension().is_none() || is_print_file(p) || p.is_dir()),
                Err(_) => true,
            };
            if matters {
                let _ = tell.send(());
            }
        };
        Watch { watcher: RecommendedWatcher::new(on_event, Config::default().with_follow_symlinks(false)).ok(), on: HashMap::new() }
    }

    /// Follows the folders that are there. True if every one of them is watched.
    pub fn follow(&mut self, folders: &[Folder]) -> bool {
        let Some(w) = &mut self.watcher else { return folders.is_empty() };
        let here = |f: &Folder| Path::new(&f.path).is_dir() && stays(&f.path);
        let gone: Vec<i64> = self.on.iter().filter(|(id, x)| !folders.iter().any(|f| f.id == **id && f.path == x.0 && f.deep == x.1 && here(f))).map(|(id, _)| *id).collect();
        for id in gone {
            if let Some((path, _)) = self.on.remove(&id) {
                let _ = w.unwatch(Path::new(&path));
            }
        }
        for f in folders {
            if !self.on.contains_key(&f.id) && here(f) && w.watch(Path::new(&f.path), if f.deep { RecursiveMode::Recursive } else { RecursiveMode::NonRecursive }).is_ok() {
                self.on.insert(f.id, (f.path.clone(), f.deep));
            }
        }
        folders.iter().all(|f| self.on.contains_key(&f.id))
    }
}

/// Watching keeps a folder open, and Windows would then refuse to eject a USB stick. Network drives do
/// not always report changes.
#[cfg(windows)]
fn stays(path: &str) -> bool {
    use windows_sys::Win32::Storage::FileSystem::GetDriveTypeW;
    const FIXED: u32 = 3;
    let mut c = path.chars();
    let (Some(letter), Some(':')) = (c.next().filter(char::is_ascii_alphabetic), c.next()) else { return false };
    let root: Vec<u16> = format!("{letter}:\\").encode_utf16().chain([0]).collect();
    unsafe { GetDriveTypeW(root.as_ptr()) == FIXED }
}

#[cfg(not(windows))]
fn stays(_: &str) -> bool {
    true
}
