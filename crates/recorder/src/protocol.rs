//! Message shapes and the short list of things this program may ask a printer.
use serde_json::{json, Value};

pub const GET_ATTRIBUTES: u32 = 1001;
pub const GET_STATUS: u32 = 1002;
pub const GET_HISTORY: u32 = 1036;
pub const GET_FILE_DETAIL: u32 = 1046;
pub const START_PRINT: u32 = 1020;
pub const LIGHT: u32 = 1029;
pub const HOME: u32 = 1026;
pub const MOVE: u32 = 1027;
pub const HEAT: u32 = 1028;
pub const FAN: u32 = 1030;
pub const GET_DISK: u32 = 1048;
pub const VIDEO: u32 = 1042;
pub const EVENT_STATUS: u32 = 6000;
/// Only from this app's own connection to Klipper: its software has stopped because of a fault.
pub const NOT_READY: i64 = 20;
/// It does something that it gives no name to.
pub const BUSY: i64 = 21;

/// Everything here only reads. `request` sends nothing outside this list.
const READ_ONLY: [u32; 5] = [GET_ATTRIBUTES, GET_STATUS, GET_HISTORY, GET_FILE_DETAIL, GET_DISK];

pub fn request(id: u64, method: u32, params: Value) -> Option<String> {
    READ_ONLY
        .contains(&method)
        .then(|| json!({"id": id, "method": method, "params": params}).to_string())
}

/// How a print is started.
#[derive(Debug, Clone, PartialEq)]
pub struct Start {
    /// Name of a file that is on the printer.
    pub file: String,
    /// Measure the bed first, which takes a few minutes.
    pub level: bool,
    pub timelapse: bool,
    /// The smooth side of the plate is up (B), not the textured one (A).
    pub smooth: bool,
}

/// The one message that makes the printer move and heat. It has its own function, so that nothing
/// that only means to read can send it.
pub fn start_print(id: u64, s: &Start) -> String {
    json!({"id": id, "method": START_PRINT, "params": {"storage_media": "local", "filename": s.file, "config": {
        "delay_video": s.timelapse, "printer_check": s.level, "print_layout": if s.smooth { "B" } else { "A" }, "bedlevel_force": false, "slot_map": []}}})
    .to_string()
}

/// Turns the camera's picture on the network on or off. It changes nothing else.
pub fn camera(id: u64, on: bool) -> String {
    json!({"id": id, "method": VIDEO, "params": {"enable": on}}).to_string()
}

/// Switches the printer's light. Some firmware reads `power`, some reads `brightness`.
pub fn light(id: u64, on: bool) -> String {
    json!({"id": id, "method": LIGHT, "params": {"power": u8::from(on), "brightness": if on { 255 } else { 0 }}}).to_string()
}

/// Orders for diagnosis. Like a print, they have a function of their own.
#[derive(Debug, Clone, PartialEq)]
pub enum Order {
    Home,
    /// An axis and the way in mm.
    Move(char, f64),
    /// In °C; 0 turns the heat off, None leaves it as it is.
    Heat { nozzle: Option<f64>, bed: Option<f64> },
    /// The printer's name for a fan, and per cent.
    Fan(String, u8),
}

impl Order {
    pub fn method(&self) -> u32 {
        match self { Order::Home => HOME, Order::Move(..) => MOVE, Order::Heat { .. } => HEAT, Order::Fan(..) => FAN }
    }
}

pub fn order(id: u64, o: &Order) -> String {
    let params = match o {
        Order::Home => json!({"homed_axes": "xyz"}),
        Order::Move(axis, by) => json!({"axes": axis.to_string(), "distance": by}),
        Order::Heat { nozzle, bed } => {
            let mut v = json!({});
            for (k, t) in [("extruder", nozzle), ("heater_bed", bed)] {
                if let Some(t) = t {
                    v[k] = json!(t.round() as i64);
                }
            }
            v
        }
        Order::Fan(name, part) => json!({ name.as_str(): (f64::from(*part) * 2.55).round() as i64 }),
    };
    json!({"id": id, "method": o.method(), "params": params}).to_string()
}

/// Why the printer refused something: its own words, or what its error number means.
pub fn why(r: &Value) -> String {
    match r["error"].as_str().filter(|s| !s.is_empty()) {
        Some(s) => s.into(),
        None => error_text(r["error_code"].as_i64().unwrap_or(0)),
    }
}

