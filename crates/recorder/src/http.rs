//! Fetches a sliced file back from the printer, or brings one to it.
//!
//! The printer sends both Content-Length and chunked framing, which common HTTP libraries reject,
//! and answers nothing at all for a missing file or while it prints.
use crate::protocol::error_text;
use std::io::{self, BufRead, BufReader, Read, Seek, Write};
use std::net::{IpAddr, TcpStream, ToSocketAddrs};
use std::time::{Duration, Instant};

const TIMEOUT: Duration = Duration::from_secs(5);
/// The head of an answer, and one picture of a camera, have to be there within this time.
const WHOLE: Duration = Duration::from_secs(15);
const MANY: &str = "the answer is not one of a printer";

/// Reads until a time is over. A device that sends one byte now and then would otherwise hold this app for ever.
pub(crate) struct Until<R> {
    pub r: R,
    pub end: Instant,
}

impl<R> Until<R> {
    pub fn new(r: R, time: Duration) -> Self {
        Until { r, end: Instant::now() + time }
    }

    fn check(&self) -> io::Result<()> {
        if Instant::now() < self.end { Ok(()) } else { Err(io::ErrorKind::TimedOut.into()) }
    }
}

impl<R: Read> Read for Until<R> {
    fn read(&mut self, to: &mut [u8]) -> io::Result<usize> {
        self.check()?;
        self.r.read(to)
    }
}

impl<R: BufRead> BufRead for Until<R> {
    fn fill_buf(&mut self) -> io::Result<&[u8]> {
        self.check()?;
        self.r.fill_buf()
    }
    fn consume(&mut self, n: usize) {
        self.r.consume(n)
    }
}

/// A file from a printer: neither endless, nor so slow that it never ends.
pub(crate) fn whole(r: impl Read + Send + 'static) -> Box<dyn Read + Send> {
    Box::new(Until::new(r, Duration::from_secs(2 * 3600)).take(FILE))
}
/// More than any reader here takes.
const FILE: u64 = 4 << 30;

pub fn download(
    host: &str,
    port: u16,
    token: &str,
    file: &str,
) -> io::Result<Box<dyn Read + Send>> {
    let mut s = connect(host, port)?;
    // Sent in one piece: a simple server may read only once before it answers.
    let request = format!(
        "GET /download?X-Token={}&file_name={} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n",
        encode(token),
        encode(file)
    );
    s.write_all(request.as_bytes())?;
    let mut r = BufReader::with_capacity(64 * 1024, s);
    let h = head(&mut Until::new(&mut r, WHOLE))?;
    if h.code() != Some("200") {
        return Err(bad(&format!("printer answered: {}", h.status)));
    }
    Ok(match (h.chunked, h.length) {
        (true, _) => whole(Chunked::new(r)),
        (false, Some(n)) => whole(Exact { r, left: n }),
        (false, None) => whole(r),
    })
}

/// A printer can say that its camera is at another address. That must be one in the home network, or the app
/// could be made to call any computer, and services on this one that trust its own calls.
pub fn nearby(host: &str, port: u16, printer: &str) -> io::Result<String> {
    if host == printer {
        return Ok(host.into());
    }
    let all: Vec<IpAddr> = (host, port).to_socket_addrs().map_err(|_| io::Error::new(io::ErrorKind::NotFound, NO_NAME))?.map(|a| a.ip()).collect();
    let here = |h: &str| (h, port).to_socket_addrs().is_ok_and(|mut a| a.any(|a| a.ip().is_loopback()));
    let near = |ip: &IpAddr| match ip {
        IpAddr::V4(a) if a.is_loopback() => here(printer),
        // The last is for home networks that are joined over the internet.
        IpAddr::V4(a) => a.is_private() || a.is_link_local() || (a.octets()[0] == 100 && a.octets()[1] & 0xC0 == 64),
        IpAddr::V6(a) => a.is_unique_local() || a.is_unicast_link_local(),
    };
    // The address is given on, not the name, which could mean something else a moment later.
    all.iter().filter(|a| near(a)).min_by_key(|a| !a.is_ipv4()).map(|a| a.to_string()).ok_or_else(|| bad("the printer says that its camera is outside of the home network; the app does not go there"))
}

