"""Publishing a version of the app. Run it from the repository's root; docs/RELEASING.md tells the whole way.

  python3 tools/release.py version 0.3.0     writes the version into every file that names it
  python3 tools/release.py check [v0.3.0]    is everything ready for that version?
  python3 tools/release.py pack SETUP.exe    signs the installer and makes the files for the page on GitHub

`pack` needs the private key in TAURI_SIGNING_PRIVATE_KEY (or TAURI_SIGNING_PRIVATE_KEY_PATH) and its password in
TAURI_SIGNING_PRIVATE_KEY_PASSWORD. The key is never written anywhere and must never be in the repository.
"""
import datetime
import json
import os
import re
import shutil
import subprocess
import sys
from pathlib import Path

ROOT = Path(__file__).resolve().parent.parent
OUT = ROOT / "release"
FILES = ["app/package.json", "app/package-lock.json", "app/src-tauri/tauri.conf.json", "app/src-tauri/Cargo.toml", "crates/core/Cargo.toml"]
VERSION = re.compile(r'(?m)^(\s*"version": "|version = ")(\d+\.\d+\.\d+)(")')
REPOSITORY = re.compile(r"https://github\.com/[\w.-]+/[\w.-]+")


def read(name):
    return (ROOT / name).read_text(encoding="utf-8")


def versions():
    """The first version in a file is its own; the lock file has it twice."""
    return {f"{n} {i + 1}": m[2] for n in FILES for i, m in enumerate(list(VERSION.finditer(read(n)))[: 2 if "lock" in n else 1])}


def notes(version):
    for part in re.split(r"(?m)^## ", read("CHANGELOG.md"))[1:]:
        head, _, body = part.partition("\n")
        if head.split()[:1] == [version]:
            return body.strip()
    return ""


def set_version(version):
    if not re.fullmatch(r"\d+\.\d+\.\d+", version):
        sys.exit("Give a version such as 0.3.0")
    for n in FILES:
        text = VERSION.sub(lambda m: m[1] + version + m[3], read(n), count=2 if "lock" in n else 1)
        (ROOT / n).write_text(text, encoding="utf-8", newline="\n")
    print(f"version {version}; now write what is new in CHANGELOG.md")


def check(tag=None):
    bad, all_ = [], versions()
    version = all_["app/package.json 1"]
    bad += [f"{n} says {v}, not {version}" for n, v in all_.items() if v != version]
    if tag and tag != f"v{version}":
        bad.append(f"the tag is {tag}, but the files say {version}")
    if not notes(version):
        bad.append(f"CHANGELOG.md has no part for {version}")
    home = json.loads(read("publish.json"))
    if not REPOSITORY.fullmatch(home["repository"]):
        bad.append("publish.json: repository is not an address such as https://github.com/name/printer-buddy")
    if not home["update_key"]:
        bad.append("publish.json: update_key is empty")
    # On GitHub: a copy made by somebody else must not offer itself as this one.
    here = os.environ.get("GITHUB_REPOSITORY")
    if here and home["repository"].lower() != f"https://github.com/{here}".lower():
        bad.append(f"publish.json names {home['repository'] or 'no repository'}, but this is {here}")
    if bad:
        sys.exit("Not ready:\n- " + "\n- ".join(bad))
    print(f"ready to publish {version}")
    return version, home


def pack(setup):
    version, home = check()
    setup = Path(setup).resolve()
    if version not in setup.name:
        sys.exit(f"{setup.name} is not version {version}")
    if OUT.exists() and any(OUT.iterdir()):
        sys.exit("The folder release is not empty. Move its files away first.")
    OUT.mkdir(exist_ok=True)
    # GitHub changes spaces in names, and the address below must be right.
    name = f"Printer-Buddy_{version}_x64-setup.exe"
    shutil.copyfile(setup, OUT / name)
    tauri = ROOT / "app/node_modules/@tauri-apps/cli/tauri.js"
    done = subprocess.run(["node", tauri, "signer", "sign", "--app-version", version, OUT / name], cwd=ROOT / "app", capture_output=True, text=True)
    sig = OUT / f"{name}.sig"
    if done.returncode or not sig.exists():
        # Not its whole output: nothing about the key belongs in a log.
        sys.exit("The installer could not be signed. Are the key and its password set?")
    text = notes(version)
    (OUT / "latest.json").write_text(json.dumps({
        "version": version,
        "notes": text,
        "pub_date": datetime.datetime.now(datetime.timezone.utc).strftime("%Y-%m-%dT%H:%M:%SZ"),
        "platforms": {"windows-x86_64": {"signature": sig.read_text().strip(), "url": f"{home['repository']}/releases/download/v{version}/{name}"}},
    }, indent=2, ensure_ascii=False) + "\n", encoding="utf-8")
    (OUT / "notes.md").write_text(text + "\n", encoding="utf-8")
    # The key is for the signature only: what is built and started from here on does not get to see it.
    rest = {k: v for k, v in os.environ.items() if not k.startswith("TAURI_SIGNING_")}
    # A wrong key would leave everybody on the old version, so the result is checked the way the app does it.
    if subprocess.run(["cargo", "run", "-q", "-p", "buddy-core", "--example", "check_release", "--", OUT], cwd=ROOT, env=rest).returncode:
        sys.exit("The signature does not fit update_key in publish.json. Do not publish these files.")
    print("made:", *sorted(p.name for p in OUT.iterdir()))


if __name__ == "__main__":
    match sys.argv[1:]:
        case ["version", v]: set_version(v)
        case ["check", *tag] if len(tag) < 2: check(*tag)
        case ["pack", setup]: pack(setup)
        case _: sys.exit(__doc__)
