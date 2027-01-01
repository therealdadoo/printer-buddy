//! The one place that knows how each kind of printer is reached. Everything else in the app speaks the
//! common language of `buddy_recorder::protocol`; a new kind of printer needs a connector there and its
//! lines here.
use crate::app::Ports;
use crate::engine::{Engine, Live, Printer};
use crate::ledger::{e, Res};
use buddy_recorder::{bambu, moonraker, octoprint, prusalink};
use buddy_recorder::rest::Place;
use buddy_recorder::session::{self, Command, Update};
use buddy_recorder::{discovery, http};
use serde::Serialize;
use serde_json::{json, Value};
use std::io::{self, Read, Seek};
use std::net::Ipv4Addr;
use std::sync::mpsc::{Receiver, SyncSender};
use std::time::Duration;

const RETRY: Duration = Duration::from_secs(5);
pub(crate) const READ_ONLY: &str = "The app cannot start prints on a printer of Bambu Lab yet. Start it from the slicer; the app follows it.";

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum Kind {
    /// ELEGOO Centauri Carbon 2.
    #[default]
    Cc2,
    /// Klipper with Moonraker.
    Klipper,
    /// Any printer behind OctoPrint.
    Octoprint,
    /// Prusa's printers, through PrusaLink.
    Prusa,
    /// Bambu Lab's printers. The app only reads from them.
    Bambu,
}

impl Kind {
    pub fn name(self) -> &'static str {
        match self { Kind::Cc2 => "cc2", Kind::Klipper => "klipper", Kind::Octoprint => "octoprint", Kind::Prusa => "prusa", Kind::Bambu => "bambu" }
    }

    pub fn read(s: &str) -> Kind {
        match s { "klipper" => Kind::Klipper, "octoprint" => Kind::Octoprint, "prusa" => Kind::Prusa, "bambu" => Kind::Bambu, _ => Kind::Cc2 }
    }

    /// Does it read binary G-code?
    pub fn binary(self) -> bool {
        self == Kind::Prusa
    }

    /// Can another program move, heat and light it?
    pub fn obeys(self) -> bool {
        !matches!(self, Kind::Prusa | Kind::Bambu)
    }

    /// Can the app send it a file and start it?
    pub fn prints(self) -> bool {
        self != Kind::Bambu
    }

    /// Has the app followed prints on a real one? The others were tested against stand-ins only.
    pub fn tested(self) -> bool {
        self == Kind::Cc2
    }

    /// Does the app know how this printer is built? The others can be of any make.
    pub fn known(self) -> bool {
        self == Kind::Cc2
    }
}

/// How to reach one printer.
#[derive(Clone)]
pub struct Way {
    kind: Kind,
    host: String,
    serial: String,
    code: Option<String>,
    ports: Ports,
}

impl Way {
    pub fn to(p: &Printer, code: Option<String>, ports: Ports) -> Way {
        Way { kind: p.kind, host: p.host.clone(), serial: p.serial.clone(), code, ports }
    }

    fn code(&self) -> String {
        self.code.clone().unwrap_or_else(|| session::DEFAULT_CODE.into())
    }

    fn place(&self) -> Place {
        Place::read(&self.host).unwrap_or(Place { host: self.host.clone(), port: None })
    }

    fn octoprint(&self) -> octoprint::Config {
        octoprint::Config { place: self.place(), key: self.code.clone(), retry: RETRY }
    }

    fn prusa(&self) -> prusalink::Config {
        prusalink::Config { place: self.place(), key: self.code.clone(), retry: RETRY }
    }

    fn bambu(&self) -> bambu::Config {
        bambu::Config { place: self.place(), serial: self.serial.clone(), code: self.code.clone().unwrap_or_default(), retry: RETRY }
    }

    fn klipper(&self) -> moonraker::Config {
        moonraker::Config { place: self.place(), key: self.code.clone(), retry: RETRY }
    }

