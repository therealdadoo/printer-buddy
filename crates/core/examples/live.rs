//! Runs the app without its window against real printers or simulators, and prints what it sees.
//! `cargo run --example live -- <data folder> <seconds> <command json>...`
//! Addresses and access codes stay out of commands and code: copy `printers.example.json` to `printers.local.json`,
//! which git ignores, fill it in, and give that file in place of a command. Its printers are added first.
use buddy_core::app::{App, Ports};
use serde_json::{json, Value};
use std::time::Duration;

fn main() {
    let a: Vec<String> = std::env::args().skip(1).collect();
    let app = App::start(std::path::Path::new(&a[0]), Ports::default()).unwrap();
    for c in &a[2..] {
        if c.ends_with(".json") {
            let list: Vec<Value> = serde_json::from_slice(&std::fs::read(c).unwrap()).unwrap();
            for p in list {
                println!("{} -> {:?}", p["name"], app.call("add_printer", &p).map(|_| "added"));
            }
            continue;
        }
        if let Ok(ms) = c.parse() {
            std::thread::sleep(Duration::from_millis(ms));
            continue;
        }
        let v: Value = serde_json::from_str(c).unwrap();
        let mut v = v;
        if v[0] == "print!" {
            // The check gives the ticket that the start needs.
            let c = app.call("print_check", &v[1]).unwrap();
            println!("check: {c}");
            v[0] = json!("print");
            v[1]["ticket"] = c["ticket"].clone();
        }
        println!("{c}\n   -> {:?}", app.call(v[0].as_str().unwrap(), &v[1]).map(|v| v.to_string().chars().take(1500).collect::<String>()));
    }
    for _ in 0..a[1].parse::<u64>().unwrap() {
        std::thread::sleep(Duration::from_secs(1));
        let v = app.call("snapshot", &json!({})).unwrap();
        for p in v["printers"].as_array().unwrap() {
            println!("{} {} {} {} n{} b{} fans{} light{} fil{} job {}", p["name"], p["state"], p["note"], p["sending"], p["nozzle"], p["bed"], p["fans"], p["light"], p["filament"], p["job"]);
        }
    }
    app.stop();
}
