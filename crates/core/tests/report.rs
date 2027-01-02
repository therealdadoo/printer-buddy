//! The report for others: it tells what is needed, and nothing private. A test of its own, because there is one technical log.
#[allow(dead_code)]
#[path = "../../recorder/tests/sim/mod.rs"]
mod sim;

use buddy_core::app::{App, Ports};
use serde_json::json;

#[test]
fn a_report_tells_what_is_needed_and_nothing_private() {
    let s = sim::Sim::start("127.0.0.1", [0; 3], "k3yc0de", Default::default());
    let dir = tempfile::tempdir().unwrap();
    let (data, prints) = (dir.path().join("data"), dir.path().join("Quilling patterns"));
    std::fs::create_dir_all(&prints).unwrap();
    std::fs::write(prints.join("Orchid stand (large).gcode"), "; filament_density: 1.24\nM83\n;LAYER_CHANGE\nG1 X1 Y1 E1000\n").unwrap();
    let app = App::start_in_folder(&data, Ports { mqtt: s.mqtt, http: s.http, camera: s.camera, discovery: s.udp }).unwrap();
    let call = |n: &str, a: serde_json::Value| app.call(n, &a);
    call("add_folder", json!({"path": prints})).unwrap();
    call("add_spool", json!({"name": "Zinnia red", "material": "PLA", "color": "#aa0000", "left": "new"})).unwrap();
    let old = call("add_spool", json!({"name": "Heather mauve", "material": "PLA", "color": "#aa00aa", "left": "new"})).unwrap();
    call("edit_spool", json!({"spool": old, "name": "Mulberry", "material": "PLA", "color": "#aa00aa"})).unwrap();
    call("add_printer", json!({"name": "Greenhouse", "address": "127.0.0.1", "code": "k3yc0de"})).unwrap();
    // Two mistakes, one of them with a private name in it.
    call("slice", json!({"path": prints.join("No such thing.stl")})).unwrap_err();
    call("trace", json!({"text": "TypeError: x is null at Greenhouse, k3yc0de"})).unwrap();
    std::thread::sleep(std::time::Duration::from_millis(2500));
    // First a copy without a page, whatever publish.json says.
    std::env::set_var("PRINTER_BUDDY_PAGE", "");
    let r = call("report", json!({"view": {"language": "de", "agent": "Mozilla/5.0 Edg/140", "other": "never shown"}})).unwrap();
    let text = r["text"].as_str().unwrap();
    println!("{text}");
    for want in ["Version      ", "System       ", "GB of memory", "Language     de", "Edg/140", "[printer 1]", "Centauri Carbon 2", "== Slicers ==", "      2  spools", "== Technical log ==", "start    version", "call     slice: ", "window   TypeError: x is null at [printer 1], [code 1]", "== Log of the last"] {
        assert!(text.contains(want), "{want} is missing");
    }
    let serial: String = rusqlite::Connection::open(data.join("buddy.db")).unwrap().query_row("SELECT serial FROM printers", [], |r| r.get(0)).unwrap();
    assert!(serial.len() > 4);
    let small = text.to_lowercase();
    for never in ["greenhouse", "127.0.0.1", &serial.to_lowercase(), "k3yc0de", "quilling", "orchid", "zinnia", "heather", "mauve", "mulberry", "no such thing", "never shown", &dir.path().to_string_lossy().to_lowercase()] {
        assert!(!small.contains(never), "{never} is in it");
    }
    assert!(r["name"].as_str().unwrap().starts_with("printer-buddy-report-20") && r["page"].is_null());
    // Once the project has a page, the report leads there. The address tells nothing but the versions.
    std::env::set_var("PRINTER_BUDDY_PAGE", "https://github.com/example/printer-buddy");
    let page = call("report", json!({})).unwrap()["page"].as_str().unwrap().to_string();
    assert!(page.starts_with(concat!("https://github.com/example/printer-buddy/issues/new?template=problem.yml&version=", env!("CARGO_PKG_VERSION"), "&system=")) && !page.contains(' '), "{page}");
    assert!(data.join("logs/running").exists());
    app.stop();
    assert!(!data.join("logs/running").exists());
}