const NO_NAME: &str = "No device with this name was found on your network. Try its address in numbers.";

pub(crate) fn connect(host: &str, port: u16) -> io::Result<TcpStream> {
    // A name can lead to several addresses. Printers in a home network are reached by the short kind.
    let all = (host, port).to_socket_addrs().map_err(|_| io::Error::new(io::ErrorKind::NotFound, NO_NAME))?;
    let addr = all.min_by_key(|a| !a.is_ipv4()).ok_or_else(|| io::Error::new(io::ErrorKind::NotFound, NO_NAME))?;
    let s = TcpStream::connect_timeout(&addr, TIMEOUT)?;
    s.set_read_timeout(Some(TIMEOUT))?;
    s.set_write_timeout(Some(TIMEOUT))?;
    Ok(s)
}

pub(crate) struct Head {
    pub status: String,
    pub chunked: bool,
    pub length: Option<u64>,
    /// What time it is at the other side, in seconds since 1970.
    pub date: Option<i64>,
    pub close: bool,
    /// Who asks for a password, and for which kind.
    pub asks: String,
}

impl Head {
    pub fn code(&self) -> Option<&str> {
        self.status.split(' ').nth(1)
    }
}

pub(crate) fn head(r: &mut impl BufRead) -> io::Result<Head> {
    let status = head_line(r)?;
    let mut h = Head {
        close: status.starts_with("HTTP/1.0"),
        status,
        chunked: false,
        length: None,
        date: None,
        asks: String::new(),
    };
    for _ in 0..200 {
        let line = head_line(r)?;
        if line.is_empty() {
            return Ok(h);
        }
        if let Some((k, v)) = line.split_once(':') {
            let (raw, v) = (v.trim(), v.trim().to_ascii_lowercase());
            match k.trim().to_ascii_lowercase().as_str() {
                "transfer-encoding" => h.chunked = v.contains("chunked"),
                "date" => h.date = chrono::DateTime::parse_from_rfc2822(raw).ok().map(|d| d.timestamp()),
                "content-length" => h.length = v.parse().ok(),
                "connection" => h.close = v == "close",
                "www-authenticate" => h.asks = raw.into(),
                _ => {}
            }
        }
    }
    Err(bad(MANY))
}

/// A camera picture is far smaller than this.
const PICTURE: usize = 8 << 20;

/// Where the Centauri Carbon 2 has its camera.
pub const STREAM: &str = "/?action=stream";

/// Reads the pictures of a camera, one JPEG after the other, until `show` returns false.
pub fn camera(host: &str, port: u16, path: &str, show: &mut dyn FnMut(Vec<u8>) -> bool) -> io::Result<()> {
    let mut s = connect(host, port)?;
    s.write_all(format!("GET {path} HTTP/1.1\r\nHost: {host}\r\nConnection: close\r\n\r\n").as_bytes())?;
    let mut r = BufReader::with_capacity(64 * 1024, s);
    let h = head(&mut Until::new(&mut r, WHOLE))?;
    if h.code() != Some("200") {
        return Err(bad(&format!("the camera answered: {}", h.status)));
    }
    if h.chunked {
        pictures(&mut BufReader::with_capacity(64 * 1024, Chunked::new(r)), show)
    } else {
        pictures(&mut r, show)
    }
}

