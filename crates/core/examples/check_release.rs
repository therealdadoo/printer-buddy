//! Checks the files that `tools/release.py` made, the way the app does: the signature fits the key in
//! publish.json, and was made for the version that is announced.
use base64::prelude::{Engine, BASE64_STANDARD};
use minisign_verify::{PublicKey, Signature};
use serde_json::Value;
use std::path::PathBuf;

fn text(b64: &str) -> String {
    String::from_utf8(BASE64_STANDARD.decode(b64.trim()).expect("not base64")).expect("not text")
}

fn main() {
    let dir = PathBuf::from(std::env::args().nth(1).expect("which folder?"));
    let json = |p: PathBuf| serde_json::from_slice::<Value>(&std::fs::read(&p).unwrap_or_else(|e| panic!("{}: {e}", p.display()))).expect("not JSON");
    let home = json("publish.json".into());
    let latest = json(dir.join("latest.json"));
    let version = latest["version"].as_str().expect("no version");
    let key = PublicKey::decode(&text(home["update_key"].as_str().unwrap_or(""))).expect("update_key is not a key");
    for platform in ["windows-x86_64", "linux-x86_64-deb", "linux-x86_64-rpm", "linux-x86_64-appimage"] {
        let new = &latest["platforms"][platform];
        let file = new["url"].as_str().and_then(|u| u.rsplit('/').next()).unwrap_or_else(|| panic!("no address for {platform}"));
        let sig = Signature::decode(&text(new["signature"].as_str().unwrap_or(""))).expect("not a signature");
        key.verify(&std::fs::read(dir.join(file)).expect("the file is not there"), &sig, true).expect("the signature does not fit");
        assert!(sig.trusted_comment().split('\t').any(|p| p.strip_prefix("version:") == Some(version)), "the signature is not for version {version}: {}", sig.trusted_comment());
        println!("{file} is signed for version {version} with the key of publish.json");
    }
}
