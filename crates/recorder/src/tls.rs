//! Encrypted connections to Bambu Lab's printers.
//!
//! The printer shows a certificate that Bambu Lab has signed, with the printer's serial number as its name.
//! There is no address in it, so the usual check of web browsers cannot be used. This one accepts only
//! certificates that lead to one of Bambu Lab's own, and then compares the serial number. The access code
//! is therefore never given to another device that merely has the printer's address.
use crate::http::{bad, connect};
use base64::prelude::{Engine as _, BASE64_STANDARD as BASE64};
use ring::signature::{self as sign, UnparsedPublicKey, VerificationAlgorithm};
use rustls::client::danger::{HandshakeSignatureValid, ServerCertVerified, ServerCertVerifier};
use rustls::pki_types::{CertificateDer, ServerName, UnixTime};
use rustls::{CertificateError, ClientConfig, ClientConnection, DigitallySignedStruct, Error, SignatureScheme as Scheme, StreamOwned};
use std::io;
use std::net::TcpStream;
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, Instant};

const MAKERS: &str = include_str!("../certs/bambu_lab.pem");
pub type Stream = StreamOwned<ClientConnection, TcpStream>;

/// For the tests of this app: a certificate to trust as well, and the ports of a stand-in.
#[doc(hidden)]
#[derive(Debug, Clone)]
pub struct Testing {
    pub maker: Vec<u8>,
    pub mqtt: u16,
    pub files: u16,
    pub camera: u16,
}
#[doc(hidden)]
pub static TESTING: OnceLock<Testing> = OnceLock::new();

/// One value of a certificate: its kind, its content, all of it, and what follows.
struct Item<'a> {
    tag: u8,
    is: &'a [u8],
    whole: &'a [u8],
    rest: &'a [u8],
}

fn item(d: &[u8]) -> Option<Item<'_>> {
    let (tag, first) = (*d.first()?, *d.get(1)?);
    let (head, n) = if first < 0x80 {
        (2, first as usize)
    } else {
        let more = (first & 0x7F) as usize;
        if !(1..=3).contains(&more) {
            return None;
        }
        (2 + more, d.get(2..2 + more)?.iter().fold(0, |n, b| n << 8 | *b as usize))
    };
    Some(Item { tag, is: d.get(head..head + n)?, whole: &d[..head + n], rest: &d[head + n..] })
}

/// The next value, which has to be of this kind.
fn take<'a>(d: &mut &'a [u8], tag: u8) -> Option<Item<'a>> {
    let i = item(d).filter(|i| i.tag == tag)?;
    *d = i.rest;
    Some(i)
}

const SEQUENCE: u8 = 0x30;
const OID: u8 = 6;

/// What this check needs of a certificate.
struct Cert<'a> {
    signed: &'a [u8],
    issuer: &'a [u8],
    subject: &'a [u8],
    /// Seconds since 1970.
    from: i64,
    until: i64,
    key: Key<'a>,
    how: &'a [u8],
    signature: &'a [u8],
    /// It may sign others.
    maker: bool,
}