fn pictures(all: &mut impl BufRead, show: &mut dyn FnMut(Vec<u8>) -> bool) -> io::Result<()> {
    loop {
        let r = &mut Until::new(&mut *all, WHOLE);
        // A line with the boundary, headers, and an empty line. Empty lines before that belong to the last picture.
        let (mut length, mut begun) = (None, false);
        loop {
            let line = head_line(r)?;
            if line.is_empty() {
                if begun {
                    break;
                }
                continue;
            }
            begun = true;
            if let Some((k, v)) = line.split_once(':') {
                if k.trim().eq_ignore_ascii_case("content-length") {
                    length = v.trim().parse::<usize>().ok();
                }
            }
        }
        let mut jpeg = Vec::new();
        match length {
            Some(n) if n > PICTURE => return Err(bad("the camera sent something that is not a picture")),
            Some(n) => {
                jpeg.resize(n, 0);
                r.read_exact(&mut jpeg)?;
            }
            // Without a length, a picture ends with its own end mark.
            None => while !jpeg.ends_with(&[0xff, 0xd9]) {
                if r.by_ref().take(PICTURE as u64).read_until(0xd9, &mut jpeg)? == 0 {
                    return Err(io::ErrorKind::UnexpectedEof.into());
                }
                if jpeg.len() > PICTURE {
                    return Err(bad("the camera sent something that is not a picture"));
                }
            },
        }
        if !jpeg.starts_with(&[0xff, 0xd8]) {
            return Err(bad("the camera sent something that is not a picture"));
        }
        if !show(jpeg) {
            return Ok(());
        }
    }
}

/// The printer takes a file in parts of this size.
const PART: usize = 1024 * 1024;
/// Checking the whole file at the end takes the printer a while.
const PATIENCE: Duration = Duration::from_secs(60);
pub const CANCELLED: &str = "cancelled";

/// Stores a file on the printer under `name`, which must be plain ASCII. `sent` is told the number of
/// bytes that have arrived, and ends the transfer by returning false.
pub fn upload(
    (host, port): (&str, u16),
    token: &str,
    name: &str,
    file: &mut (impl Read + Seek),
    sent: &mut dyn FnMut(u64) -> bool,
) -> io::Result<()> {
    if name.is_empty() || !name.bytes().all(|b| (b' '..=b'~').contains(&b)) {
        return Err(bad("this name cannot be used on the printer"));
    }
    // It goes into the head of the message, where a line break would begin another line.
    if token.chars().any(char::is_control) {
        return Err(bad(&error_text(1000)));
    }
    let mut part = vec![0; PART];
    let (mut sum, mut total) = (md5::Context::new(), 0);
    file.rewind()?;
    loop {
        let n = file.read(&mut part)?;
        if n == 0 {
            break;
        }
        sum.consume(&part[..n]);
        total += n as u64;
    }
    if total == 0 {
        return Err(bad("the file is empty"));
    }
    let sum = format!("{:x}", sum.finalize());
    file.rewind()?;
    let (mut at, mut link) = (0, None);
    while at < total {
        if !sent(at) {
            return Err(bad(CANCELLED));
        }
        let n = (total - at).min(PART as u64) as usize;
        // Fails if the file became shorter; a change inside is noticed by the printer.
        file.read_exact(&mut part[..n])?;
        let mut r = match link.take() {
            Some(r) => r,
            None => {
                let s = connect(host, port)?;
                s.set_read_timeout(Some(PATIENCE))?;
                s.set_write_timeout(Some(PATIENCE))?;
                BufReader::new(s)
            }
        };
        let head_text = format!(
            "PUT /upload HTTP/1.1\r\nHost: {host}\r\nUser-Agent: PrinterBuddy\r\nAccept: application/json\r\n\
             Content-Type: application/octet-stream\r\nContent-Length: {n}\r\nContent-Range: bytes {at}-{}/{total}\r\n\
             X-File-Name: {name}\r\nX-File-MD5: {sum}\r\nX-Token: {token}\r\n\r\n",
            at + n as u64 - 1
        );
        r.get_mut().write_all(head_text.as_bytes())?;
        r.get_mut().write_all(&part[..n])?;
        let mut body = String::new();
        // After the last part the printer checks the whole file, which takes a while, but not for ever.
        let a = &mut Until::new(&mut r, PATIENCE * 3);
        let h = head(a)?;
        let ended = match (h.chunked, h.length) {
            (true, _) => {
                Chunked::new(&mut *a).take(65_536).read_to_string(&mut body)?;
                // The empty line after the last chunk.
                head_line(a).is_err()
            }
            (false, Some(n)) => {
                Exact { r: &mut *a, left: n.min(65_536) }.read_to_string(&mut body)?;
                false
            }
            (false, None) => {
                a.take(65_536).read_to_string(&mut body)?;
                true
            }
        };
        match h.code() {
            Some("200") => {}
            Some("401" | "403") => return Err(bad(&error_text(1000))),
            Some("429") => return Err(bad(&error_text(1009))),
            _ => return Err(bad(&format!("it answered: {}", h.status))),
        }
        let answer = serde_json::from_str::<serde_json::Value>(&body).ok();
        match answer.and_then(|v| v["error_code"].as_i64()) {
            Some(0) => {}
            Some(code) => return Err(bad(&error_text(code))),
            None => return Err(bad("it gave no clear answer to the file")),
        }
        at += n as u64;
        if !h.close && !ended {
            link = Some(r);
        }
    }
    sent(total);
    Ok(())
}

