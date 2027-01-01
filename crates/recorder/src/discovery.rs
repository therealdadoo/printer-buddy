//! Finds Centauri Carbon 2 printers on the local network.
use serde_json::Value;
use std::io;
use std::net::{IpAddr, Ipv4Addr, SocketAddr, UdpSocket};
use std::time::{Duration, Instant};

pub const PORT: u16 = 52700;
const QUESTION: &[u8] = br#"{"id":0,"method":7000}"#;

#[derive(Debug, Clone, PartialEq)]
pub struct Printer {
    pub ip: String,
    pub name: String,
    pub model: String,
    pub serial: String,
    pub needs_code: bool,
    pub lan_only: bool,
}

/// Asks every network adapter, because Windows sends a plain broadcast through only one of them.
pub fn search(wait: Duration) -> Vec<Printer> {
    let mut targets = vec![(Ipv4Addr::UNSPECIFIED, Ipv4Addr::BROADCAST)];
    for i in if_addrs::get_if_addrs().unwrap_or_default() {
        if let if_addrs::IfAddr::V4(a) = i.addr {
            if !a.ip.is_loopback() {
                targets.push((a.ip, a.broadcast.unwrap_or(Ipv4Addr::BROADCAST)));
            }
        }
    }
    ask(&targets, PORT, wait)
}

pub fn ask_one(ip: Ipv4Addr, port: u16, wait: Duration) -> Option<Printer> {
    ask(&[(Ipv4Addr::UNSPECIFIED, ip)], port, wait)
        .into_iter()
        .next()
}

fn ask(targets: &[(Ipv4Addr, Ipv4Addr)], port: u16, wait: Duration) -> Vec<Printer> {
    let open = |from: Ipv4Addr| -> io::Result<UdpSocket> {
        let s = UdpSocket::bind((from, 0))?;
        s.set_broadcast(true)?;
        s.set_read_timeout(Some(Duration::from_millis(50)))?;
        Ok(s)
    };
    let sockets: Vec<_> = targets
        .iter()
        .filter_map(|(from, to)| Some((open(*from).ok()?, *to)))
        .collect();
    let mut found: Vec<Printer> = Vec::new();
    let start = Instant::now();
    let mut sent = 0;
    while start.elapsed() < wait && !(sockets.is_empty()) {
        // Ask again halfway, in case the first question was lost.
        if sent == 0 || (sent == 1 && start.elapsed() > wait / 2) {
            sent += 1;
            for (s, to) in &sockets {
                let _ = s.send_to(QUESTION, (*to, port));
            }
        }
        for (s, _) in &sockets {
            let mut buf = [0; 4096];
            while let Some((n, from)) = s.recv_from(&mut buf).ok().filter(|_| start.elapsed() < wait * 2) {
                if let Some(p) = parse(&buf[..n], from) {
                    if found.len() < 100 && !found.iter().any(|f| f.serial == p.serial) {
                        found.push(p);
                    }
                }
            }
        }
        if targets.len() == 1 && !found.is_empty() {
            break;
        }
    }
    found
}

fn parse(data: &[u8], from: SocketAddr) -> Option<Printer> {
    let v: Value = serde_json::from_slice(data).ok()?;
    let r = &v["result"];
    let IpAddr::V4(ip) = from.ip() else {
        return None;
    };
    // Anything in the network can send this, and it is shown and stored.
    let s = |k: &str| r[k].as_str().unwrap_or("").chars().filter(|c| !c.is_control()).take(100).collect::<String>();
    // The serial becomes part of a topic name, where these characters have a special meaning.
    let serial = s("sn");
    if serial.is_empty() || serial.contains(['/', '+', '#']) {
        return None;
    }
    Some(Printer {
        ip: ip.to_string(),
        name: s("host_name"),
        model: s("machine_model"),
        serial,
        needs_code: r["token_status"].as_i64() == Some(1),
        lan_only: r["lan_status"].as_i64() != Some(0),
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn what_a_device_says_about_itself_is_cleaned() {
        let say = |sn: &str| parse(json!({"result": {"sn": sn, "host_name": format!("a\nb{}", "x".repeat(60_000)), "machine_model": "m"}}).to_string().as_bytes(), "127.0.0.1:1".parse().unwrap());
        let p = say("S\r\nN1").unwrap();
        assert_eq!((p.serial.as_str(), p.name.len(), &p.name[..3]), ("SN1", 100, "abx"));
        assert!(say("a/b").is_none() && say("#").is_none() && say("\n").is_none());
    }
}