#[derive(Clone, Copy)]
enum Key<'a> {
    Rsa(&'a [u8]),
    P256(&'a [u8]),
    P384(&'a [u8]),
}

fn time(d: &mut &[u8]) -> Option<i64> {
    let i = item(d)?;
    *d = i.rest;
    let s = std::str::from_utf8(i.is).ok()?;
    let s = match i.tag {
        // Two digits for the year: 50 to 99 are of the last century.
        0x17 => format!("{}{s}", if s.get(..2)? < "50" { "20" } else { "19" }),
        0x18 => s.to_string(),
        _ => return None,
    };
    Some(chrono::NaiveDateTime::parse_from_str(&s, "%Y%m%d%H%M%SZ").ok()?.and_utc().timestamp())
}

/// A string of bits that are whole bytes.
fn bits(i: Item<'_>) -> Option<&[u8]> {
    i.is.split_first().filter(|(unused, _)| **unused == 0).map(|x| x.1)
}

fn key(mut d: &[u8]) -> Option<Key<'_>> {
    let mut kind = take(&mut d, SEQUENCE)?.is;
    let is = bits(take(&mut d, 3)?)?;
    match take(&mut kind, OID)?.is {
        b"\x2a\x86\x48\x86\xf7\x0d\x01\x01\x01" => Some(Key::Rsa(is)),
        b"\x2a\x86\x48\xce\x3d\x02\x01" => match take(&mut kind, OID)?.is {
            b"\x2a\x86\x48\xce\x3d\x03\x01\x07" => Some(Key::P256(is)),
            b"\x2b\x81\x04\x00\x22" => Some(Key::P384(is)),
            _ => None,
        },
        _ => None,
    }
}

/// Do the extensions say that it may sign others?
fn may_sign(mut d: &[u8]) -> Option<bool> {
    let mut all = take(&mut d, SEQUENCE)?.is;
    while !all.is_empty() {
        let mut one = take(&mut all, SEQUENCE)?.is;
        if take(&mut one, OID)?.is == b"\x55\x1d\x13" {
            // A mark that this one matters can come before the content.
            let _ = take(&mut one, 1);
            let mut about = take(&mut take(&mut one, 4)?.is, SEQUENCE)?.is;
            return Some(take(&mut about, 1).is_some_and(|b| b.is != [0]));
        }
    }
    Some(false)
}

impl<'a> Cert<'a> {
    fn read(d: &'a [u8]) -> Option<Cert<'a>> {
        let mut all = item(d).filter(|i| i.tag == SEQUENCE && i.rest.is_empty())?.is;
        let body = take(&mut all, SEQUENCE)?;
        let how = take(&mut take(&mut all, SEQUENCE)?.is, OID)?.is;
        let signature = bits(take(&mut all, 3)?)?;
        let mut d = body.is;
        // The first version of the format has neither a number nor extensions.
        let _ = take(&mut d, 0xA0);
        take(&mut d, 2)?;
        take(&mut d, SEQUENCE)?;
        let issuer = take(&mut d, SEQUENCE)?.is;
        let mut when = take(&mut d, SEQUENCE)?.is;
        let (from, until) = (time(&mut when)?, time(&mut when)?);
        let subject = take(&mut d, SEQUENCE)?.is;
        let key = key(take(&mut d, SEQUENCE)?.is)?;
        let mut maker = false;
        while !d.is_empty() {
            let i = item(d)?;
            d = i.rest;
            if i.tag == 0xA3 {
                maker = may_sign(i.is)?;
            }
        }
        Some(Cert { signed: body.whole, issuer, subject, from, until, key, how, signature, maker })
    }

    /// The name of its owner: for a printer, the serial number.
    fn name(&self) -> Option<String> {
        let mut all = self.subject;
        while let Some(set) = take(&mut all, 0x31) {
            let mut one = take(&mut { set.is }, SEQUENCE)?.is;
            if take(&mut one, OID)?.is == b"\x55\x04\x03" {
                return String::from_utf8(item(one)?.is.to_vec()).ok().filter(|n| !n.is_empty());
            }
        }
        None
    }

    fn signed_by(&self, by: Key<'_>) -> bool {
        let scheme = match (self.how, by) {
            (b"\x2a\x86\x48\x86\xf7\x0d\x01\x01\x0b", _) => Scheme::RSA_PKCS1_SHA256,
            (b"\x2a\x86\x48\x86\xf7\x0d\x01\x01\x0c", _) => Scheme::RSA_PKCS1_SHA384,
            (b"\x2a\x86\x48\x86\xf7\x0d\x01\x01\x0d", _) => Scheme::RSA_PKCS1_SHA512,
            (b"\x2a\x86\x48\xce\x3d\x04\x03\x02", _) => Scheme::ECDSA_NISTP256_SHA256,
            (b"\x2a\x86\x48\xce\x3d\x04\x03\x03", _) => Scheme::ECDSA_NISTP384_SHA384,
            _ => return false,
        };
        genuine(by, scheme, self.signed, self.signature)
    }
}

fn genuine(key: Key<'_>, scheme: Scheme, what: &[u8], signature: &[u8]) -> bool {
    let (how, key): (&'static dyn VerificationAlgorithm, &[u8]) = match (key, scheme) {
        (Key::Rsa(k), Scheme::RSA_PKCS1_SHA256) => (&sign::RSA_PKCS1_2048_8192_SHA256, k),
        (Key::Rsa(k), Scheme::RSA_PKCS1_SHA384) => (&sign::RSA_PKCS1_2048_8192_SHA384, k),
        (Key::Rsa(k), Scheme::RSA_PKCS1_SHA512) => (&sign::RSA_PKCS1_2048_8192_SHA512, k),
        (Key::Rsa(k), Scheme::RSA_PSS_SHA256) => (&sign::RSA_PSS_2048_8192_SHA256, k),
        (Key::Rsa(k), Scheme::RSA_PSS_SHA384) => (&sign::RSA_PSS_2048_8192_SHA384, k),
        (Key::Rsa(k), Scheme::RSA_PSS_SHA512) => (&sign::RSA_PSS_2048_8192_SHA512, k),
        (Key::P256(k), Scheme::ECDSA_NISTP256_SHA256) => (&sign::ECDSA_P256_SHA256_ASN1, k),
        (Key::P256(k), Scheme::ECDSA_NISTP384_SHA384) => (&sign::ECDSA_P256_SHA384_ASN1, k),
        (Key::P384(k), Scheme::ECDSA_NISTP256_SHA256) => (&sign::ECDSA_P384_SHA256_ASN1, k),
        (Key::P384(k), Scheme::ECDSA_NISTP384_SHA384) => (&sign::ECDSA_P384_SHA384_ASN1, k),
        _ => return false,
    };
    UnparsedPublicKey::new(how, key).verify(what, signature).is_ok()
}

fn makers() -> &'static Vec<Vec<u8>> {
    static ALL: OnceLock<Vec<Vec<u8>>> = OnceLock::new();
    ALL.get_or_init(|| {
        let text = MAKERS.split("-----BEGIN CERTIFICATE-----").skip(1).filter_map(|p| p.split_once("-----END"));
        let mut all: Vec<Vec<u8>> = text.filter_map(|(b, _)| BASE64.decode(b.split_whitespace().collect::<String>()).ok()).collect();
        all.extend(TESTING.get().map(|t| t.maker.clone()));
        all
    })
}

/// The serial number in a certificate that leads to one of these makers.
fn owner(shown: &[u8], between: &[&[u8]], makers: &[Vec<u8>], now: i64) -> Option<String> {
    let good = |c: &Cert| c.from <= now && now <= c.until;
    let makers: Vec<Cert> = makers.iter().filter_map(|m| Cert::read(m)).filter(|m| good(m)).collect();
    let between: Vec<Cert> = between.iter().filter_map(|m| Cert::read(m)).filter(|m| m.maker && good(m)).collect();
    let first = Cert::read(shown).filter(good)?;
    let mut now = &first;
    // Longer chains than this are not in use.
    for _ in 0..4 {
        if makers.iter().any(|m| m.subject == now.issuer && now.signed_by(m.key)) {
            return first.name();
        }
        now = between.iter().find(|m| m.subject == now.issuer && now.signed_by(m.key))?;
    }
    None
}

#[derive(Debug)]
struct Check {
    /// The printer that has to answer, or whichever it is.
    serial: Option<String>,
    seen: Mutex<Option<String>>,
}

impl ServerCertVerifier for Check {
    fn verify_server_cert(&self, shown: &CertificateDer<'_>, between: &[CertificateDer<'_>], _: &ServerName<'_>, _: &[u8], now: UnixTime) -> Result<ServerCertVerified, Error> {
        let between: Vec<&[u8]> = between.iter().take(8).map(|c| c.as_ref()).collect();
        let name = owner(shown, &between, makers(), now.as_secs() as i64).ok_or(Error::InvalidCertificate(CertificateError::UnknownIssuer))?;
        if self.serial.as_ref().is_some_and(|s| *s != name) {
            return Err(Error::InvalidCertificate(CertificateError::NotValidForName));
        }
        *self.seen.lock().unwrap_or_else(|p| p.into_inner()) = Some(name);
        Ok(ServerCertVerified::assertion())
    }

    fn verify_tls12_signature(&self, what: &[u8], cert: &CertificateDer<'_>, by: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        let good = Cert::read(cert).is_some_and(|c| genuine(c.key, by.scheme, what, by.signature()));
        good.then(HandshakeSignatureValid::assertion).ok_or(Error::InvalidCertificate(CertificateError::BadSignature))
    }

    fn verify_tls13_signature(&self, what: &[u8], cert: &CertificateDer<'_>, by: &DigitallySignedStruct) -> Result<HandshakeSignatureValid, Error> {
        // This version does not allow the old kind any more.
        if matches!(by.scheme, Scheme::RSA_PKCS1_SHA256 | Scheme::RSA_PKCS1_SHA384 | Scheme::RSA_PKCS1_SHA512) {
            return Err(Error::InvalidCertificate(CertificateError::BadSignature));
        }
        self.verify_tls12_signature(what, cert, by)
    }

    fn supported_verify_schemes(&self) -> Vec<Scheme> {
        vec![Scheme::ECDSA_NISTP256_SHA256, Scheme::ECDSA_NISTP384_SHA384, Scheme::RSA_PSS_SHA256, Scheme::RSA_PSS_SHA384, Scheme::RSA_PSS_SHA512, Scheme::RSA_PKCS1_SHA256, Scheme::RSA_PKCS1_SHA384, Scheme::RSA_PKCS1_SHA512]
    }
}

