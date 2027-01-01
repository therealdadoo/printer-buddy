//! The printer's light.
use crate::app::App;
use crate::engine::{Link, Live};
use crate::ledger::Res;
use buddy_recorder::protocol;
use buddy_recorder::session::Command;
use serde_json::{json, Value};
use std::time::{Duration, Instant};

const WAIT: Duration = Duration::from_secs(6);

/// What the printer reports. None if it has said nothing about a light.
pub fn is_on(l: &Live) -> Option<bool> {
    l.tracker.state()["led"]["status"].as_i64().map(|v| v != 0)
}

impl App {
    /// Switches the light and waits until the printer reports that it did.
    pub(crate) fn light(&self, printer: i64, on: bool) -> Res<Value> {
        let connected = |l: &&mut Live| l.link == Link::Connected;
        self.engine().live.get_mut(&printer).filter(connected).ok_or("The printer is not connected.")?.lamp = None;
        let ask = self.asks().get(&printer).cloned().ok_or("The printer is not connected.")?;
        let gone = |_| "The connection to the printer is gone.".to_string();
        ask.send(Command::Light(on)).map_err(gone)?;
        let (until, mut accepted) = (Instant::now() + WAIT, false);
        while Instant::now() < until {
            std::thread::sleep(Duration::from_millis(50));
            let mut en = self.engine();
            let l = en.live.get_mut(&printer).filter(connected).ok_or("The connection to the printer is gone.")?;
            match l.lamp.take(){
                Some(a) if a["error_code"].as_i64().unwrap_or(0) == 0 => {
                    accepted = true;
                    // Not every change is announced, so ask.
                    ask.send(Command::Ask(protocol::GET_STATUS, json!({}))).map_err(gone)?;
                }
                Some(a) => return Err(format!("The printer did not switch its light: {}.", protocol::why(&a))),
                None if accepted && is_on(l) == Some(on) => return Ok(Value::Null),
                None => {}
            }
        }
        Err(if accepted { "The printer took the order, but does not report that its light changed.".into() } else { "The printer did not answer the order for its light.".into() })
    }
}
