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

/// Other systems are only used for development so far: a file that only its owner can read.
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
        pub fn get(&self, serial: &str) -> Option<String> {
            self.all().remove(serial)
        }
        pub fn set(&self, serial: &str, code: &str) -> Res<()> {
            let mut all = self.all();
            all.insert(serial.into(), code.into());
            self.save(&all)
        }
        pub fn forget(&self, serial: &str) {
            let mut all = self.all();
            all.remove(serial);
            let _ = self.save(&all);
        }
    }
}
pub use store::Secrets;
