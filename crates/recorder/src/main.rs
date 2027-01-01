use buddy_recorder::discovery::{self, Printer};
use buddy_recorder::record::{now, Recorder};
use buddy_recorder::session::{self, Command, Config, Update};
use buddy_recorder::tracker::{Kind, Tracker};
use buddy_recorder::{gcode, http, protocol, report};
use serde_json::{json, Value};
use std::io::{self, BufRead, BufReader, Write};
use std::net::Ipv4Addr;
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::mpsc::{channel, Receiver, RecvTimeoutError, Sender};
use std::time::{Duration, Instant};

const HELP: &str = "\
Type a command and press Enter:
  w 1234     weigh-in: the spool weighs 1234 g, plastic reel included
  b 1234     the spool weighed 1234 g before the current print started
  s          you put a different spool on
  n text     add a note, for example: n paused by hand
  q          finish and show the report";

enum In {
    Net(Update),
    Line(String),
    NoMoreInput,
    Gcode(usize, Result<gcode::GcodeInfo, String>),
}

struct Ports {
    mqtt: u16,
    http: u16,
    discovery: u16,
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    let (tx, rx) = channel();
    let result = match args.first().map(String::as_str) {
        Some("--help" | "-h" | "/?") => {
            println!(
                "buddy-recorder                      find the printer and record\n\
                 buddy-recorder --ip 192.168.1.20    record from a known address\n\
                 buddy-recorder --out FOLDER         save recordings somewhere else\n\
                 buddy-recorder recording.jsonl      show the report of an earlier recording"
            );
            return ExitCode::SUCCESS;
        }
        // Dropping a recording on the program does this too.
        Some(f) if f.ends_with(".jsonl") => {
            read_keyboard(tx);
            save_report(Path::new(f))
        }
        _ => {
            read_keyboard(tx.clone());
            record(&args, tx, &rx)
        }
    };
    let code = match result {
        Ok(()) => ExitCode::SUCCESS,
        Err(e) => {
            println!("\nStopped because of a problem: {e}");
            ExitCode::FAILURE
        }
    };
    // Started by double-click, the window would close before anyone could read it.
    println!("\nPress Enter to close this window.");
    while !matches!(rx.recv(), Ok(In::Line(_) | In::NoMoreInput) | Err(_)) {}
    code
}

/// One thread owns the keyboard for the whole run, so that no typed line is lost between readers.
fn read_keyboard(tx: Sender<In>) {
    std::thread::spawn(move || {
        for line in io::stdin().lock().lines() {
            let Ok(line) = line else { break };
            if tx.send(In::Line(line)).is_err() {
                return;
            }
        }
        let _ = tx.send(In::NoMoreInput);
    });
}

fn option<'a>(args: &'a [String], name: &str) -> Option<&'a str> {
    args.iter()
        .position(|a| a == name)
        .and_then(|i| args.get(i + 1))
        .map(String::as_str)
}

fn ports() -> Ports {
    // Lets the tests use a simulated printer on free ports.
    let test = std::env::var("BUDDY_TEST_PORTS").unwrap_or_default();
    let p: Vec<u16> = test.split(',').filter_map(|s| s.parse().ok()).collect();
    match p[..] {
        [mqtt, http, discovery] => Ports {
            mqtt,
            http,
            discovery,
        },
        _ => Ports {
            mqtt: 1883,
            http: 80,
            discovery: discovery::PORT,
        },
    }
}

fn ask(rx: &Receiver<In>, question: &str) -> io::Result<String> {
    print!("{question} ");
    io::stdout().flush()?;
    loop {
        match rx.recv() {
            Ok(In::Line(l)) => return Ok(l.trim().to_string()),
            Ok(In::NoMoreInput) | Err(_) => return Err(io::Error::other("no answer was given")),
            _ => {}
        }
    }
}