pub(crate) fn bad(m: &str) -> io::Error {
    io::Error::new(io::ErrorKind::InvalidData, m.to_string())
}

pub(crate) fn head_line(r: &mut impl BufRead) -> io::Result<String> {
    let mut line = Vec::new();
    r.by_ref().take(8192).read_until(b'\n', &mut line)?;
    if line.last() != Some(&b'\n') {
        return Err(io::ErrorKind::UnexpectedEof.into());
    }
    Ok(String::from_utf8_lossy(&line).trim_end().to_string())
}

pub(crate) fn encode(s: &str) -> String {
    s.bytes()
        .map(|b| match b {
            b'A'..=b'Z' | b'a'..=b'z' | b'0'..=b'9' | b'-' | b'.' | b'_' | b'~' => {
                (b as char).to_string()
            }
            _ => format!("%{b:02X}"),
        })
        .collect()
}

/// A body with a known length; ending early is an error, not a short file.
pub(crate) struct Exact<R> {
    pub r: R,
    pub left: u64,
}

impl<R: Read> Read for Exact<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.left == 0 || buf.is_empty() {
            return Ok(0);
        }
        let n = buf.len().min(self.left as usize);
        let n = self.r.read(&mut buf[..n])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

pub(crate) struct Chunked<R> {
    r: R,
    left: u64,
    first: bool,
    done: bool,
}

impl<R> Chunked<R> {
    pub fn new(r: R) -> Self {
        Chunked { r, left: 0, first: true, done: false }
    }
}

