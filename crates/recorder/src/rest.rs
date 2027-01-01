//! What the connectors for printers with a web service share: addresses, questions in JSON, and files.
use crate::http::{self, bad, connect, head, Chunked, Exact, Until};
use serde_json::Value;
use std::io::{self, BufReader, Read, Seek, Write};
use std::net::{Ipv4Addr, SocketAddr, TcpStream, UdpSocket};
use std::sync::mpsc::Sender;
use std::time::{Duration, Instant};

/// An answer is far smaller than this.
const MOST: u64 = 16 << 20;
/// The service may read the whole file before it answers.
const FILED: Duration = Duration::from_secs(300);
const ANSWER: Duration = Duration::from_secs(5);
const NOBODY: &str = "The address answers, but no service of a printer runs there. Is the port right?";

/// Where a printer is: an address or a name, and a port if it is not the usual one.
#[derive(Debug, Clone, PartialEq)]
pub struct Place {
    pub host: String,
    pub port: Option<u16>,
}

impl Place {
    /// "192.168.1.20", "voron.local" or "192.168.1.20:7126".
    pub fn read(s: &str) -> Option<Place> {
        let s = s.trim();
        let s = s.strip_prefix("http://").unwrap_or(s).trim_end_matches('/');
        let (host, port) = match s.split_once(':') {
            Some((h, p)) => (h, Some(p.parse().ok().filter(|p| *p > 0)?)),
            None => (s, None),
        };
        // An address with a number missing is a typing mistake, not a name.
        let numbers = host.chars().all(|c| c.is_ascii_digit() || c == '.');
        let good = if numbers { host.parse::<Ipv4Addr>().is_ok() } else { host.len() < 254 && host.split('.').all(|p| !p.is_empty() && p.chars().all(|c| c.is_ascii_alphanumeric() || c == '-' || c == '_')) };
        good.then(|| Place { host: host.into(), port })
    }
}

impl std::fmt::Display for Place {
    fn fmt(&self, f: &mut std::fmt::Formatter) -> std::fmt::Result {
        match self.port {
            Some(p) => write!(f, "{}:{p}", self.host),
            None => f.write_str(&self.host),
        }
    }
}

#[derive(Debug)]
pub enum Fail {
    /// It wants an API key, or another one.
    Key,
    /// Its answer is a refusal: the number and the reason.
    No(String),
    Lost(io::Error),
}

impl Fail {
    pub fn words(&self) -> String {
        match self {
            Fail::Key => "the API key was refused".into(),
            Fail::No(why) => why.clone(),
            Fail::Lost(e) => match e.kind() {
                io::ErrorKind::ConnectionRefused => NOBODY.into(),
                io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock | io::ErrorKind::HostUnreachable | io::ErrorKind::NetworkUnreachable => "No answer at this address. Is the printer on?".into(),
                _ => e.to_string(),
            },
        }
    }
}

/// One connection to a web service that is kept open between questions.
pub struct Api {
    pub host: String,
    pub port: u16,
    key: Option<String>,
    pub patience: Option<Duration>,
    /// The number of the last answer.
    pub code: u16,
    /// How many seconds its clock is ahead of the one here. A small computer without the internet can be far off.
    pub ahead: i64,
    /// Who refused the last question, in its own words.
    pub asks: String,
    link: Option<BufReader<TcpStream>>,
}

impl Api {
    pub fn new(host: &str, port: u16, key: Option<&str>) -> Api {
        // A line break in the key must not become a header of its own.
        let key = key.map(|k| k.chars().filter(char::is_ascii_graphic).collect::<String>()).filter(|k| !k.is_empty());
        Api { host: host.into(), port, key, patience: None, code: 0, ahead: 0, asks: String::new(), link: None }
    }

    /// Asks for something. This changes nothing at the printer.
    pub fn get(&mut self, path: &str) -> Result<Value, Fail> {
        self.call("GET", path, None)
    }