fn choose_printer(rx: &Receiver<In>, given: Option<&str>, port: u16) -> io::Result<Printer> {
    let mut address = given.map(String::from);
    loop {
        let found = match &address {
            Some(a) => match a.parse::<Ipv4Addr>() {
                Ok(ip) => discovery::ask_one(ip, port, Duration::from_secs(4))
                    .into_iter()
                    .collect(),
                Err(_) => {
                    println!("\"{a}\" is not an address like 192.168.1.20.");
                    vec![]
                }
            },
            None => {
                println!("Looking for a Centauri Carbon 2 on your network...");
                discovery::search(Duration::from_secs(5))
            }
        };
        let printer = match found.len() {
            0 => {
                println!(
                    "\nNo printer answered. Please check:\n\
                     - The printer is on, and on the same network as this PC.\n\
                     - LAN Only mode is on: printer screen, Settings, Network.\n\
                     - Windows may have asked to allow this program on the network; choose Allow."
                );
                let a = ask(rx, "\nType the printer's IP address (shown on its network screen), or press Enter to search again:")?;
                address = (!a.is_empty()).then_some(a);
                continue;
            }
            1 => found.into_iter().next().unwrap(),
            _ => {
                for (i, p) in found.iter().enumerate() {
                    println!("  {}. {} ({}) at {}", i + 1, p.name, p.model, p.ip);
                }
                let n = ask(rx, "Which one? Type its number:")?
                    .parse::<usize>()
                    .unwrap_or(0);
                match n.checked_sub(1).and_then(|n| found.get(n)) {
                    Some(p) => p.clone(),
                    None => continue,
                }
            }
        };
        println!(
            "Found: {} ({}) at {}",
            printer.name, printer.model, printer.ip
        );
        if printer.lan_only {
            return Ok(printer);
        }
        ask(rx, "\nThe printer is not in LAN Only mode, so it will not share its data.\nTurn it on at the printer (Settings, Network), then press Enter:")?;
    }
}

fn record(args: &[String], tx: Sender<In>, rx: &Receiver<In>) -> io::Result<()> {
    println!(
        "3D Printer Buddy - Centauri Carbon 2 recorder {}",
        env!("CARGO_PKG_VERSION")
    );
    println!("This program only reads. It never controls the printer.\n");
    let ports = ports();
    let printer = choose_printer(rx, option(args, "--ip"), ports.discovery)?;
    let mut code = session::DEFAULT_CODE.to_string();
    if printer.needs_code {
        code = ask(rx, "Type the printer's access code (it is not saved):")?;
    }

    let (mut rec, path) = create_recording(match option(args, "--out") {
        Some(f) => vec![PathBuf::from(f)],
        None => usual_folders(),
    })?;
    for secret in [&printer.serial, &printer.ip, &printer.name] {
        // The default name is the model name, which is not private.
        if *secret != printer.model {
            rec.hide(secret);
        }
    }
    rec.write(
        now(),
        "session",
        json!({"recorder": env!("CARGO_PKG_VERSION"), "model": printer.model}),
    )?;
    keep_awake();
    println!("\nRecording to {}", path.display());
    println!("Leave this window open. The PC will stay awake while it runs.\n\n{HELP}\n");

    let mut app = App {
        rec,
        tracker: Tracker::default(),
        tx,
        printer,
        ports,
        code,
        net: None,
        downloads: 0,
        last_line: None,
        asked_about: None,
    };
    app.connect();
    app.run(rx)?;
    println!();
    save_report(&path)
}

/// Places to save recordings, best first.
fn usual_folders() -> Vec<PathBuf> {
    let beside_program = std::env::current_exe()
        .ok()
        .and_then(|p| p.parent().map(Path::to_path_buf));
    [
        dirs::document_dir(),
        beside_program,
        dirs::data_local_dir(),
        Some(std::env::temp_dir()),
    ]
    .into_iter()
    .flatten()
    .map(|d| d.join("3D Printer Buddy recordings"))
    .collect()
}

