#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]
//! The window around the core: tray icon, start with the computer, folder picker.

#[cfg(any(windows, target_os = "linux"))]
mod updates;

use buddy_core::app::{App, Ports};
use buddy_core::lang;
use serde_json::{json, Value};
use std::path::PathBuf;
use std::sync::{Arc, Mutex};
use tauri::menu::{CheckMenuItem, IsMenuItem, Menu, MenuItem, PredefinedMenuItem};
use tauri::tray::{MouseButton, MouseButtonState, TrayIconBuilder, TrayIconEvent};
use tauri::{AppHandle, Emitter, Manager, State, WebviewUrl, WebviewWindowBuilder, WindowEvent};
use tauri_plugin_autostart::ManagerExt;
use tauri_plugin_dialog::{DialogExt, MessageDialogKind};
use tauri_plugin_notification::NotificationExt;
use tauri_plugin_opener::OpenerExt;

type Core = Arc<App>;
/// Windows starts the app with this, so that it begins without a window.
const HIDDEN: &str = "--hidden";
/// The installer starts the app once more with this, to end the one that runs.
const QUIT: &str = "--quit";

#[tauri::command(async)]
fn call(app: AppHandle, core: State<Core>, name: String, args: Value) -> Result<Value, String> {
    let done = core.call(&name, &args)?;
    if name == "set" && args["key"] == "language" {
        renew(&app);
    }
    Ok(done)
}

/// `text` in the language that the user chose in the window.
fn said(app: &AppHandle, text: &str) -> String {
    let language = app.try_state::<Core>().and_then(|c| c.call("language", &Value::Null).ok());
    lang::say(language.as_ref().and_then(Value::as_str).unwrap_or("en"), text)
}

/// The lines of the tray menu about the printers, to write new numbers into them.
#[derive(Default)]
struct Lines(Mutex<Vec<(i64, MenuItem<tauri::Wry>)>>);
/// What was chosen in the tray menu, until the window takes it.
#[derive(Default)]
struct Wanted(Mutex<Option<Value>>);

/// More printers than this are not listed: the menu must fit on the screen.
const MOST: usize = 8;

fn printers(app: &AppHandle) -> Vec<(i64, String)> {
    let Some(c) = app.try_state::<Core>() else { return vec![] };
    let language = c.call("language", &Value::Null).ok();
    let mut all = c.call("snapshot", &Value::Null).map(|s| lang::printers(language.as_ref().and_then(Value::as_str).unwrap_or("en"), &s)).unwrap_or_default();
    all.truncate(MOST);
    all
}

/// In a menu of Windows, "&" underlines the next letter.
fn plain(text: &str) -> String {
    text.replace('&', "&&")
}

fn menu(app: &AppHandle, printers: &[(i64, String)]) -> tauri::Result<Menu<tauri::Wry>> {
    let item = |id: &str, text: &str| MenuItem::with_id(app, id, said(app, text), true, None::<&str>);
    let line = || PredefinedMenuItem::separator(app);
    let lines = printers.iter().map(|(id, text)| Ok((*id, MenuItem::with_id(app, format!("printer {id}"), plain(text), true, None::<&str>)?))).collect::<tauri::Result<Vec<_>>>()?;
    let mut all: Vec<Box<dyn IsMenuItem<tauri::Wry>>> = vec![Box::new(item("open", "Open Printer Buddy")?), Box::new(line()?)];
    for (_, l) in &lines {
        all.push(Box::new(l.clone()));
    }
    if !lines.is_empty() {
        all.push(Box::new(line()?));
    }
    for page in ["Files", "Spools", "Maintenance"] {
        all.push(Box::new(item(&format!("page {page}"), page)?));
    }
    all.push(Box::new(line()?));
    all.push(Box::new(CheckMenuItem::with_id(app, "autostart", said(app, "Start with the computer"), true, app.autolaunch().is_enabled().unwrap_or(false), None::<&str>)?));
    all.push(Box::new(item("update", "Versions of this app")?));
    all.push(Box::new(item("report", "Report a problem")?));
    all.push(Box::new(line()?));
    all.push(Box::new(item("quit", "Quit")?));
    let m = Menu::with_items(app, &all.iter().map(|x| x.as_ref()).collect::<Vec<_>>())?;
    *app.state::<Lines>().0.lock().unwrap_or_else(|p| p.into_inner()) = lines;
    Ok(m)
}

/// Makes the tray menu again: in another language, or for other printers.
fn renew(app: &AppHandle) {
    if let (Some(tray), Ok(m)) = (app.tray_by_id("main"), menu(app, &printers(app))) {
        let _ = tray.set_menu(Some(m));
    }
}

