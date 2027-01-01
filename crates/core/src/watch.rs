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

/// On Linux, a watched folder can be ejected. Only what other computers or programs provide may change without a word.
#[cfg(target_os = "linux")]
fn stays(path: &str) -> bool {
    // NFS, SMB, CIFS, SMB2, FUSE (also sshfs and the network folders of the desktop), 9P (also the drives of Windows in WSL), Ceph, AFS.
    const AFAR: [u32; 8] = [0x6969, 0x517B, 0xFF53_4D42, 0xFE53_4D42, 0x6573_5546, 0x0102_1997, 0x00C3_6400, 0x5346_414F];
    let Ok(c) = std::ffi::CString::new(path) else { return false };
    let mut s: libc::statfs = unsafe { std::mem::zeroed() };
    unsafe { libc::statfs(c.as_ptr(), &mut s) == 0 && !AFAR.contains(&(s.f_type as u32)) }
}

#[cfg(not(any(windows, target_os = "linux")))]
fn stays(_: &str) -> bool {
    true
}