/// Opens connections to one printer. Those after the first go on with what was agreed in the first, which
/// some printers ask for when they hand over a file.
#[derive(Clone)]
pub struct Door {
    host: String,
    config: Arc<ClientConfig>,
    check: Arc<Check>,
}

impl Door {
    /// Without a serial number, any printer of Bambu Lab is good.
    // Its successor needs a second build system for Windows. What it lacks protects against computers of the future.
    #[allow(deprecated)]
    pub fn new(host: &str, serial: Option<&str>) -> Door {
        let check = Arc::new(Check { serial: serial.map(str::to_string), seen: Mutex::default() });
        let config = ClientConfig::builder_with_provider(Arc::new(rustls::crypto::ring::default_provider()))
            .with_safe_default_protocol_versions().expect("the versions are built in")
            .dangerous().with_custom_certificate_verifier(check.clone()).with_no_client_auth();
        Door { host: host.into(), config: Arc::new(config), check }
    }

    /// The printer that has answered.
    pub fn serial(&self) -> Option<String> {
        self.check.seen.lock().unwrap_or_else(|p| p.into_inner()).clone()
    }

    pub fn open(&self, port: u16) -> io::Result<Stream> {
        self.over(connect(&self.host, port)?)
    }

    pub fn over(&self, mut s: TcpStream) -> io::Result<Stream> {
        // The certificate names the printer by its serial number, and so does the question for it.
        let name = self.check.serial.clone().and_then(|n| ServerName::try_from(n).ok()).unwrap_or(ServerName::IpAddress(s.peer_addr()?.ip().into()));
        let mut c = ClientConnection::new(self.config.clone(), name).map_err(|e| bad(&e.to_string()))?;
        let until = Instant::now() + Duration::from_secs(20);
        while c.is_handshaking() {
            // One step at a time, so that a device that answers byte by byte cannot hold this app.
            step(&mut c, &mut s, until).map_err(|e| match e.get_ref().and_then(|x| x.downcast_ref::<Error>()) {
                Some(Error::InvalidCertificate(CertificateError::NotValidForName)) => bad("another printer answers at this address"),
                Some(Error::InvalidCertificate(_)) => bad("the device at this address cannot prove that it is a printer of Bambu Lab"),
                _ => e,
            })?;
        }
        Ok(StreamOwned::new(c, s))
    }
}