/// Windows can refuse new programs access to Documents (Controlled folder access), and reports that
/// as a missing file. Any folder that works will do.
fn create_recording(folders: Vec<PathBuf>) -> io::Result<(Recorder, PathBuf)> {
    let name = format!("cc2-{}.jsonl", now().format("%Y%m%d-%H%M%S"));
    let mut last = io::Error::other("no folder to save in");
    for folder in folders {
        let path = folder.join(&name);
        match std::fs::create_dir_all(&folder).and_then(|()| Recorder::create(&path)) {
            Ok(rec) => return Ok((rec, path)),
            Err(e) => {
                println!("Could not save in {}: {e}", folder.display());
                last = e;
            }
        }
    }
    Err(last)
}

struct App {
    rec: Recorder,
    tracker: Tracker,
    tx: Sender<In>,
    printer: Printer,
    ports: Ports,
    code: String,
    net: Option<(Sender<Command>, std::thread::JoinHandle<()>)>,
    downloads: usize,
    last_line: Option<Instant>,
    /// The file whose layer count was asked for.
    asked_about: Option<String>,
}

fn say(text: &str) {
    println!("{}  {text}", now().format("%H:%M:%S"));
}

impl App {
    fn connect(&mut self) {
        let (commands, command_rx) = channel();
        let (update_tx, updates) = std::sync::mpsc::sync_channel(buddy_recorder::session::WAITING);
        let cfg = Config {
            host: self.printer.ip.clone(),
            port: self.ports.mqtt,
            serial: self.printer.serial.clone(),
            code: self.code.clone(),
            retry: Duration::from_secs(5),
            number: None,
        };
        let tx = self.tx.clone();
        std::thread::spawn(move || {
            for u in updates {
                if tx.send(In::Net(u)).is_err() {
                    return;
                }
            }
        });
        let thread = std::thread::spawn(move || session::run(&cfg, &command_rx, &update_tx));
        self.net = Some((commands, thread));
    }

    fn request(&self, method: u32, params: Value) {
        if let Some((c, _)) = &self.net {
            let _ = c.send(Command::Ask(method, params));
        }
    }

    fn run(&mut self, rx: &Receiver<In>) -> io::Result<()> {
        let mut quitting: Option<Instant> = None;
        let mut asked_to_quit = false;
        loop {
            let message = match rx.recv_timeout(Duration::from_millis(500)) {
                Ok(m) => Some(m),
                Err(RecvTimeoutError::Timeout) => None,
                Err(RecvTimeoutError::Disconnected) => break,
            };
            match message {
                Some(In::Net(u)) => self.on_update(u, rx)?,
                Some(In::Gcode(job, r)) => self.on_gcode(job, r)?,
                Some(In::NoMoreInput) => {
                    quitting = quitting.or(Some(Instant::now()));
                }
                Some(In::Line(l)) if l.trim().eq_ignore_ascii_case("q") => {
                    if self.tracker.active_job().is_some() && !asked_to_quit {
                        asked_to_quit = true;
                        println!("A print is still running. Type q again to stop recording it.");
                    } else {
                        quitting = Some(Instant::now());
                        if self.downloads > 0 {
                            println!("Waiting up to a minute for the sliced file...");
                        }
                    }
                }
                Some(In::Line(l)) => {
                    asked_to_quit = false;
                    self.on_command(l.trim())?;
                }
                None => {}
            }
            if let Some(since) = quitting {
                if self.downloads == 0 || since.elapsed() > Duration::from_secs(60) {
                    break;
                }
            }
        }
        if let Some((commands, thread)) = self.net.take() {
            let _ = commands.send(Command::Stop);
            let _ = thread.join();
        }
        self.rec.write(now(), "closed", json!({}))
    }