/// Writes what the printers do now into the tray menu and its tooltip. An open menu stays open, because only the texts change.
fn tell_tray(app: &AppHandle) {
    let now = printers(app);
    let old = app.state::<Lines>().0.lock().unwrap_or_else(|p| p.into_inner()).clone();
    if old.iter().map(|x| x.0).eq(now.iter().map(|x| x.0)) {
        for ((_, item), (_, text)) in old.iter().zip(&now) {
            let _ = item.set_text(plain(text));
        }
    } else {
        renew(app);
    }
    if let Some(tray) = app.tray_by_id("main") {
        // Windows shows at most 127 characters.
        let text: String = std::iter::once("Printer Buddy").chain(now.iter().map(|x| x.1.as_str())).collect::<Vec<_>>().join("\n").chars().take(120).collect();
        let _ = tray.set_tooltip(Some(text));
    }
}

/// Opens the window for something that was chosen in the tray menu.
fn want(app: &AppHandle, what: Value) {
    *app.state::<Wanted>().0.lock().unwrap_or_else(|p| p.into_inner()) = Some(what);
    show(app);
    // A window that is only being made asks by itself.
    let _ = app.emit("wanted", ());
}

#[tauri::command(async)]
fn wanted(app: AppHandle) -> Option<Value> {
    app.state::<Wanted>().0.lock().unwrap_or_else(|p| p.into_inner()).take()
}

/// Shows a file of the user's folders in Explorer. The core refuses every other path.
#[tauri::command(async)]
fn reveal(app: AppHandle, core: State<Core>, path: &str) -> Result<(), String> {
    let place = core.call("file_place", &json!({"path": path}))?;
    app.opener().reveal_item_in_dir(place.as_str().unwrap_or_default()).map_err(|e| e.to_string())
}

/// The next camera picture as bytes, which is much lighter than text at many pictures a second.
#[tauri::command(async)]
fn film(core: State<Core>, printer: i64, seen: u64) -> Result<tauri::ipc::Response, String> {
    core.film(printer, seen).map(tauri::ipc::Response::new)
}

/// Shapes for the 3D view, as bytes for the same reason.
#[tauri::command(async)]
fn solid(core: State<Core>, name: &str, args: Value) -> Result<tauri::ipc::Response, String> {
    core.solid(name, &args).map(tauri::ipc::Response::new)
}

#[tauri::command(async)]
fn pick_folder(app: AppHandle) -> Option<String> {
    app.dialog().file().blocking_pick_folder().map(|p| p.to_string())
}