    /// Keeps the connection open until told to stop.
    pub fn run(&self, number: u16, commands: &Receiver<Command>, emit: &SyncSender<Update>) {
        match self.kind {
            Kind::Cc2 => session::run(&session::Config { host: self.host.clone(), port: self.ports.mqtt, serial: self.serial.clone(), code: self.code(), retry: RETRY, number: Some(number) }, commands, emit),
            Kind::Klipper => moonraker::run(&self.klipper(), commands, emit),
            Kind::Octoprint => octoprint::run(&self.octoprint(), commands, emit),
            Kind::Prusa => prusalink::run(&self.prusa(), commands, emit),
            Kind::Bambu => bambu::run(&self.bambu(), commands, emit),
        }
    }

    pub fn download(&self, file: &str) -> io::Result<Box<dyn Read + Send>> {
        match self.kind {
            Kind::Cc2 => http::download(&self.host, self.ports.http, &self.code(), file),
            Kind::Klipper => moonraker::download(&self.klipper(), file),
            Kind::Octoprint => octoprint::download(&self.octoprint(), file),
            Kind::Prusa => prusalink::download(&self.prusa(), file),
            Kind::Bambu => bambu::download(&self.bambu(), file),
        }
    }

    pub fn upload(&self, name: &str, file: &mut (impl Read + Seek), sent: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
        match self.kind {
            Kind::Cc2 => http::upload((&self.host, self.ports.http), &self.code(), name, file, sent),
            Kind::Klipper => moonraker::upload(&self.klipper(), name, file, sent),
            Kind::Octoprint => octoprint::upload(&self.octoprint(), name, file, sent),
            Kind::Prusa => prusalink::upload(&self.prusa(), name, file, sent),
            Kind::Bambu => Err(io::Error::new(io::ErrorKind::Unsupported, READ_ONLY)),
        }
    }

    /// The printer's new address, if it has one. Home routers hand them out again and again.
    pub fn moved(&self) -> Option<String> {
        let wait = Duration::from_secs(2);
        let now = match self.kind {
            Kind::Cc2 => discovery::search(wait).into_iter().find(|f| f.serial == self.serial).map(|f| f.ip),
            Kind::Klipper => moonraker::search(wait).into_iter().find(|f| f.serial == self.serial).map(|f| f.place.to_string()),
            Kind::Octoprint => octoprint::search(wait, self.code.as_deref()).into_iter().find(|f| f.serial == self.serial).map(|f| f.place.to_string()),
            Kind::Prusa => prusalink::search(wait, self.code.as_deref()).into_iter().find(|f| f.serial == self.serial).map(|f| f.place.to_string()),
            // They call out every few seconds.
            Kind::Bambu => bambu::search(Duration::from_secs(6)).into_iter().find(|f| f.serial == self.serial).map(|f| f.place.to_string()),
        };
        now.filter(|h| *h != self.host)
    }

    /// Reads the pictures of the camera until `show` returns false.
    pub fn camera(&self, lens: &Value, show: &mut dyn FnMut(Vec<u8>) -> bool) -> io::Result<()> {
        match self.kind {
            Kind::Cc2 => http::camera(&self.host, self.ports.camera, http::STREAM, show),
            Kind::Bambu => bambu::camera(&self.bambu(), show),
            _ => {
                let (Some(host), Some(port), Some(path)) = (lens["host"].as_str(), lens["port"].as_u64(), lens["path"].as_str()) else {
                    return Err(io::Error::new(io::ErrorKind::NotFound, "the printer has not said yet where its camera is"));
                };
                let host = http::nearby(host, port as u16, &self.place().host)?;
                http::camera(&host, port as u16, path, show)
            }
        }
    }
}

/// A printer that can be added.
pub struct Found {
    pub kind: Kind,
    pub name: String,
    pub model: String,
    pub host: String,
    pub serial: String,
    pub needs_code: bool,
    pub lan_only: bool,
}