    fn on_command(&mut self, line: &str) -> io::Result<()> {
        let (word, rest) = line.split_once(char::is_whitespace).unwrap_or((line, ""));
        let rest = rest.trim();
        match word.to_ascii_lowercase().as_str() {
            "" => {}
            "w" => match grams(rest) {
                Some(g) => {
                    self.rec.write(now(), "weigh", json!({"grams": g}))?;
                    say(&format!("weigh-in saved: {g} g"));
                    if self.tracker.active_job().is_some() {
                        println!("A print is running, so this weigh-in cannot be compared. Weigh again when it ends.\nIf this is what the spool weighed before the print started, type b instead of w.");
                    }
                }
                None => println!("Type the weight in grams, for example: w 1234.5"),
            },
            "b" => match (grams(rest), self.tracker.jobs.is_empty()) {
                (Some(_), true) => {
                    println!("No print has been seen yet. Use w for a weigh-in before a print.")
                }
                (Some(g), false) => {
                    self.rec
                        .write(now(), "note", json!({"text": format!("before {g}")}))?;
                    say(&format!("saved: the spool weighed {g} g before this print"));
                }
                (None, _) => println!("Type the weight in grams, for example: b 1234.5"),
            },
            "s" => {
                self.rec.write(now(), "swap", json!({}))?;
                say("spool change saved; weigh the new spool and type w with its weight");
            }
            "n" if !rest.is_empty() => {
                self.rec.write(now(), "note", json!({"text": rest}))?;
                say("note saved");
            }
            _ => println!("{HELP}"),
        }
        Ok(())
    }

    fn on_update(&mut self, u: Update, rx: &Receiver<In>) -> io::Result<()> {
        let t = now();
        match u {
            Update::Connected => {
                self.rec.write(t, "connected", json!({}))?;
                say("connected to the printer");
            }
            Update::Disconnected(why) => {
                self.rec.write(t, "disconnected", json!({"why": why}))?;
                say(&format!("not connected: {why}; trying again"));
            }
            Update::WrongCode => {
                println!("The printer refused the access code.");
                self.code = ask(
                    rx,
                    "Type the access code shown on the printer's network screen:",
                )?;
                self.connect();
            }
            Update::Message(mut v) => {
                if v["method"] == protocol::GET_HISTORY {
                    self.keep_own_history(&mut v);
                }
                self.rec.write(t, "msg", v.clone())?;
                for e in self.tracker.apply(t, &v) {
                    say(&e.text);
                    match e.kind {
                        // Learn the name and layer count, which updates often leave out.
                        Kind::JobStart => {
                            if self.tracker.active_job().is_some_and(|j| j.partial) {
                                println!("That is fine: the rest of it is recorded. If you weighed the spool before it started, type b with that weight.");
                            }
                            self.request(protocol::GET_STATUS, json!({}))
                        }
                        Kind::JobEnd => self.on_job_end(),
                        Kind::FilamentIn if e.in_job => {
                            println!("If you put on a different spool, type s, then w with its weight if you know it.");
                        }
                        _ => {}
                    }
                }
                self.ask_about_file();
                self.progress_line();
            }
        }
        Ok(())
    }

    /// Updates leave out the number of layers; the file details have it.
    fn ask_about_file(&mut self) {
        let file = self.tracker.active_job().and_then(|j| j.file.clone());
        if file.is_some() && file != self.asked_about {
            self.request(
                protocol::GET_FILE_DETAIL,
                json!({"storage_media": "local", "filename": file}),
            );
            self.asked_about = file;
        }
    }

    /// The printer sends its whole history; only prints seen here belong in the recording.
    fn keep_own_history(&self, v: &mut Value) {
        if let Some(list) = v["result"]["history_task_list"].as_array_mut() {
            list.retain(|e| {
                self.tracker
                    .jobs
                    .iter()
                    .any(|j| j.id.is_some() && j.id.as_deref() == e["task_id"].as_str())
            });
        }
    }

    fn on_job_end(&mut self) {
        self.last_line = None;
        println!("Weigh the spool now if you can, and type w with the weight.");
        self.request(protocol::GET_HISTORY, json!({}));
        let n = self.tracker.jobs.len() - 1;
        let Some(file) = self.tracker.jobs[n].file.clone() else {
            return;
        };
        self.request(
            protocol::GET_FILE_DETAIL,
            json!({"storage_media": "local", "filename": file}),
        );
        self.downloads += 1;
        println!("Reading the sliced file from the printer. This can take a few minutes.");
        let (tx, host, port, code) = (
            self.tx.clone(),
            self.printer.ip.clone(),
            self.ports.http,
            self.code.clone(),
        );
        std::thread::spawn(move || {
            let mut result = Err(String::new());
            // The printer serves files only once it is idle again, which can take minutes.
            for wait in [2, 2, 5, 10, 20, 30, 60, 60, 60] {
                std::thread::sleep(Duration::from_secs(wait));
                result = http::download(&host, port, &code, &file)
                    .and_then(|r| gcode::analyse(BufReader::with_capacity(1 << 18, r)))
                    .map_err(|e| e.to_string());
                if result.is_ok() {
                    break;
                }
            }
            let _ = tx.send(In::Gcode(n, result));
        });
    }