fn step(c: &mut ClientConnection, s: &mut TcpStream, until: Instant) -> io::Result<()> {
    if Instant::now() > until {
        return Err(io::ErrorKind::TimedOut.into());
    }
    while c.wants_write() {
        c.write_tls(s)?;
    }
    if c.is_handshaking() && c.wants_read() {
        if c.read_tls(s)? == 0 {
            return Err(io::ErrorKind::UnexpectedEof.into());
        }
        let r = c.process_new_packets();
        if let Err(e) = r {
            // Tells the other side why.
            let _ = c.write_tls(s);
            return Err(io::Error::new(io::ErrorKind::InvalidData, e));
        }
    }
    // What belongs to the last step goes out too.
    while c.wants_write() {
        c.write_tls(s)?;
    }
    Ok(())
}

/// How long a read waits.
pub fn patience(s: &Stream, d: Duration) -> io::Result<()> {
    s.sock.set_read_timeout(Some(d))
}

#[cfg(test)]
mod tests {
    use super::*;
    use rcgen::{BasicConstraints, CertificateParams, DnType, IsCa, Issuer, KeyPair, PKCS_ECDSA_P256_SHA256, PKCS_ECDSA_P384_SHA384};

    const NOW: i64 = 1_800_000_000;

    fn params(name: &str, ca: bool) -> CertificateParams {
        let mut p = CertificateParams::new(vec![]).unwrap();
        p.distinguished_name.push(DnType::OrganizationName, "Sample");
        p.distinguished_name.push(DnType::CommonName, name);
        if ca {
            p.is_ca = IsCa::Ca(BasicConstraints::Unconstrained);
        }
        p
    }

