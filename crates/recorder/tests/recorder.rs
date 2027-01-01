//! Runs the finished program against a simulated printer.
mod sim;

use serde_json::json;
use sim::{gcode, Sim, SERIAL};
use std::io::{BufRead, BufReader, Write};
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::mpsc::{channel, Receiver};
use std::time::{Duration, Instant};

struct App {
    child: Child,
    stdin: ChildStdin,
    lines: Receiver<String>,
    seen: String,
    dir: tempfile::TempDir,
}

impl App {
    fn start(sim: &Sim) -> App {
        let dir = tempfile::tempdir().unwrap();
        let mut child = Command::new(env!("CARGO_BIN_EXE_buddy-recorder"))
            .args(["--ip", "127.0.0.1", "--out"])
            .arg(dir.path())
            .env(
                "BUDDY_TEST_PORTS",
                format!("{},{},{}", sim.mqtt, sim.http, sim.udp),
            )
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .spawn()
            .unwrap();
        let (tx, lines) = channel();
        let out = child.stdout.take().unwrap();
        std::thread::spawn(move || {
            BufReader::new(out)
                .lines()
                .map_while(Result::ok)
                .try_for_each(|l| tx.send(l))
        });
        App {
            stdin: child.stdin.take().unwrap(),
            child,
            lines,
            seen: String::new(),
            dir,
        }
    }

    fn wait(&mut self, text: &str) {
        let end = Instant::now() + Duration::from_secs(30);
        while let Ok(l) = self
            .lines
            .recv_timeout(end.saturating_duration_since(Instant::now()))
        {
            self.seen += &l;
            self.seen.push('\n');
            if l.contains(text) {
                return;
            }
        }
        panic!("never saw {text:?} in:\n{}", self.seen);
    }

    fn type_line(&mut self, s: &str) {
        writeln!(self.stdin, "{s}").unwrap();
    }

    /// Quits and returns (report, recording).
    fn finish(mut self) -> (String, String) {
        self.type_line("q");
        self.wait("Recording saved to");
        self.type_line("");
        assert!(self.child.wait().unwrap().success());
        let read = |end: &str| {
            let f = std::fs::read_dir(self.dir.path())
                .unwrap()
                .flatten()
                .find(|f| f.path().to_string_lossy().ends_with(end))
                .unwrap();
            std::fs::read_to_string(f.path()).unwrap()
        };
        (read(".report.txt"), read(".jsonl"))
    }
}

impl Drop for App {
    fn drop(&mut self) {
        let _ = self.child.kill();
        let _ = self.child.wait();
    }
}

fn files() -> std::collections::HashMap<String, String> {
    [("test cube.gcode".into(), gcode(30))].into()
}

const STEP: Duration = Duration::from_millis(15);

#[test]
fn a_print_with_a_runout_is_measured_and_only_reading_happens() {
    let sim = Sim::start("127.0.0.1", [0; 3], "123456", files());
    let mut app = App::start(&sim);
    app.wait("printer is idle");
    app.type_line("w 1200");
    app.wait("weigh-in saved");
    sim.print("job-1", "test cube.gcode", 30, Some(12), STEP);
    app.wait("read the sliced file: 3000 mm of filament in 30 layers");
    // 3000 mm of PLA is 8.95 g.
    app.type_line("w 1191,05 g");
    app.wait("weigh-in saved: 1191.05");
    app.type_line("n finished fine");
    app.wait("note saved");
    let (report, recording) = app.finish();
    for expected in [
        "Live filament counter sent during prints:  YES",
        "Extruder position sent during prints:      YES",
        "Runouts seen by the sensor while printing: 1",
        "printer alarm codes: [109]",
        "1. test cube.gcode",
        "Last layer 30 of 30; runouts: 1",
        "layer 12    counter 1200 mm",
        "Live filament counter         8.9 g  +0.0%",
        "finished fine",
        "Firmware: 02.01.01.13",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in\n{report}"
        );
    }
    assert!(!report.contains("2. "), "{report}");
    for private in [SERIAL, "AA:BB:CC", "10.1.2.3", "127.0.0.1", "Workshop"] {
        assert!(
            !recording.contains(private) && !report.contains(private),
            "{private} leaked"
        );
    }
    assert!(
        sim.methods()
            .iter()
            .all(|m| [1001, 1002, 1036, 1046].contains(m)),
        "{:?}",
        sim.methods()
    );
    assert_eq!(sim.clean_goodbyes(), 1);
}