    fn on_gcode(&mut self, job: usize, r: Result<gcode::GcodeInfo, String>) -> io::Result<()> {
        self.downloads -= 1;
        match r {
            Ok(info) => {
                say(&format!(
                    "read the sliced file: {:.0} mm of filament in {} layers",
                    info.total_mm,
                    info.layer_start_mm.len()
                ));
                self.rec
                    .write(now(), "gcode", json!({"job": job, "info": info}))
            }
            Err(e) => {
                say(&format!(
                    "could not read the sliced file from the printer: {e}"
                ));
                println!("Please send me the .gcode file from your PC with the recording.");
                self.rec
                    .write(now(), "gcode_failed", json!({"job": job, "why": e}))
            }
        }
    }

    fn progress_line(&mut self) {
        let Some(j) = self.tracker.active_job() else {
            return;
        };
        if self
            .last_line
            .is_some_and(|t| t.elapsed() < Duration::from_secs(60))
        {
            return;
        }
        let first = self.last_line.replace(Instant::now()).is_none();
        if first {
            return;
        }
        let mm = |v: Option<f64>| v.map_or("not sent".to_string(), |v| format!("{v:.0} mm"));
        let nozzle = self.tracker.state()["extruder"]["temperature"]
            .as_f64()
            .unwrap_or(0.0);
        // This printer may leave out the total and the percentage, or send the latter elsewhere.
        let total = match j.total_layer {
            0 => String::new(),
            n => format!(" of {n}"),
        };
        let machine = self.tracker.state()["machine_status"]["progress"]
            .as_f64()
            .unwrap_or(0.0);
        let percent = match j.progress.max(machine) {
            p if p > 0.0 => format!(", {p:.0}%"),
            _ => String::new(),
        };
        say(&format!(
            "layer {}{total}{percent}, nozzle {nozzle:.0} C, filament counter {}, extruder position {}",
            j.layer,
            mm(j.counter_mm),
            mm(j.e_mm)
        ));
    }
}

fn grams(s: &str) -> Option<f64> {
    let s = s
        .trim()
        .trim_end_matches(['g', 'G'])
        .trim()
        .replace(',', ".");
    s.parse::<f64>()
        .ok()
        .filter(|g| (1.0..20_000.0).contains(g))
}

fn save_report(recording: &Path) -> io::Result<()> {
    let text = report::build(recording)?;
    let out = recording.with_extension("report.txt");
    // Notepad and the Windows console both expect these line ends.
    std::fs::write(&out, text.replace('\n', "\r\n"))?;
    println!("{text}\nReport saved to {}", out.display());
    println!("Recording saved to {}", recording.display());
    Ok(())
}

#[cfg(windows)]
fn keep_awake() {
    #[link(name = "kernel32")]
    extern "system" {
        fn SetThreadExecutionState(flags: u32) -> u32;
    }
    const CONTINUOUS_SYSTEM_REQUIRED: u32 = 0x8000_0000 | 0x0000_0001;
    // SAFETY: takes a plain number, and Windows undoes it when this thread ends.
    unsafe { SetThreadExecutionState(CONTINUOUS_SYSTEM_REQUIRED) };
}

#[cfg(not(windows))]
fn keep_awake() {}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_folder_that_cannot_be_used_is_skipped() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("in the way");
        std::fs::write(&file, "").unwrap();
        let good = dir.path().join("good");
        let (_, path) = create_recording(vec![file.join("x"), good.clone()]).unwrap();
        assert!(path.starts_with(&good) && path.exists());
        assert!(create_recording(vec![file.join("x")]).is_err());
    }
}