#[tauri::command(async)]
fn open_logs(app: AppHandle, core: State<Core>) -> Result<(), String> {
    let dir = core.call("log_folder", &Value::Null)?;
    app.opener().open_path(dir.as_str().unwrap_or_default(), None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn open_backups(app: AppHandle, core: State<Core>) -> Result<(), String> {
    let dir = core.call("backup_folder", &Value::Null)?;
    app.opener().open_path(dir.as_str().unwrap_or_default(), None::<&str>).map_err(|e| e.to_string())
}

/// Brings a copy of the data back: the core notes which one, and the next start puts it in place.
#[tauri::command(async)]
fn bring_back(app: AppHandle, core: State<Core>, file: &str) -> Result<(), String> {
    core.call("backup_restore", &json!({"file": file}))?;
    app.request_restart();
    Ok(())
}

/// Saves the text where the user wants it, and shows the file. None: the user changed their mind.
#[tauri::command(async)]
fn save_report(app: AppHandle, name: &str, text: &str) -> Result<Option<String>, String> {
    let Some(at) = app.dialog().file().set_file_name(name).add_filter("Text", &["txt"]).blocking_save_file() else { return Ok(None) };
    let at = at.into_path().map_err(|e| e.to_string())?;
    std::fs::write(&at, if cfg!(windows) { text.replace('\n', "\r\n") } else { text.into() }).map_err(|e| format!("The file could not be saved: {e}"))?;
    let _ = app.opener().reveal_item_in_dir(&at);
    Ok(Some(at.display().to_string()))
}

/// Opens one of the pages that the app knows. The window can not name any other.
#[tauri::command(async)]
fn visit(app: AppHandle, page: &str) -> Result<(), String> {
    // The project's own pages, which the core knows.
    if ["report", "feedback", "update"].contains(&page) {
        let to = app.state::<Core>().call(&format!("{page}_page"), &Value::Null)?;
        return app.opener().open_url(to.as_str().ok_or("The app does not know that page.")?, None::<&str>).map_err(|e| e.to_string());
    }
    let url = match page {
        "elegoo" => "https://wiki.elegoo.com/en/download-center/firmware/centauri-series",
        "notes" => "https://docs.opencentauri.cc/software/updates-cc2/",
        _ => return Err("The app does not know that page.".into()),
    };
    app.opener().open_url(url, None::<&str>).map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn autostart(app: AppHandle) -> Result<bool, String> {
    app.autolaunch().is_enabled().map_err(|e| e.to_string())
}

#[tauri::command(async)]
fn set_autostart(app: AppHandle, on: bool) -> Result<bool, String> {
    let a = app.autolaunch();
    if on { a.enable() } else { a.disable() }.map_err(|e| e.to_string())?;
    renew(&app);
    Ok(on)
}

#[tauri::command(async)]
fn hide(app: AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.close();
    }
}

#[tauri::command(async)]
fn quit(app: AppHandle) {
    app.exit(0);
}

/// Opens the window, or brings it forward. While it is closed, no browser part runs.
fn show(app: &AppHandle) {
    if let Some(w) = app.get_webview_window("main") {
        let _ = w.unminimize();
        let _ = w.show();
        let _ = w.set_focus();
        return;
    }
    let made = WebviewWindowBuilder::new(app, "main", WebviewUrl::default())
        .title("Printer Buddy")
        .inner_size(1280.0, 860.0)
        .min_inner_size(420.0, 420.0)
        .build();
    if let Err(e) = made {
        let needs = if cfg!(windows) { "Microsoft Edge WebView2, which is part of Windows 11" } else { "WebKitGTK 4.1, which your distribution calls libwebkit2gtk-4.1 or webkit2gtk4.1" };
        fail(app, &format!("The window could not be opened: {e}\n\nPrinter Buddy needs {needs}."));
    }
}

fn fail(app: &AppHandle, text: &str) {
    eprintln!("{text}");
    buddy_core::trace::note("app", text);
    app.dialog().message(text).title("Printer Buddy").kind(MessageDialogKind::Error).show(|_| {});
}

fn data_dir(app: &AppHandle) -> Result<PathBuf, String> {
    match std::env::var_os("PRINTER_BUDDY_DATA") {
        Some(d) => Ok(d.into()),
        None => app.path().app_local_data_dir().map_err(|e| e.to_string()),
    }
}

fn port(name: &str, usual: u16) -> u16 {
    std::env::var(name).ok().and_then(|v| v.parse().ok()).unwrap_or(usual)
}

fn main() {
    let built = tauri::Builder::default()
        // First, so that a second start only brings the first one forward.
        .plugin(tauri_plugin_single_instance::init(|app, args, _| if args.iter().any(|a| a == QUIT) { app.exit(0) } else { show(app) }))
        .plugin(tauri_plugin_autostart::init(tauri_plugin_autostart::MacosLauncher::LaunchAgent, Some(vec![HIDDEN])))
        .plugin(tauri_plugin_dialog::init())
        .plugin(tauri_plugin_opener::init())
        .plugin(tauri_plugin_notification::init())
        .invoke_handler(tauri::generate_handler![call, wanted, reveal, film, solid, pick_folder, open_logs, open_backups, bring_back, save_report, visit, autostart, set_autostart, hide, quit])
        .manage(Lines::default())
        .manage(Wanted::default())
        .setup(|app| {
            if std::env::args().any(|a| a == QUIT) {
                // Nothing else runs, so there is nothing to end.
                std::process::exit(0);
            }
            let h = app.handle().clone();
            let usual = Ports::default();
            let ports = Ports { mqtt: port("PRINTER_BUDDY_MQTT", usual.mqtt), http: port("PRINTER_BUDDY_HTTP", usual.http), camera: port("PRINTER_BUDDY_CAMERA", usual.camera), discovery: port("PRINTER_BUDDY_DISCOVERY", usual.discovery) };
            #[cfg(any(windows, target_os = "linux"))]
            app.handle().plugin(tauri_plugin_updater::Builder::new().build())?;
            let updated;
            let core = data_dir(&h).and_then(|d| App::start(&d, ports).map_err(|e| format!("{e}\n\nThe data folder is {}", d.display())));
            match core {
                Ok(c) => {
                    let h = h.clone();
                    let _ = c.tell.set(Box::new(move |text| {
                        let _ = h.notification().builder().title("Printer Buddy").body(text).show();
                    }));
                    updated = c.after_update() || c.restored();
                    // Only what came as a package on Linux can be exchanged for a newer one.
                    #[cfg(any(windows, target_os = "linux"))]
                    if let Some((address, key)) = buddy_core::updates::address().filter(|_| cfg!(windows) || tauri::utils::platform::bundle_type().is_some()) {
                        c.follow_updates(Box::new(updates::Page { app: app.handle().clone(), core: c.clone(), address, key, found: Default::default() }), std::time::Duration::from_secs(20));
                    }
                    app.manage::<Core>(c)
                }
                Err(e) => {
                    buddy_core::trace::note("app", &e);
                    app.dialog().message(format!("Printer Buddy could not start: {e}")).title("Printer Buddy").kind(MessageDialogKind::Error).show(move |_| h.exit(1));
                    return Ok(());
                }
            };
            let menu = menu(app.handle(), &printers(app.handle()))?;
            let mut tray = TrayIconBuilder::with_id("main").tooltip("Printer Buddy").menu(&menu).show_menu_on_left_click(false);
            // Drawn for each size, because a smaller copy of a pixel picture is blurred.
            let size = if cfg!(windows) { app.primary_monitor().ok().flatten().map_or(16.0, |m| m.scale_factor() * 16.0) } else { 24.0 };
            let small = [(17.0, tauri::include_image!("icons/tray-16.png")), (21.0, tauri::include_image!("icons/tray-20.png")), (25.0, tauri::include_image!("icons/tray-24.png"))];
            if let Some(i) = small.into_iter().find(|s| size < s.0).map(|s| s.1).or_else(|| app.default_window_icon().cloned()) {
                tray = tray.icon(i);
            }
            // Some desktops list such icons by this name.
            if cfg!(target_os = "linux") {
                tray = tray.title("Printer Buddy");
            }
            let tray = tray.on_menu_event(|app, e| match e.id().as_ref() {
                "open" => show(app),
                "quit" => app.exit(0),
                "update" | "report" => want(app, json!({"open": e.id().as_ref()})),
                "autostart" => {
                    let a = app.autolaunch();
                    let on = a.is_enabled().unwrap_or(false);
                    if let Err(e) = if on { a.disable() } else { a.enable() } {
                        buddy_core::trace::note("app", &format!("start with the computer: {e}"));
                    }
                    // The tick follows what the system really does.
                    renew(app);
                }
                id => match id.split_once(' ') {
                    Some(("page", page)) => want(app, json!({"screen": page})),
                    Some(("printer", p)) => want(app, json!({"screen": "Dashboard", "printer": p.parse::<i64>().ok()})),
                    _ => {}
                },
            })
            .on_tray_icon_event(|t, e| {
                match e {
                    TrayIconEvent::Click { button: MouseButton::Left, button_state: MouseButtonState::Up, .. } => show(t.app_handle()),
                    // Only now somebody looks. Beside the window's own work, which must not wait for it.
                    TrayIconEvent::Enter { .. } => {
                        let app = t.app_handle().clone();
                        std::thread::spawn(move || tell_tray(&app));
                    }
                    _ => {}
                }
            })
            .build(app);
            match tray {
                Ok(_) => {}
                // A desktop without a place for such icons. The app works without one, and a second start opens its window.
                Err(e) if !cfg!(windows) => buddy_core::trace::note("app", &format!("no tray icon: {e}")),
                Err(e) => return Err(e.into()),
            }
            // Only Windows tells when the mouse comes to the icon.
            if !cfg!(windows) {
                let app = app.handle().clone();
                std::thread::spawn(move || loop {
                    std::thread::sleep(std::time::Duration::from_secs(10));
                    tell_tray(&app);
                });
            }
            // After an update the window comes back, even if Windows had started the app without one.
            if updated || !std::env::args().any(|a| a == HIDDEN) {
                show(app.handle());
            }
            Ok(())
        })
        .on_window_event(|w, e| {
            let WindowEvent::CloseRequested { api, .. } = e else { return };
            let choice = w.app_handle().try_state::<Core>().and_then(|c| c.call("snapshot", &Value::Null).ok()).and_then(|s| s["settings"]["on_close"].as_str().map(String::from));
            match choice.as_deref() {
                Some("hide") => {}
                Some("quit") => w.app_handle().exit(0),
                // The first time, the window asks.
                _ => {
                    api.prevent_close();
                    let _ = w.emit("close-asked", ());
                }
            }
        })
        .build(tauri::generate_context!());
    match built {
        Ok(app) => app.run(|app, e| match e {
            // The last window closing does not end the app; Quit does.
            tauri::RunEvent::ExitRequested { code: None, api, .. } => api.prevent_exit(),
            tauri::RunEvent::Exit => {
                if let Some(c) = app.try_state::<Core>() {
                    c.stop();
                }
            }
            _ => {}
        }),
        Err(e) => eprintln!("Printer Buddy could not start: {e}"),
    }
}