impl<R: BufRead> Read for Chunked<R> {
    fn read(&mut self, buf: &mut [u8]) -> io::Result<usize> {
        if self.done || buf.is_empty() {
            return Ok(0);
        }
        if self.left == 0 {
            if !self.first {
                head_line(&mut self.r)?; // line end after the previous chunk
            }
            self.first = false;
            let size = head_line(&mut self.r)?;
            let size = size.split(';').next().unwrap_or("").trim();
            self.left = u64::from_str_radix(size, 16).map_err(|_| bad("bad chunk size"))?;
            if self.left == 0 {
                self.done = true;
                return Ok(0);
            }
        }
        let n = buf.len().min(self.left as usize);
        let n = self.r.read(&mut buf[..n])?;
        if n == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        self.left -= n as u64;
        Ok(n)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::net::TcpListener;

    fn serve(reply: &'static [u8]) -> (u16, std::thread::JoinHandle<String>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        let h = std::thread::spawn(move || {
            let (mut s, _) = l.accept().unwrap();
            let mut b = [0; 2048];
            let n = s.read(&mut b).unwrap();
            s.write_all(reply).unwrap();
            String::from_utf8_lossy(&b[..n]).to_string()
        });
        (port, h)
    }

    fn get(reply: &'static [u8]) -> (io::Result<String>, String) {
        let (port, h) = serve(reply);
        let r = download("127.0.0.1", port, "123456", "a b+(1).gcode").and_then(|mut r| {
            let mut s = String::new();
            r.read_to_string(&mut s)?;
            Ok(s)
        });
        (r, h.join().unwrap())
    }

    #[test]
    fn a_camera_is_only_looked_for_in_the_home_network() {
        let at = |h: &str, p: &str| nearby(h, 80, p).ok();
        for h in ["192.168.1.9", "10.0.0.3", "172.20.1.1", "169.254.3.4", "100.100.1.1"] {
            assert_eq!(at(h, "192.168.1.5").as_deref(), Some(h));
        }
        for h in ["127.0.0.1", "127.9.9.9", "0.0.0.0", "8.8.8.8", "172.32.0.1", "255.255.255.255", "224.0.0.1", "localhost", "2130706433", "0x7f.1"] {
            assert_eq!(at(h, "192.168.1.5"), None, "{h}");
        }
        // The printer's own computer, also when that is this one.
        assert_eq!(at("93.184.216.34", "93.184.216.34").as_deref(), Some("93.184.216.34"));
        assert_eq!(at("127.0.0.1", "localhost").as_deref(), Some("127.0.0.1"));
    }

    #[test]
    fn a_code_with_a_line_break_is_not_sent() {
        let r = upload(("127.0.0.1", 1), "1\r\nX-File-Name: other", "a.gcode", &mut io::Cursor::new(b"G1"), &mut |_| true);
        assert!(r.unwrap_err().to_string().contains("access code"));
    }

    #[test]
    fn chunked_wins_when_both_headers_are_sent() {
        let (r, req) = get(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\nTransfer-Encoding: chunked\r\n\r\n6\r\nhello \r\n5\r\nworld\r\n0\r\n\r\n");
        assert_eq!(r.unwrap(), "hello world");
        assert!(req.contains("file_name=a%20b%2B%281%29.gcode"), "{req}");
    }

    #[test]
    fn a_cut_off_transfer_is_an_error() {
        assert!(get(b"HTTP/1.1 200 OK\r\nContent-Length: 11\r\n\r\nhello")
            .0
            .is_err());
        assert!(
            get(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n6\r\nhel")
                .0
                .is_err()
        );
        assert!(get(b"HTTP/1.1 404 Not Found\r\n\r\n").0.is_err());
    }

    #[test]
    fn pictures_with_and_without_a_length() {
        let see = |reply: &'static [u8], most: usize| {
            let (port, h) = serve(reply);
            let mut got = Vec::new();
            let r = camera("127.0.0.1", port, STREAM, &mut |j| { got.push(j); got.len() < most });
            assert!(h.join().unwrap().starts_with("GET /?action=stream HTTP/1.1\r\n"));
            (r.is_ok(), got)
        };
        let (a, b) = (b"\xff\xd8a\xd9\r\n\r\nb\xff\xd9".to_vec(), b"\xff\xd8c\xff\xd9".to_vec());
        let plain = b"HTTP/1.1 200 OK\r\nContent-Type: multipart/x-mixed-replace; boundary=--frame_boundary\r\n\r\n--frame_boundary\r\nContent-Type: image/jpeg\r\nContent-Length: 11\r\n\r\n\xff\xd8a\xd9\r\n\r\nb\xff\xd9\r\n--frame_boundary\r\nContent-Type: image/jpeg\r\n\r\n\xff\xd8c\xff\xd9\r\n";
        assert_eq!(see(plain, 2), (true, vec![a.clone(), b.clone()]));
        assert_eq!(see(plain, 1), (true, vec![a.clone()]));
        // The end of the stream is an error, because the camera never ends by itself.
        assert_eq!(see(plain, 9), (false, vec![a, b.clone()]));
        assert_eq!(see(b"HTTP/1.1 200 OK\r\nTransfer-Encoding: chunked\r\n\r\n8\r\n--x\r\nA: \r\n9\r\nb\r\n\r\n\xff\xd8c\xff\r\n1\r\n\xd9\r\n0\r\n\r\n", 1), (true, vec![b]));
        assert_eq!(see(b"HTTP/1.1 200 OK\r\n\r\n--x\r\nContent-Length: 5\r\n\r\nhello", 1), (false, vec![]));
        assert_eq!(see(b"HTTP/1.1 503 Busy\r\n\r\n", 1), (false, vec![]));
    }

    /// Answers each part with the next of `replies` and gives back what it got.
    fn take(replies: Vec<&'static str>) -> (u16, std::thread::JoinHandle<Vec<u8>>) {
        let l = TcpListener::bind("127.0.0.1:0").unwrap();
        let port = l.local_addr().unwrap().port();
        (port, std::thread::spawn(move || {
            let mut all = Vec::new();
            let mut r = None;
            for reply in replies {
                let mut c = r.take().unwrap_or_else(|| BufReader::new(l.accept().unwrap().0));
                let mut n = 0;
                loop {
                    let line = head_line(&mut c).unwrap();
                    if let Some(v) = line.strip_prefix("Content-Length: ") {
                        n = v.parse().unwrap();
                    }
                    if line.is_empty() {
                        break;
                    }
                }
                let mut b = vec![0; n];
                c.read_exact(&mut b).unwrap();
                all.extend(b);
                c.get_mut().write_all(reply.as_bytes()).unwrap();
                if !reply.contains("close") {
                    r = Some(c);
                }
            }
            all
        }))
    }

    #[test]
    fn a_file_arrives_in_parts() {
        const CLOSE: &str = "HTTP/1.1 200 OK\r\nConnection: close\r\nContent-Length: 16\r\n\r\n{\"error_code\":0}";
        const BOTH: &str = "HTTP/1.1 200 OK\r\nContent-Length: 16\r\nTransfer-Encoding: chunked\r\n\r\n10\r\n{\"error_code\":0}\r\n0\r\n\r\n";
        const BAD: &str = "HTTP/1.1 200 OK\r\nContent-Length: 19\r\n\r\n{\"error_code\":9004}";
        const DENIED: &str = "HTTP/1.1 401 Unauthorized\r\nContent-Length: 0\r\n\r\n";
        let data: Vec<u8> = (0..PART * 2 + 5).map(|i| (i % 251) as u8).collect();
        let send = |port, stop: u64| {
            let mut seen = Vec::new();
            let r = upload(("127.0.0.1", port), "123456", "a.gcode", &mut io::Cursor::new(&data), &mut |n| { seen.push(n); n < stop });
            (r.map_err(|e| e.to_string()), seen)
        };
        let (port, h) = take(vec![CLOSE, BOTH, BOTH]);
        let (r, seen) = send(port, u64::MAX);
        assert_eq!((r, h.join().unwrap() == data), (Ok(()), true));
        assert_eq!(seen, [0, PART as u64, 2 * PART as u64, data.len() as u64]);
        let (port, h) = take(vec![BOTH, BAD]);
        assert!(send(port, u64::MAX).0.unwrap_err().contains("not arrive complete"));
        h.join().unwrap();
        let (port, h) = take(vec![DENIED]);
        assert!(send(port, u64::MAX).0.unwrap_err().contains("access code"));
        h.join().unwrap();
        let (port, h) = take(vec![BOTH]);
        assert_eq!(send(port, 1).0.unwrap_err(), CANCELLED);
        h.join().unwrap();
        let name = "a\r\nX: 1";
        assert!(upload(("127.0.0.1", 1), "", name, &mut io::Cursor::new(&data), &mut |_| true).is_err());
    }
}