impl Found {
    fn cc2(f: discovery::Printer) -> Found {
        let model = if f.model.is_empty() { "Centauri Carbon 2".to_string() } else { f.model };
        Found { kind: Kind::Cc2, name: if f.name.is_empty() { model.clone() } else { f.name }, model, host: f.ip, serial: f.serial, needs_code: f.needs_code, lan_only: f.lan_only }
    }

    fn klipper(f: moonraker::Found) -> Found {
        Found { kind: Kind::Klipper, name: f.name, model: "Klipper".into(), host: f.place.to_string(), serial: f.serial, needs_code: f.needs_key, lan_only: true }
    }

    fn octoprint(f: octoprint::Found) -> Found {
        Found { kind: Kind::Octoprint, name: f.name, model: "OctoPrint".into(), host: f.place.to_string(), serial: f.serial, needs_code: f.needs_key, lan_only: true }
    }

    fn prusa(f: prusalink::Found) -> Found {
        Found { kind: Kind::Prusa, name: f.name, model: "Prusa".into(), host: f.place.to_string(), serial: f.serial, needs_code: f.needs_key, lan_only: true }
    }

    fn bambu(f: bambu::Found) -> Found {
        Found { kind: Kind::Bambu, name: f.name, model: f.model, host: f.place.to_string(), serial: f.serial, needs_code: true, lan_only: true }
    }

    pub fn json(&self) -> Value {
        json!({"kind": self.kind, "name": self.name, "model": self.model, "host": self.host, "serial": self.serial, "needs_code": self.needs_code, "lan_only": self.lan_only})
    }
}

/// All printers that answer on the network.
pub fn search(wait: Duration) -> Vec<Found> {
    let klipper = std::thread::spawn(move || moonraker::search(wait));
    let octoprint = std::thread::spawn(move || octoprint::search(wait, None));
    let prusa = std::thread::spawn(move || prusalink::search(wait, None));
    let bambu = std::thread::spawn(move || bambu::search(wait));
    let mut all: Vec<Found> = discovery::search(wait).into_iter().map(Found::cc2).collect();
    all.extend(klipper.join().unwrap_or_default().into_iter().map(Found::klipper));
    all.extend(octoprint.join().unwrap_or_default().into_iter().map(Found::octoprint));
    all.extend(prusa.join().unwrap_or_default().into_iter().map(Found::prusa));
    all.extend(bambu.join().unwrap_or_default().into_iter().map(Found::bambu));
    all
}

/// Which printer is at this address? All kinds are asked at the same time.
pub fn ask(address: &str, code: &str, ports: Ports) -> Res<Found> {
    let place = Place::read(address).ok_or("Give an address such as 192.168.1.20.")?;
    let key = code.to_string();
    let at = place.clone();
    let klipper = std::thread::spawn(move || moonraker::probe(&at, Some(&key)));
    let (key, at) = (code.to_string(), place.clone());
    let octoprint = std::thread::spawn(move || octoprint::probe(&at, Some(&key)));
    let (key, at) = (code.to_string(), place.clone());
    let prusa = std::thread::spawn(move || prusalink::probe(&at, Some(&key)));
    let at = place.clone();
    let bambu = std::thread::spawn(move || bambu::probe(&at));
    if let (Ok(ip), None) = (place.host.parse::<Ipv4Addr>(), place.port) {
        // A web service answers at once, and then there is nothing to wait for.
        for _ in 0..8 {
            if let Some(f) = discovery::ask_one(ip, ports.discovery, Duration::from_millis(500)) {
                return Ok(Found::cc2(f));
            }
            if klipper.is_finished() && octoprint.is_finished() && prusa.is_finished() && bambu.is_finished() {
                break;
            }
        }
    }
    if let Ok(Ok(f)) = prusa.join() {
        return Ok(Found::prusa(f));
    }
    match bambu.join() {
        Ok(Ok(f)) => {
            let fits = !code.is_empty() && bambu::allowed(&f.place, &f.serial, code)?;
            return Ok(Found { needs_code: !fits, ..Found::bambu(f) });
        }
        Ok(Err(why)) if why == bambu::NO_PROOF => return Err(why),
        _ => {}
    }
    let found = match (octoprint.join(), klipper.join()) {
        (Ok(Ok(f)), _) => return Ok(Found::octoprint(f)),
        (_, Ok(Ok(f))) => return Ok(Found::klipper(f)),
        // Neither was reached, for the same reason.
        (Ok(Err(a)), Ok(Err(b))) if a == b => a,
        _ => "The address answers, but none of the services that this app knows runs there. Is the port right?".into(),
    };
    // It may be a Centauri Carbon 2 that was slow to answer.
    if let (Ok(ip), None) = (place.host.parse::<Ipv4Addr>(), place.port) {
        if let Some(f) = discovery::ask_one(ip, ports.discovery, Duration::from_secs(3)) {
            return Ok(Found::cc2(f));
        }
    } else {
        return Err(found);
    }
    Err("No printer that this app knows answered at that address. Check that the printer is on, that it is on the same network, and that the firewall of this computer allows Printer Buddy.".into())
}

