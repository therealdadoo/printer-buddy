//! Updates of the app, with a made-up source of new versions.
use buddy_core::app::{App, Ports};
use buddy_core::updates::{Release, Source};
use serde_json::{json, Value};
use std::sync::{Arc, Mutex};
use std::time::Duration;

#[derive(Default)]
struct Shop { new: Option<Release>, fail: &'static str, log: Vec<String> }
struct Fake(Arc<Mutex<Shop>>, Arc<App>);

impl Source for Fake {
    fn look(&self) -> Result<Option<Release>, String> {
        let mut s = self.0.lock().unwrap();
        s.log.push("look".into());
        if s.fail == "look" { Err("no internet".into()) } else { Ok(s.new.clone()) }
    }
    fn load(&self, heard: &dyn Fn(f64)) -> Result<(), String> {
        heard(0.4);
        std::thread::sleep(Duration::from_millis(300));
        let mut s = self.0.lock().unwrap();
        s.log.push("load".into());
        if s.fail == "load" { Err("wrong signature".into()) } else { Ok(()) }
    }
    fn install(&self) -> Result<(), String> {
        let fail = self.0.lock().unwrap().fail;
        self.0.lock().unwrap().log.push("install".into());
        if fail == "early" { return Err("no room".into()); }
        // Like the real one: the counting part ends first.
        self.1.stop();
        if fail == "late" { Err("blocked".into()) } else { Ok(()) }
    }
    fn restart(&self) { self.0.lock().unwrap().log.push("restart".into()); }
}

fn wait(app: &Arc<App>, what: &str, f: impl Fn(&Value) -> bool) -> Value {
    for _ in 0..100 {
        let u = app.call("snapshot", &Value::Null).unwrap()["update"].clone();
        if f(&u) { return u; }
        std::thread::sleep(Duration::from_millis(50));
    }
    panic!("{what}: {}", app.call("snapshot", &Value::Null).unwrap()["update"]);
}

fn start(dir: &std::path::Path) -> (Arc<App>, bool, Arc<Mutex<Vec<String>>>) {
    let app = App::start_in_folder(dir, Ports { mqtt: 1, http: 1, camera: 1, discovery: 1 }).unwrap();
    let said: Arc<Mutex<Vec<String>>> = Default::default();
    let s = said.clone();
    let _ = app.tell.set(Box::new(move |t| s.lock().unwrap().push(t.into())));
    let shown = app.after_update();
    (app, shown, said)
}

const SOON: Duration = Duration::from_millis(50);
fn shop(version: &str, fail: &'static str) -> Arc<Mutex<Shop>> {
    Arc::new(Mutex::new(Shop { new: Some(Release { version: version.into(), notes: "- better".into() }), fail, log: vec![] }))
}

#[test]
fn a_new_version_is_told_once_and_installed_when_asked() {
    let d = tempfile::tempdir().unwrap();
    let (app, shown, said) = start(d.path());
    assert!(!shown);
    let v = wait(&app, "no source", |_| true);
    assert_eq!((&v["there"], &v["new"], &v["step"]), (&json!(false), &Value::Null, &json!("")));
    assert!(app.call("update_look", &Value::Null).is_err(), "nothing is contacted without an address");
    let s = shop("99.0.0", "");
    app.follow_updates(Box::new(Fake(s.clone(), app.clone())), SOON);
    let v = wait(&app, "found by itself", |u| u["new"]["version"] == "99.0.0");
    assert_eq!((&v["new"]["notes"], &v["there"]), (&json!("- better"), &json!(true)));
    std::thread::sleep(SOON);
    assert_eq!(*said.lock().unwrap(), ["Printer Buddy 99.0.0 is out. Open the app to see what is new."]);
    assert_eq!(s.lock().unwrap().log, ["look"], "nothing is loaded without being asked");
    app.call("update_skip", &json!({"version": "99.0.0"})).unwrap();
    wait(&app, "skipped", |u| u["new"]["skipped"] == true);
    app.call("update_install", &Value::Null).unwrap();
    wait(&app, "progress", |u| u["step"] == "loading" && u["part"] == 0.4);
    // A second click changes nothing.
    app.call("update_install", &Value::Null).unwrap();
    wait(&app, "installing", |u| u["step"] == "installing");
    std::thread::sleep(Duration::from_millis(500));
    assert_eq!(s.lock().unwrap().log, ["look", "load", "install"]);
    drop(app);

    // The next start is still the old version, so the installer did not do its work.
    let (app, shown, said) = start(d.path());
    assert!(shown);
    wait(&app, "told", |u| u["problem"].as_str().is_some_and(|p| p.starts_with("Version 99.0.0 was not installed.")) && u["from"].is_null());
    app.follow_updates(Box::new(Fake(shop("99.0.0", ""), app.clone())), SOON);
    wait(&app, "found again", |u| u["new"]["version"] == "99.0.0");
    std::thread::sleep(SOON * 2);
    assert!(said.lock().unwrap().is_empty(), "the same version is told once");
    app.stop();
}

#[test]
fn faults_leave_the_app_running() {
    let d = tempfile::tempdir().unwrap();
    let (app, _, _) = start(d.path());
    app.call("set", &json!({"key": "updates", "value": "off"})).unwrap();
    let s = shop("99.0.0", "look");
    app.follow_updates(Box::new(Fake(s.clone(), app.clone())), SOON);
    std::thread::sleep(SOON * 6);
    assert!(s.lock().unwrap().log.is_empty(), "switched off means that nobody is asked");
    app.call("update_look", &Value::Null).unwrap();
    wait(&app, "no internet", |u| u["problem"] == "no internet" && u["step"] == "");
    s.lock().unwrap().fail = "load";
    app.call("update_look", &Value::Null).unwrap();
    wait(&app, "found", |u| u["new"]["version"] == "99.0.0" && u["problem"].is_null());
    app.call("update_install", &Value::Null).unwrap();
    wait(&app, "signature", |u| u["problem"] == "wrong signature" && u["step"] == "");
    assert!(!s.lock().unwrap().log.contains(&"install".into()), "a file with a wrong signature is never started");
    s.lock().unwrap().fail = "early";
    app.call("update_install", &Value::Null).unwrap();
    wait(&app, "early", |u| u["problem"] == "no room" && u["step"] == "");
    s.lock().unwrap().fail = "late";
    app.call("update_install", &Value::Null).unwrap();
    for _ in 0..100 { if s.lock().unwrap().log.contains(&"restart".into()) { break } std::thread::sleep(SOON); }
    assert_eq!(s.lock().unwrap().log.last().unwrap(), "restart", "the counting part had ended, so the app begins again");
    drop(app);
    let (app, shown, _) = start(d.path());
    assert!(shown);
    wait(&app, "told", |u| u["problem"] == "blocked");
    app.stop();
}

#[test]
fn after_an_update_the_app_tells_so() {
    let d = tempfile::tempdir().unwrap();
    start(d.path()).0.stop();
    let db = rusqlite::Connection::open(d.path().join("buddy.db")).unwrap();
    db.execute("INSERT INTO settings VALUES('update from','0.0.9'),('update to','0.1.0')", []).unwrap();
    drop(db);
    let (app, shown, _) = start(d.path());
    assert!(shown);
    wait(&app, "from", |u| u["from"] == "0.0.9" && u["problem"].is_null());
    assert!(!app.call("update_notes", &Value::Null).unwrap().as_str().unwrap().is_empty());
    app.call("update_seen", &Value::Null).unwrap();
    wait(&app, "seen", |u| u["from"].is_null());
    app.stop();
    drop(app);
    let (app, shown, _) = start(d.path());
    assert!(!shown, "told once");
    app.stop();
}
