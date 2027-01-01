//! Keeps access codes out of the database and the logs.
use crate::ledger::{e, Res};

#[cfg(windows)]
mod store {
    use super::*;
    /// Windows Credential Manager.
    pub struct Secrets;
    const SERVICE: &str = "Printer Buddy";
    impl Secrets {
        pub fn new(_: &std::path::Path) -> Self {
            Secrets
        }
        pub fn get(&self, serial: &str) -> Option<String> {
            keyring::Entry::new(SERVICE, serial).ok()?.get_password().ok()
        }
        pub fn set(&self, serial: &str, code: &str) -> Res<()> {
            keyring::Entry::new(SERVICE, serial).and_then(|x| x.set_password(code)).map_err(e)
        }
        pub fn forget(&self, serial: &str) {
            let _ = keyring::Entry::new(SERVICE, serial).and_then(|x| x.delete_credential());
        }
    }
}

/// The keyring of the desktop (GNOME Keyring, KWallet, KeePassXC and others). Where there is none, a file that only its
/// owner can read.
#[cfg(not(windows))]
mod store {
    use super::*;
    use std::collections::BTreeMap;
    use std::io::Write;
    use std::os::unix::fs::OpenOptionsExt;
    use std::path::{Path, PathBuf};

    pub struct Secrets(PathBuf);
    impl Secrets {
        pub fn new(dir: &Path) -> Self {
            Secrets(dir.join("codes.json"))
        }
        fn all(&self) -> BTreeMap<String, String> {
            std::fs::read(&self.0).ok().and_then(|b| serde_json::from_slice(&b).ok()).unwrap_or_default()
        }
        fn save(&self, all: &BTreeMap<String, String>) -> Res<()> {
            let mut f = std::fs::OpenOptions::new().create(true).write(true).truncate(true).mode(0o600).open(&self.0).map_err(e)?;
            f.write_all(&serde_json::to_vec(all).map_err(e)?).map_err(e)
        }
        fn drop(&self, serial: &str) -> Res<()> {
            let mut all = self.all();
            if all.remove(serial).is_some() { self.save(&all) } else { Ok(()) }
        }
        pub fn get(&self, serial: &str) -> Option<String> {
            self.all().remove(serial).or_else(|| ring::get(serial))
        }
        pub fn set(&self, serial: &str, code: &str) -> Res<()> {
            if ring::set(serial, code) {
                return self.drop(serial);
            }
            let mut all = self.all();
            all.insert(serial.into(), code.into());
            self.save(&all)
        }
        pub fn forget(&self, serial: &str) {
            let _ = self.drop(serial);
            ring::forget(serial);
        }
    }

    #[cfg(target_os = "linux")]
    mod ring {
        use std::{sync::mpsc::channel, thread, time::Duration};

        /// A locked keyring first asks the user for its password. Nothing here waits for that without an end.
        fn ask<T: Send + 'static>(serial: &str, what: impl FnOnce(keyring::Entry) -> keyring::Result<T> + Send + 'static) -> Option<T> {
            let (serial, (tx, rx)) = (serial.to_string(), channel());
            thread::spawn(move || {
                let _ = tx.send(keyring::Entry::new("Printer Buddy", &serial).and_then(what));
            });
            match rx.recv_timeout(Duration::from_secs(60)).ok()? {
                Ok(x) => Some(x),
                Err(keyring::Error::NoEntry) => None,
                // There is often none at all, for instance on a server.
                Err(why) => { crate::trace::note("keyring", &why.to_string()); None }
            }
        }
        pub fn get(serial: &str) -> Option<String> {
            ask(serial, |x| x.get_password())
        }
        pub fn set(serial: &str, code: &str) -> bool {
            let code = code.to_string();
            // Read again, because some take it and keep nothing.
            ask(serial, move |x| { x.set_password(&code)?; Ok(x.get_password()? == code) }) == Some(true)
        }
        pub fn forget(serial: &str) {
            ask(serial, |x| x.delete_credential());
        }
    }

    #[cfg(not(target_os = "linux"))]
    mod ring {
        pub fn get(_: &str) -> Option<String> { None }
        pub fn set(_: &str, _: &str) -> bool { false }
        pub fn forget(_: &str) {}
    }
}
pub use store::Secrets;

#[cfg(all(test, not(windows)))]
mod tests {
    /// With a keyring or without one, a code comes back, and is gone after it was forgotten.
    #[test]
    fn a_code_is_kept_and_forgotten() {
        let d = tempfile::tempdir().unwrap();
        let (s, name) = (super::Secrets::new(d.path()), format!("test {}", std::process::id()));
        assert_eq!(s.get(&name), None);
        s.set(&name, "first").unwrap();
        s.set(&name, "second").unwrap();
        assert_eq!(s.get(&name).as_deref(), Some("second"));
        if std::env::var_os("BUDDY_REAL_KEYRING").is_some() { assert!(!d.path().join("codes.json").exists()) }
        s.forget(&name);
        assert_eq!(s.get(&name), None);
    }
}