/// Lets OctoPrint ask its user for access. Returns its full address and a sign for `allowed`.
pub fn ask_access(address: &str) -> Res<(String, String)> {
    let place = Place::read(address).ok_or("Give an address such as 192.168.1.20.")?;
    let found = octoprint::probe(&place, None)?;
    Ok((found.place.to_string(), octoprint::ask_access(&found.place)?))
}

/// The key, once the user has allowed it.
pub fn allowed(address: &str, sign: &str) -> Res<Option<String>> {
    octoprint::allowed(&Place::read(address).ok_or("Give an address such as 192.168.1.20.")?, sign)
}

/// What a printer can do, by its own settings. Lengths in mm, heat in °C.
#[derive(Debug, Clone, Copy, PartialEq, Serialize)]
pub struct Limits {
    pub x: [f64; 2],
    pub y: [f64; 2],
    pub z: [f64; 2],
    pub nozzle: f64,
    pub bed: f64,
    /// Of the nozzle, where the printer says it.
    pub diameter: Option<f64>,
    /// The printer has not said what it stands; these are the figures of usual ones.
    pub guessed: bool,
}

const CC2: Limits = Limits { x: [0.0, 256.0], y: [0.0, 256.0], z: [0.0, 256.0], nozzle: 300.0, bed: 110.0, diameter: None, guessed: false };

/// None as long as a printer of unknown build has not said it.
pub fn limits(p: &Printer, l: &Live) -> Option<Limits> {
    if p.kind == Kind::Cc2 {
        return Some(CC2);
    }
    let v = &l.limits;
    let pair = |k: &str| v[k][0].as_f64().zip(v[k][1].as_f64()).map(|(a, b)| [a, b]);
    // Without a heated bed there is nothing to heat.
    Some(Limits { x: pair("x")?, y: pair("y")?, z: pair("z")?, nozzle: v["nozzle"].as_f64()?, bed: v["bed"].as_f64().unwrap_or(0.0), diameter: v["diameter"].as_f64(), guessed: p.kind == Kind::Octoprint })
}

/// Adds the column for the kind of printer to a database of an earlier version.
pub(crate) fn grow(l: &crate::ledger::Ledger) -> Res<()> {
    let have = l.db.prepare("SELECT 1 FROM pragma_table_info('printers') WHERE name='kind'").and_then(|mut q| q.exists([])).map_err(e)?;
    if !have {
        l.db.execute("ALTER TABLE printers ADD COLUMN kind TEXT NOT NULL DEFAULT 'cc2'", []).map_err(e)?;
    }
    Ok(())
}

impl Engine {
    /// The printer's name for its make in sliced files, as the user has confirmed it by printing one.
    pub(crate) fn sliced_for(&self, id: i64) -> Option<String> {
        self.led.setting(&format!("sliced for {id}"))
    }
}