/// What an error number of the printer means.
pub fn error_text(code: i64) -> String {
    let known = match code {
        109 => "it sees no filament",
        1000 => "it refused the access code",
        1003 => "it did not accept the settings of the print",
        1004 | 1011 | 9002 => "it cannot store the file; its storage may be full",
        1009 => "it is busy",
        1021 => "it cannot find the file",
        1026 => "its bed has not been measured yet; start again with bed levelling on",
        9000 | 9003 | 9004 | 9008 | 9009 => "the file did not arrive complete",
        9001 | 9007 => "it cannot open the file",
        _ => return format!("it gave error {code}"),
    };
    format!("{known} (error {code})")
}

/// Status updates carry only the changed fields, so they are merged into the last full status.
pub fn merge(base: &mut Value, delta: &Value) {
    match (base, delta) {
        (Value::Object(b), Value::Object(d)) => {
            for (k, v) in d {
                merge(b.entry(k.clone()).or_insert(Value::Null), v);
            }
        }
        (b, d) => *b = d.clone(),
    }
}

/// About how much memory a message or a state takes.
pub fn weight(v: &Value) -> usize {
    32 + match v {
        Value::String(s) => s.len(),
        Value::Array(a) => a.iter().map(weight).sum(),
        Value::Object(o) => o.iter().map(|(k, v)| k.len() + 32 + weight(v)).sum(),
        _ => 0,
    }
}

/// The state of a real printer is less than 20 KB.
const HEAVY: usize = 1 << 20;

/// Like [`merge`], but a state that grows and grows begins again with the newest message.
pub fn update(state: &mut Value, news: &Value) {
    merge(state, news);
    if weight(state) > HEAVY {
        *state = if weight(news) > HEAVY { Value::Object(Default::default()) } else { news.clone() };
    }
}

pub fn status_name(status: i64) -> &'static str {
    match status {
        0 => "starting up",
        1 => "idle",
        2 => "printing",
        3 | 4 => "loading or unloading filament",
        5 => "levelling the bed",
        6 => "tuning temperature control",
        7 => "testing vibration",
        8 => "self-check",
        9 => "updating",
        10 => "homing",
        11 => "transferring a file",
        12 => "making a video",
        13 => "operating the extruder",
        14 => "emergency stop",
        15 => "recovering from power loss",
        NOT_READY => "not ready",
        BUSY => "busy",
        _ => "unknown state",
    }
}

pub fn sub_status_name(sub: i64) -> Option<&'static str> {
    Some(match sub {
        1045 | 1096 => "heating nozzle",
        1405 | 1906 => "heating bed",
        2075 => "printing",
        2077 => "print completed",
        2501 => "pausing",
        2502 | 2505 => "paused",
        2401 => "resuming",
        2402 => "resumed",
        2503 => "stopping",
        2504 => "stopped",
        2801 => "homing",
        2901 => "levelling",
        1133..=1135 | 1061 => "loading filament",
        1136 | 1063 => "filament loaded",
        1144 | 1062 => "unloading filament",
        1145 | 1064 => "filament unloaded",
        _ => return None,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn control_methods_are_refused() {
        for m in [
            START_PRINT, 1021, 1022, 1023, 1026, 1027, 1028, 1029, 1030, 1031, 1038, 1042, 1043, 1047,
            1057, 2004,
        ] {
            assert!(request(1, m, json!({})).is_none(), "{m} must not be sent");
        }
        assert!(request(1, GET_STATUS, json!({})).unwrap().contains("1002"));
    }

    #[test]
    fn merge_keeps_unchanged_fields() {
        let mut a = json!({"extruder": {"temperature": 20.0, "target": 0}, "x": [1, 2]});
        merge(
            &mut a,
            &json!({"extruder": {"temperature": 21.5}, "x": [3]}),
        );
        assert_eq!(
            a,
            json!({"extruder": {"temperature": 21.5, "target": 0}, "x": [3]})
        );
    }

    #[test]
    fn a_start_has_what_the_printers_own_software_sends() {
        let v: Value = serde_json::from_str(&start_print(7, &Start { file: "a.gcode".into(), level: true, timelapse: false, smooth: false })).unwrap();
        assert_eq!(v, json!({"id": 7, "method": 1020, "params": {"storage_media": "local", "filename": "a.gcode",
            "config": {"delay_video": false, "printer_check": true, "print_layout": "A", "bedlevel_force": false, "slot_map": []}}}));
    }
}
