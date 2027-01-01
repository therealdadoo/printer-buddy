//! Keeps one connection to the printer open and passes on everything it says.
use crate::protocol;
use rumqttc::{
    Client, ConnectReturnCode, ConnectionError, Event, MqttOptions, Packet, QoS, RecvTimeoutError,
};
use serde_json::{json, Value};
use std::sync::mpsc::{Receiver, SyncSender, TryRecvError};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

pub const USER: &str = "elegoo";
pub const DEFAULT_CODE: &str = "123456";
const HEARTBEAT: Duration = Duration::from_secs(10);
const SILENCE: Duration = Duration::from_secs(65);
const REGISTER_WAIT: Duration = Duration::from_secs(5);
const FULL_STATUS_EVERY: Duration = Duration::from_secs(300);

pub struct Config {
    pub host: String,
    pub port: u16,
    pub serial: String,
    pub code: String,
    /// Pause between connection attempts.
    pub retry: Duration,
    /// A number between 0 and 8999 that stays the same, so that the printer knows this program again
    /// and does not count it twice. The printer has room for only a few programs.
    pub number: Option<u16>,
}

#[derive(Debug)]
pub enum Update {
    Connected,
    Disconnected(String),
    /// The access code was refused; the session has ended.
    WrongCode,
    Message(Value),
}

pub enum Command {
    Ask(u32, Value),
    /// Starts a print. It is dropped when there is no connection, and never sent later or twice.
    Start(protocol::Start),
    /// Turns the picture of the camera on or off. Also dropped when there is no connection.
    Camera(bool),
    /// Switches the light. Also dropped when there is no connection.
    Light(bool),
    /// Moves, heats or cools for diagnosis. Also dropped when there is no connection.
    Order(protocol::Order),
    Stop,
}

const FULL: &str = "the printer has too many connections. After an update or a restart of this app, this passes by itself in about a minute. Otherwise close ELEGOO Slicer, the phone app or another program that uses the printer. If that does not help, switch the printer off and on while it is not printing";

/// The printer still holds a place under this name, because this program ended or lost its connection
/// less than about a minute ago. It keeps the place even after a proper goodbye.
const HELD: &str = "the printer still holds the last connection of this app. It lets go after about a minute";
/// How long to wait for an answer over a place that is still held.
const TAKE_OVER: Duration = Duration::from_secs(4);

/// Longer messages are an attack or a mistake.
const MESSAGE: usize = 8 << 20;
/// How many messages may wait until the app has time for them. Then the printer has to wait.
pub const WAITING: usize = 16;

enum End {
    Stop,
    WrongCode,
    Lost(String),
}

/// Runs until told to stop, reconnecting as needed.
pub fn run(cfg: &Config, commands: &Receiver<Command>, emit: &SyncSender<Update>) {
    let mut seed = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .unwrap_or_default()
        .as_millis() as u64;
    let mut full;
    // Two names in turn, so that a place that is still held does not keep the app waiting.
    let mut second = false;
    loop {
        seed += 1;
        let held;
        match connect(cfg, seed, second, commands, emit) {
            End::Stop => return,
            End::WrongCode => {
                let _ = emit.send(Update::WrongCode);
                return;
            }
            End::Lost(why) => {
                full = why == FULL;
                held = why == HELD;
                // Back to the first name when there is no room for another.
                second = held && !second;
                if emit.send(Update::Disconnected(why)).is_err() {
                    return;
                }
            }
        }
        let until = Instant::now() + if full { cfg.retry * 3 } else if held { cfg.retry.min(Duration::from_secs(1)) } else { cfg.retry };
        while let Some(left) = until.checked_duration_since(Instant::now()) {
            match commands.recv_timeout(left) {
                Ok(Command::Stop) | Err(std::sync::mpsc::RecvTimeoutError::Disconnected) => return,
                _ => {}
            }
        }
    }
}

