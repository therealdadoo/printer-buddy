"""Writes THIRD-PARTY.md, every library in the app for Windows and Linux with its licence, and THIRD-PARTY-LICENSES.txt, the texts of
these licences, which the installer and the packages carry. Run it from the repository's root after `npm ci` in the folder app."""
import json
import re
import subprocess
from pathlib import Path

TARGETS = ["x86_64-pc-windows-gnu", "x86_64-unknown-linux-gnu"]
HEAD = """# Third-party code, models and images

`tools/third_party.py` writes this file; the parts that are not libraries are listed in that script.

## Data and pictures

| What | Where from | Licence |
|---|---|---|
| Weights of common empty reels (`crates/core/src/stock.rs`) | [SpoolmanDB](https://github.com/Donkie/SpoolmanDB), Copyright (c) 2024 Donkie, and ELEGOO's product pages | MIT; the product pages were read for facts |
| List of published firmware, read at run time | [cc2-firmwares](https://github.com/suchmememanyskill/cc2-firmwares) | nothing of it is part of this repository |
| App icon (`app/icons.mjs`), pixel printer, simulated camera pictures (`crates/recorder/tests/sim/cam*.jpg`) | drawn for this project by its own scripts | same as this project |
| Pictures in the README (`docs/pictures`) | the app itself with simulated printers and made-up files | same as this project |
| Certificates of Bambu Lab's signing authority (`crates/recorder/certs/bambu_lab.pem`), to recognise its printers | published by Bambu Lab for its own programs | facts, unchanged |
| 3D models | none: the tests make their own simple shapes | |
| Fonts | none: the app uses the fonts of the system | |

## Read for facts, no code copied

| Project | Licence |
|---|---|
| [elegoo-homeassistant](https://github.com/danielcherubini/elegoo-homeassistant) | MIT |
| [elegoo-link](https://github.com/ELEGOO-3D/elegoo-link) | Apache-2.0 |
| [Klipper](https://github.com/Klipper3d/klipper), [Moonraker](https://github.com/Arksine/moonraker) | GPL-3.0 |
| [OctoPrint](https://github.com/OctoPrint/OctoPrint) | AGPL-3.0 |
| [PrusaLink's interface description](https://github.com/prusa3d/Prusa-Link-Web), [Prusa-Firmware-Buddy](https://github.com/prusa3d/Prusa-Firmware-Buddy) | AGPL-3.0, GPL-3.0 |
| [OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI) | no licence file found |

"""


def cell(x):
    return (x or "").replace("|", "/")


def texts(folder, licence):
    """The licence files of a library. Where one of several can be chosen, the MIT licence is, because it is the shortest."""
    files = [p for p in sorted(Path(folder).iterdir()) if p.is_file() and re.match(r"(?i)(licen[cs]e|copying|notice|unlicense)", p.name)]
    mit = [p for p in files if "mit" in p.name.lower()]
    chosen = mit if mit and re.search(r"MIT", licence) and " AND " not in licence else files
    return [p.read_text(encoding="utf-8", errors="replace").strip() for p in chosen]


def licences(libraries):
    """Every text once, under the names of all libraries that come with it."""
    by, none = {}, []
    for name, licence, folder in libraries:
        found = texts(folder, licence)
        for text in found:
            key = " ".join(text.split())
            by.setdefault(key, (text, []))[1].append(name)
        if not found:
            none.append(f"{name}: {licence}")
    line = "=" * 78
    out = ["Licences of the libraries in Printer Buddy\n\nPrinter Buddy itself is under the Apache License 2.0, see LICENSE. tools/third_party.py writes this file.\n",
           "It also holds SQLite, which is in the public domain, the standard library of Rust (MIT or Apache-2.0), parts of the\nruntimes of GCC (GPL with the GCC Runtime Library Exception) and mingw-w64, and Microsoft's WebView2 loader (BSD-3-Clause).\nThe source of the libraries under MPL-2.0 is at the addresses in THIRD-PARTY.md.\n"
           "\nThe AppImage for Linux also holds unchanged libraries of Ubuntu 22.04 that the window needs, such as WebKitGTK, GTK and GLib\n(LGPL and others). Their source and licences are at https://packages.ubuntu.com/source/jammy/.\n"]
    out += [f"\n{line}\n{', '.join(sorted(names))}\n{line}\n\n{text}\n" for text, names in sorted(by.values(), key=lambda v: sorted(v[1]))]
    out.append(f"\n{line}\nThese come without a text of their own, and name only their licence\n{line}\n\n" + "\n".join(sorted(none)) + "\n")
    return "".join(out)


def main():
    tree = "".join(subprocess.run(["cargo", "tree", "-p", "printer-buddy", "--target", t, "-e", "normal", "--prefix", "none", "-f", "{p}\t{l}\t{r}"], capture_output=True, text=True, check=True).stdout for t in TARGETS)
    rust = set()
    for line in tree.splitlines():
        name, licence, link = (line.replace(" (*)", "").split("\t") + ["", ""])[:3]
        if "(/" not in name:
            rust.add((name.replace(" (proc-macro)", ""), licence, link))
    out = [HEAD, "## Libraries in the app (Rust)\n\n| Library | Licence | Source |\n|---|---|---|\n"]
    out += [f"| {cell(n)} | {cell(x)} | {cell(r)} |\n" for n, x, r in sorted(rust)]
    out.append("\n## Libraries in the interface (JavaScript)\n\n| Library | Licence |\n|---|---|\n")
    lock = json.load(open("app/package-lock.json"))["packages"]
    out += [f"| {k.removeprefix('node_modules/')} {v['version']} | {v.get('license', '')} |\n" for k, v in lock.items() if k and not v.get("dev")]
    out.append("\nVite, TypeScript, the Tauri command line and Playwright are used to build and test, and are not part of the app.\nThe installer is made with NSIS (zlib licence) and fetches Microsoft's WebView2 when Windows lacks it.\nThe packages for Linux use the system's WebKitGTK; the AppImage carries it, and is made with linuxdeploy (MIT).\n")
    meta = json.loads(subprocess.run(["cargo", "metadata", "--format-version", "1", *(x for t in TARGETS for x in ("--filter-platform", t))], capture_output=True, text=True, check=True).stdout)
    where = {f"{p['name']} v{p['version']}": str(Path(p["manifest_path"]).parent) for p in meta["packages"]}
    all_ = [(n, x, where[n]) for n, x, _ in sorted(rust)]
    all_ += [(f"{k.removeprefix('node_modules/')} {v['version']}", v.get("license", ""), f"app/{k}") for k, v in lock.items() if k and not v.get("dev")]
    open("THIRD-PARTY-LICENSES.txt", "w", encoding="utf-8", newline="\n").write(licences(all_))
    open("THIRD-PARTY.md", "w", encoding="utf-8", newline="\n").write("".join(out))


main()
