//! The recording: one JSON object per line, written out immediately.
use crate::tracker::Time;
use chrono::Local;
use serde_json::{json, Value};
use std::fs::{File, OpenOptions};
use std::io::{self, Write};
use std::path::Path;

pub struct Recorder {
    file: File,
    secrets: Vec<String>,
}

const REMOVED: &str = "[removed]";
/// Fields that identify the printer or the network.
const PRIVATE_KEYS: [&str; 7] = [
    "sn",
    "ip",
    "mac",
    "hostname",
    "host_name",
    "token",
    "access_code",
];

impl Recorder {
    pub fn create(path: &Path) -> io::Result<Self> {
        Ok(Self {
            file: OpenOptions::new()
                .create_new(true)
                .append(true)
                .open(path)?,
            secrets: vec![],
        })
    }

    /// Text that must never be written, such as the serial number.
    pub fn hide(&mut self, secret: &str) {
        if secret.len() >= 4 {
            self.secrets.push(secret.to_string());
        }
    }

    pub fn write(&mut self, t: Time, kind: &str, mut data: Value) -> io::Result<()> {
        self.scrub(&mut data);
        let mut line = json!({"t": t.to_rfc3339(), "kind": kind, "data": data}).to_string();
        line.push('\n');
        self.file.write_all(line.as_bytes())?;
        self.file.flush()
    }

    fn scrub(&self, v: &mut Value) {
        match v {
            Value::String(s) => {
                for secret in &self.secrets {
                    if s.contains(secret.as_str()) {
                        *s = s.replace(secret.as_str(), REMOVED);
                    }
                }
            }
            Value::Array(a) => a.iter_mut().for_each(|v| self.scrub(v)),
            Value::Object(o) => {
                for (k, v) in o.iter_mut() {
                    if PRIVATE_KEYS.contains(&k.to_ascii_lowercase().as_str()) {
                        *v = REMOVED.into();
                    } else {
                        self.scrub(v);
                    }
                }
            }
            _ => {}
        }
    }
}

pub fn now() -> Time {
    Local::now().fixed_offset()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn private_details_never_reach_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("r.jsonl");
        let mut r = Recorder::create(&path).unwrap();
        r.hide("CC2SERIAL99");
        r.hide("192.168.1.77");
        r.write(now(), "msg", json!({"sn": "x", "MAC": "AA:BB", "a": {"b": ["at 192.168.1.77", "elegoo/CC2SERIAL99/s"]}, "n": 5})).unwrap();
        let s = std::fs::read_to_string(&path).unwrap();
        for bad in ["CC2SERIAL99", "192.168", "AA:BB"] {
            assert!(!s.contains(bad), "{s}");
        }
        assert!(s.contains("\"n\":5"));
        assert!(
            Recorder::create(&path).is_err(),
            "an old recording is never overwritten"
        );
    }
}