fn connect(cfg: &Config, seed: u64, second: bool, commands: &Receiver<Command>, emit: &SyncSender<Update>) -> End {
    // The official desktop software uses this form of name.
    let id = format!("1_PC_{}", 1000 + (cfg.number.map_or(seed, u64::from) + u64::from(second)) % 9000);
    let mut options = MqttOptions::new(&id, &cfg.host, cfg.port);
    options.set_credentials(USER, &cfg.code);
    options.set_keep_alive(Duration::from_secs(60));
    // A long print history does not fit in the default limit.
    options.set_max_packet_size(MESSAGE, 64 * 1024);
    let (client, mut connection) = Client::new(options, 32);

    let sn = &cfg.serial;
    let request_id = format!("{id}_req");
    let registered = format!("elegoo/{sn}/{request_id}/register_response");
    let status = format!("elegoo/{sn}/api_status");
    let requests = format!("elegoo/{sn}/{id}/api_request");
    let responses = format!("elegoo/{sn}/{id}/api_response");
    let send = |text: String| client.try_publish(&requests, QoS::AtMostOnce, false, text);

    let mut number = 0u64;
    let mut ask = |method: u32, params: Value| {
        number += 1;
        protocol::request(number, method, params).is_some_and(|m| send(m).is_ok())
    };
    let mut starts = 0;
    let opened = Instant::now();
    let mut ready = false;
    let mut taking_over: Option<Instant> = None;
    let (mut last_heard, mut last_ping, mut last_full) = (opened, opened, opened);
    let mut last_event_id: Option<i64> = None;

    loop {
        loop {
            match commands.try_recv() {
                Ok(Command::Ask(method, params)) if ready => {
                    ask(method, params);
                }
                Ok(Command::Start(s)) if ready => {
                    // Numbers of its own, far from those of the questions.
                    starts += 1;
                    let _ = send(protocol::start_print(1_000_000 + starts, &s));
                }
                Ok(Command::Camera(on)) if ready => {
                    starts += 1;
                    let _ = send(protocol::camera(1_000_000 + starts, on));
                }
                Ok(Command::Light(on)) if ready => {
                    starts += 1;
                    let _ = send(protocol::light(1_000_000 + starts, on));
                }
                Ok(Command::Order(o)) if ready => {
                    starts += 1;
                    let _ = send(protocol::order(1_000_000 + starts, &o));
                }
                Ok(Command::Ask(..) | Command::Start(_) | Command::Camera(_) | Command::Light(_) | Command::Order(_)) => {}
                Ok(Command::Stop) | Err(TryRecvError::Disconnected) => {
                    // Say goodbye so that the printer frees this connection at once.
                    let _ = client.try_disconnect();
                    let until = Instant::now() + Duration::from_secs(1);
                    while Instant::now() < until {
                        if let Ok(Err(_)) | Err(RecvTimeoutError::Disconnected) =
                            connection.recv_timeout(Duration::from_millis(100))
                        {
                            break;
                        }
                    }
                    return End::Stop;
                }
                Err(TryRecvError::Empty) => break,
            }
        }
        if ready {
            if last_ping.elapsed() >= HEARTBEAT {
                last_ping = Instant::now();
                let _ = send(r#"{"type":"PING"}"#.into());
            }
            if last_full.elapsed() >= FULL_STATUS_EVERY {
                last_full = Instant::now();
                ask(protocol::GET_STATUS, json!({}));
            }
            if last_heard.elapsed() >= SILENCE {
                let _ = client.try_disconnect();
                let _ = connection.recv_timeout(Duration::from_millis(200));
                return End::Lost("the printer stopped answering".into());
            }
        } else if taking_over.is_some_and(|t| t.elapsed() >= TAKE_OVER) {
            let _ = client.try_disconnect();
            let _ = connection.recv_timeout(Duration::from_millis(200));
            return End::Lost(HELD.into());
        } else if taking_over.is_none() && opened.elapsed() >= REGISTER_WAIT * 2 {
            return End::Lost("the printer did not accept the connection in time".into());
        }

        let packet = match connection.recv_timeout(Duration::from_millis(200)) {
            Err(RecvTimeoutError::Timeout) => continue,
            Err(RecvTimeoutError::Disconnected) => {
                return End::Lost("the connection closed".into())
            }
            Ok(Err(ConnectionError::ConnectionRefused(
                ConnectReturnCode::BadUserNamePassword | ConnectReturnCode::NotAuthorized,
            ))) => return End::WrongCode,
            Ok(Err(e)) => return End::Lost(e.to_string()),
            Ok(Ok(Event::Incoming(p))) => p,
            Ok(Ok(Event::Outgoing(_))) => continue,
        };
        match packet {
            Packet::ConnAck(_) => {
                let _ = client.try_subscribe(&registered, QoS::AtMostOnce);
                let body = json!({"client_id": id, "request_id": request_id}).to_string();
                let _ = client.try_publish(
                    format!("elegoo/{sn}/api_register"),
                    QoS::AtMostOnce,
                    false,
                    body,
                );
            }
            Packet::Publish(p) => {
                last_heard = Instant::now();
                let Ok(v) = serde_json::from_slice::<Value>(&p.payload) else {
                    continue;
                };
                if p.topic == registered {
                    let answer = v["error"].as_str().unwrap_or("no reason given");
                    if answer == "already registered" {
                        // The place is ours. If the printer answers over it, there is no need for another.
                        let _ = client.try_subscribe(&status, QoS::AtMostOnce);
                        let _ = client.try_subscribe(&responses, QoS::AtMostOnce);
                        let _ = send(r#"{"type":"PING"}"#.into());
                        ask(protocol::GET_STATUS, json!({}));
                        taking_over = Some(Instant::now());
                        continue;
                    }
                    if answer != "ok" {
                        let _ = client.try_disconnect();
                        let _ = connection.recv_timeout(Duration::from_millis(200));
                        return End::Lost(if answer == "too many clients" { FULL.into() } else { format!("the printer refused: {answer}") });
                    }
                    let _ = client.try_subscribe(&status, QoS::AtMostOnce);
                    let _ = client.try_subscribe(&responses, QoS::AtMostOnce);
                    ready = true;
                    (last_ping, last_full) = (Instant::now(), Instant::now());
                    let _ = send(r#"{"type":"PING"}"#.into());
                    if emit.send(Update::Connected).is_err() {
                        return End::Stop;
                    }
                    ask(protocol::GET_ATTRIBUTES, json!({}));
                    ask(protocol::GET_STATUS, json!({}));
                    continue;
                }
                if v["type"] == "PONG" {
                    continue;
                }
                if !ready {
                    if p.topic != responses {
                        continue;
                    }
                    ready = true;
                    (last_ping, last_full) = (Instant::now(), Instant::now());
                    if emit.send(Update::Connected).is_err() {
                        return End::Stop;
                    }
                    ask(protocol::GET_ATTRIBUTES, json!({}));
                }
                if v["method"] == protocol::EVENT_STATUS {
                    let n = v["id"].as_i64();
                    if let (Some(a), Some(b)) = (last_event_id, n) {
                        // A missed update could hide a change, so read everything again.
                        if b != a + 1 && last_full.elapsed() > Duration::from_secs(5) {
                            last_full = Instant::now();
                            ask(protocol::GET_STATUS, json!({}));
                        }
                    }
                    last_event_id = n.or(last_event_id);
                }
                if emit.send(Update::Message(v)).is_err() {
                    return End::Stop;
                }
            }
            _ => {}
        }
    }
}