#[test]
fn a_print_that_was_already_running_can_be_joined() {
    let sim = Sim::start("127.0.0.1", [0; 3], "123456", files());
    let layer = |n: u64| json!({"print_status": {"current_layer": n, "progress": n * 100 / 30, "filament_used": n as f64 * 100.0}, "gcode_move_inf": {"e": 5000.0 + n as f64 * 100.0}});
    sim.push(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"filename": "test cube.gcode", "uuid": "j", "total_layer": 30}}));
    sim.push(layer(10));
    let mut app = App::start(&sim);
    app.wait("joined a print that was already running: test cube.gcode");
    app.type_line("b 1200");
    app.wait("the spool weighed 1200 g before this print");
    for n in 11..=30 {
        sim.push(layer(n));
        std::thread::sleep(STEP);
    }
    sim.push(json!({"machine_status": {"sub_status": 2077}}));
    app.wait("print completed");
    // The printer cools down before it is idle and willing to send the file.
    std::thread::sleep(Duration::from_secs(3));
    sim.push(json!({"machine_status": {"status": 1, "sub_status": 0}}));
    app.wait("read the sliced file");
    app.type_line("w 1191.05");
    app.wait("weigh-in saved");
    let (report, _) = app.finish();
    for expected in [
        "1. Live filament counter, layers 11 to 30 (20 layer changes)",
        "live 5.7 g, sliced file 5.7 g  +0.0%",
        "Live filament counter         8.9 g  +0.0%",
        "G-code up to last layer       8.9 g  +0.0%",
        "Extruder position         no data",
    ] {
        assert!(
            report.contains(expected),
            "missing {expected:?} in\n{report}"
        );
    }
}

#[test]
fn a_lost_connection_during_a_print_is_reported_and_the_print_continues() {
    let sim = Sim::start("127.0.0.1", [0; 3], "123456", files());
    sim.refuse_next("too many clients");
    let mut app = App::start(&sim);
    app.wait("the printer has too many connections");
    app.wait("printer is idle");
    sim.push(json!({"machine_status": {"status": 2, "sub_status": 2075}, "print_status": {"filename": "test cube.gcode", "uuid": "j", "current_layer": 1, "filament_used": 50.0}}));
    app.wait("print started");
    sim.drop_connections();
    app.wait("not connected");
    sim.change_silently(json!({"print_status": {"current_layer": 20, "filament_used": 2000.0}}));
    app.wait("connected to the printer");
    std::thread::sleep(Duration::from_millis(500));
    sim.push(json!({"machine_status": {"sub_status": 2504}}));
    app.wait("print stopped");
    sim.push(json!({"machine_status": {"status": 1, "sub_status": 0}}));
    app.wait("read the sliced file");
    let (report, _) = app.finish();
    assert!(report.contains("Connection lost from"), "{report}");
    assert!(report.contains("Last layer 20;"), "{report}");
    // Layer 20 of 30 at 100 mm a layer: 1950 mm, or 5.8 g.
    assert!(
        report.contains("G-code up to last layer   5.8 g"),
        "{report}"
    );
    assert!(!report.contains("2. test"), "{report}");
    assert_eq!(sim.registrations(), 2);
}

#[test]
fn a_wrong_access_code_can_be_corrected() {
    let sim = Sim::start("127.0.0.1", [0; 3], "secret77", files());
    let mut app = App::start(&sim);
    app.type_line("wrong");
    app.wait("refused the access code");
    app.type_line("secret77");
    app.wait("connected to the printer");
    app.type_line("w heavy");
    app.wait("Type the weight in grams");
    let (report, recording) = app.finish();
    assert!(report.contains("NOT TESTED"), "{report}");
    assert!(!recording.contains("secret77"));
}
