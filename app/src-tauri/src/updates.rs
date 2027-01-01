//! Looks for new versions of the app on its page on GitHub, and starts their installer. Only a file that was
//! signed with the project's own key, for exactly the version that was announced, is ever started.
use buddy_core::app::App;
use buddy_core::trace;
use buddy_core::updates::{Release, Source};
use std::sync::{Arc, Mutex};
use std::time::Duration;
use tauri::async_runtime::block_on;
use tauri::AppHandle;
use tauri_plugin_updater::{Error, Update, UpdaterExt};

pub struct Page { pub app: AppHandle, pub core: Arc<App>, pub address: String, pub key: String, pub found: Mutex<Option<(Update, Option<Vec<u8>>)>> }

/// What the user reads. All of it goes to the technical log.
fn why(e: Error) -> String {
    trace::note("update", &format!("{e:?}"));
    match e {
        Error::Reqwest(_) | Error::Network(_) | Error::Io(_) => "The page with new versions could not be reached. Check the internet connection, or try again later.",
        Error::ReleaseNotFound | Error::Serialization(_) | Error::TargetNotFound(_) | Error::TargetsNotFound(_) => "The page of this app does not offer a version for this computer at the moment.",
        Error::Minisign(_) | Error::Base64(_) | Error::SignatureUtf8(_) | Error::SignedVersionMismatch { .. } | Error::MissingSignedVersion => "The file that was loaded is not signed by the makers of this app. It was not installed.",
        _ => "The update could not be installed. The technical log tells more.",
    }.into()
}

impl Source for Page {
    fn look(&self) -> Result<Option<Release>, String> {
        let (core, app) = (self.core.clone(), self.app.clone());
        let update = (|| {
            self.app.updater_builder().pubkey(&self.key).endpoints(vec![self.address.parse()?])?
                // Not for the whole of it: a slow connection may take its time for the file.
                .configure_client(|c| c.connect_timeout(Duration::from_secs(15)).read_timeout(Duration::from_secs(30)))
                // The installer ends the app at once, so the printers are told before.
                .on_before_exit(move || { core.stop(); app.cleanup_before_exit(); })
                .build()
        })().and_then(|u| block_on(u.check())).map_err(why)?;
        let r = update.as_ref().map(|u| Release { version: u.version.clone(), notes: u.body.clone().unwrap_or_default() });
        *self.found.lock().unwrap_or_else(|p| p.into_inner()) = update.map(|u| (u, None));
        Ok(r)
    }

    fn load(&self, heard: &dyn Fn(f64)) -> Result<(), String> {
        let mut found = self.found.lock().unwrap_or_else(|p| p.into_inner());
        let (update, file) = found.as_mut().ok_or("Look for new versions first.")?;
        let mut have = 0;
        *file = Some(block_on(update.download(|n, all| {
            have += n;
            heard(all.map_or(0.0, |all| have as f64 / all.max(1) as f64));
        }, || {})).map_err(why)?);
        Ok(())
    }

    fn install(&self) -> Result<(), String> {
        let found = self.found.lock().unwrap_or_else(|p| p.into_inner());
        let Some((update, Some(file))) = found.as_ref() else { return Err("Look for new versions first.".into()) };
        update.install(file).map_err(why)?;
        // On Windows the installer has ended the app by now. Here the new version is in place, and the app starts again.
        self.core.stop();
        self.app.restart()
    }

    fn restart(&self) {
        self.app.restart();
    }
}