    #[test]
    fn the_makers_own_certificates_are_readable() {
        assert_eq!(makers().len(), 5);
        for m in makers() {
            let c = Cert::read(m).unwrap();
            assert!(c.maker && c.until > NOW && c.name().unwrap().starts_with("BBL CA"));
            assert!(makers().iter().filter_map(|m| Cert::read(m)).any(|by| by.subject == c.issuer && c.signed_by(by.key)));
        }
    }

    #[test]
    fn only_a_chain_to_a_maker_is_accepted() {
        let (root_key, mid_key, key) = (KeyPair::generate_for(&PKCS_ECDSA_P384_SHA384).unwrap(), KeyPair::generate_for(&PKCS_ECDSA_P256_SHA256).unwrap(), KeyPair::generate().unwrap());
        let root = params("Root", true).self_signed(&root_key).unwrap();
        let by_root = Issuer::new(params("Root", true), &root_key);
        let mid = params("Middle", true).signed_by(&mid_key, &by_root).unwrap();
        let direct = params("SERIAL1", false).signed_by(&key, &by_root).unwrap();
        let far = params("SERIAL2", false).signed_by(&key, &Issuer::new(params("Middle", true), &mid_key)).unwrap();
        let root = vec![root.der().to_vec()];
        let ask = |c: &rcgen::Certificate, between: &[&[u8]]| owner(c.der(), between, &root, NOW);
        assert_eq!(ask(&direct, &[]).as_deref(), Some("SERIAL1"));
        assert_eq!(ask(&far, &[]), None);
        assert_eq!(ask(&far, &[mid.der()]).as_deref(), Some("SERIAL2"));
        // A printer must not vouch for another device.
        let forged = params("SERIAL3", false).signed_by(&mid_key, &Issuer::new(params("SERIAL1", false), &key)).unwrap();
        assert_eq!(ask(&forged, &[direct.der()]), None);
        // The same name with another key.
        let own = params("SERIAL1", false).signed_by(&key, &Issuer::new(params("Root", true), &mid_key)).unwrap();
        assert_eq!(ask(&own, &[]), None);
        assert_eq!(owner(direct.der(), &[], &root, 5_000_000_000_000), None, "too old");
        // Damaged ones are refused, and nothing breaks.
        let whole = direct.der().to_vec();
        for n in 0..whole.len() {
            assert_eq!(owner(&whole[..n], &[], &root, NOW), None);
            let mut one = whole.clone();
            one[n] ^= 0x55;
            assert_eq!(owner(&one, &[], &root, NOW), None, "byte {n}");
        }
    }
}