    /// `body` is sent as JSON.
    pub fn call(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fail> {
        let old = self.link.is_some();
        match self.once(method, path, body) {
            // The other side may have closed a connection that was idle. Only a question is safe to repeat.
            Err(Fail::Lost(e)) if old && method == "GET" && !matches!(e.kind(), io::ErrorKind::TimedOut | io::ErrorKind::WouldBlock) => self.once(method, path, body),
            r => r,
        }
    }

    fn once(&mut self, method: &str, path: &str, body: Option<&Value>) -> Result<Value, Fail> {
        self.code = 0;
        let mut r = match self.link.take() {
            Some(r) => r,
            None => BufReader::new(connect(&self.host, self.port).map_err(Fail::Lost)?),
        };
        if let Some(p) = self.patience {
            r.get_ref().set_read_timeout(Some(p)).map_err(Fail::Lost)?;
        }
        let body = body.map(Value::to_string).unwrap_or_default();
        let kind = if body.is_empty() { "" } else { "Content-Type: application/json\r\n" };
        let request = format!("{method} {path} HTTP/1.1\r\n{}{kind}Content-Length: {}\r\n\r\n{body}", self.headers(), body.len());
        r.get_mut().write_all(request.as_bytes()).map_err(Fail::Lost)?;
        // Each wait is short; all together may take a little longer.
        let a = read(&mut r, self.patience.unwrap_or(ANSWER) * 4)?;
        self.ahead = a.date.map_or(self.ahead, |d| d - chrono::Utc::now().timestamp());
        (self.code, self.asks) = (a.code, a.asks);
        if a.keep {
            self.link = Some(r);
        }
        a.said
    }

    pub fn headers(&self) -> String {
        let key = self.key.as_ref().map(|k| format!("X-Api-Key: {k}\r\n")).unwrap_or_default();
        format!("Host: {}:{}\r\nUser-Agent: PrinterBuddy\r\nAccept: application/json\r\n{key}", self.host, self.port)
    }
}

struct Answer {
    code: u16,
    said: Result<Value, Fail>,
    /// The connection can be used again.
    keep: bool,
    date: Option<i64>,
    asks: String,
}

/// Reads one answer, which has to be whole within this time.
fn read(r: &mut BufReader<TcpStream>, time: Duration) -> Result<Answer, Fail> {
    let r = &mut Until::new(r, time);
    let h = head(r).map_err(Fail::Lost)?;
    let code = h.code().and_then(|c| c.parse::<u16>().ok()).unwrap_or(0);
    let (mut body, mut keep) = (Vec::new(), !h.close);
    match (h.chunked, h.length) {
        // "No content" has nothing after its head.
        _ if code == 204 => Ok(0),
        // The rest after the last part is not worth waiting for.
        (true, _) => { keep = false; Chunked::new(&mut *r).take(MOST).read_to_end(&mut body) }
        (false, Some(n)) if n > MOST => return Err(Fail::Lost(bad("the answer is too long"))),
        (false, Some(n)) => Exact { r: &mut *r, left: n }.read_to_end(&mut body),
        (false, None) => { keep = false; r.take(MOST).read_to_end(&mut body) }
    }.map_err(Fail::Lost)?;
    let v: Option<Value> = serde_json::from_slice(&body).ok();
    let said = match (code, v) {
        (204, _) => Ok(Value::Null),
        (200..=299, Some(mut v)) => Ok(if v.get("result").is_some() { v["result"].take() } else { v }),
        // Moonraker and PrusaLink refuse with the first number, OctoPrint with the second.
        (401 | 403, _) => Err(Fail::Key),
        // PrusaLink says no more when it has stored a file.
        (201, None) if body.is_empty() => Ok(Value::Null),
        (200..=299, None) => Err(Fail::Lost(bad("this is not the service of a printer"))),
        (_, v) => Err(Fail::No(reason(v.as_ref().and_then(|v| [&v["error"]["message"], &v["error"], &v["message"], &v["title"]].into_iter().find_map(|t| t.as_str().filter(|t| !t.is_empty()))).unwrap_or(&h.status)))),
    };
    Ok(Answer { code, said, keep, date: h.date, asks: h.asks })
}

/// The printer's own words, out of the wrapping that some versions put around them.
pub fn reason(s: &str) -> String {
    let s = ["'message': '", "'message': \"", "\"message\": \""].iter().find_map(|m| {
        let (_, rest) = s.split_once(m)?;
        rest.rsplit_once(m.chars().last()?).map(|x| x.0)
    }).unwrap_or(s);
    let s = s.replace("\\n", " ").replace(['\r', '\n'], " ");
    s.split_whitespace().collect::<Vec<_>>().join(" ").chars().take(300).collect::<String>().trim_end_matches('.').into()
}


/// Addresses in the home network that announce this service.
pub fn announced(service: &str, wait: Duration) -> Vec<Ipv4Addr> {
    let mut from = vec![Ipv4Addr::UNSPECIFIED];
    from.extend(if_addrs::get_if_addrs().unwrap_or_default().into_iter().filter_map(|i| match i.addr {
        if_addrs::IfAddr::V4(a) if !a.ip.is_loopback() => Some(a.ip),
        _ => None,
    }));
    ask_all(service, &from, SocketAddr::from((Ipv4Addr::new(224, 0, 0, 251), 5353)), wait)
}

/// Who answers the question for this service? The answers themselves are not trusted further than that.
pub fn ask_all(service: &str, from: &[Ipv4Addr], to: SocketAddr, wait: Duration) -> Vec<Ipv4Addr> {
    let name = [&[service.len() as u8], service.as_bytes(), b"\x04_tcp\x05local\x00"].concat();
    // One question for pointers to the service, answered straight to this program.
    let question = [&[0, 0, 0, 0, 0, 1, 0, 0, 0, 0, 0, 0][..], &name, &[0, 12, 0x80, 1]].concat();
    let sockets: Vec<UdpSocket> = from.iter().filter_map(|ip| {
        let s = UdpSocket::bind((*ip, 0)).ok()?;
        s.set_read_timeout(Some(Duration::from_millis(50))).ok()?;
        Some(s)
    }).collect();
    let (start, mut sent, mut found) = (Instant::now(), 0, Vec::new());
    while start.elapsed() < wait && !sockets.is_empty() {
        if sent == 0 || (sent == 1 && start.elapsed() > wait / 2) {
            sent += 1;
            sockets.iter().for_each(|s| { let _ = s.send_to(&question, to); });
        }
        for s in &sockets {
            let mut buf = [0; 4096];
            while let Some((n, SocketAddr::V4(a))) = s.recv_from(&mut buf).ok().filter(|_| start.elapsed() < wait * 2) {
                // An answer, and about this service.
                if n > 12 && buf[2] & 0x80 != 0 && buf[..n].windows(service.len()).any(|w| w == service.as_bytes()) && !found.contains(a.ip()) && found.len() < 50 {
                    found.push(*a.ip());
                }
            }
        }
    }
    found
}


/// "http://host:port/path", or only the path at the printer's web page.
pub fn split(url: &str, host: &str) -> Option<(String, u16, String)> {
    let Some(rest) = url.strip_prefix("http://") else {
        return url.starts_with('/').then(|| (host.to_string(), 80, url.to_string()));
    };
    let (at, path) = rest.find(['/', '?']).map_or((rest, "/"), |n| rest.split_at(n));
    let p = Place::read(at)?;
    Some((p.host, p.port.unwrap_or(80), if path.starts_with('?') { format!("/{path}") } else { path.into() }))
}


pub fn num(v: &Value) -> Option<f64> {
    v.as_f64().filter(|n| n.is_finite())
}

/// Where the answers to orders go, and how many are still to come.
pub struct Desk {
    pub to: Sender<Value>,
    pub open: usize,
}

/// Brings a file back.
pub fn download(api: &Api, path: &str) -> io::Result<Box<dyn Read + Send>> {
    let mut s = connect(&api.host, api.port)?;
    s.write_all(format!("GET {path} HTTP/1.1\r\n{}Connection: close\r\n\r\n", api.headers()).as_bytes())?;
    let mut r = BufReader::with_capacity(64 * 1024, s);
    let h = head(&mut Until::new(&mut r, ANSWER * 3))?;
    if h.code() != Some("200") {
        return Err(bad(&format!("printer answered: {}", h.status)));
    }
    Ok(match (h.chunked, h.length) {
        (true, _) => http::whole(Chunked::new(r)),
        (false, Some(n)) => http::whole(Exact { r, left: n }),
        (false, None) => http::whole(r),
    })
}

/// Stores a file on the printer under `name`. It does not start it. `sent` is told the bytes so far, and
/// ends the transfer by returning false; the service then throws away what it has.
pub fn upload(api: &Api, path: &str, fields: &[(&str, &str)], name: &str, file: &mut (impl Read + Seek), sent: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    if name.is_empty() || !name.bytes().all(|b| (b' '..=b'~').contains(&b) && b != b'"' && b != b'/' && b != b'\\') {
        return Err(bad("this name cannot be used on the printer"));
    }
    let mark = format!("PrinterBuddy{:x}", std::time::SystemTime::now().duration_since(std::time::UNIX_EPOCH).map_or(0, |d| d.as_nanos()));
    let fields: String = fields.iter().map(|(k, v)| format!("--{mark}\r\nContent-Disposition: form-data; name=\"{k}\"\r\n\r\n{v}\r\n")).collect();
    let before = format!("{fields}--{mark}\r\nContent-Disposition: form-data; name=\"file\"; filename=\"{name}\"\r\nContent-Type: application/octet-stream\r\n\r\n");
    let after = format!("\r\n--{mark}--\r\n");
    hand_over(api, &format!("POST {path} HTTP/1.1\r\n{}Content-Type: multipart/form-data; boundary={mark}\r\n", api.headers()), &before, &after, file, sent)
}

/// Sends a file between two pieces of text, after a head that only lacks the length.
pub(crate) fn hand_over(api: &Api, head: &str, before: &str, after: &str, file: &mut (impl Read + Seek), sent: &mut dyn FnMut(u64) -> bool) -> io::Result<()> {
    let total = file.seek(io::SeekFrom::End(0))?;
    if total == 0 {
        return Err(bad("the file is empty"));
    }
    file.rewind()?;
    let mut s = connect(&api.host, api.port)?;
    s.set_write_timeout(Some(Duration::from_secs(60)))?;
    s.set_read_timeout(Some(FILED))?;
    s.write_all(format!("{head}Content-Length: {}\r\n\r\n{before}", before.len() as u64 + total + after.len() as u64).as_bytes())?;
    let (mut part, mut at) = (vec![0; 256 * 1024], 0);
    let mut cut = false;
    while at < total && !cut {
        if !sent(at) {
            return Err(bad(crate::http::CANCELLED));
        }
        let n = (total - at).min(part.len() as u64) as usize;
        file.read_exact(&mut part[..n])?;
        // A refusal can come before the end. It is read below.
        cut = s.write_all(&part[..n]).is_err();
        at += n as u64;
    }
    if !cut {
        cut = s.write_all(after.as_bytes()).is_err();
    }
    match read(&mut BufReader::new(s), FILED * 2).map_err(|f| bad(&f.words()))?.said {
        // Moonraker tells the size that it stored.
        Ok(v) if v["item"]["size"].as_u64().is_none_or(|n| n == total) && !cut => {}
        Ok(_) => return Err(bad("the file did not arrive complete")),
        Err(f) => return Err(bad(&f.words())),
    }
    sent(total);
    Ok(())
}
