# How Printer Buddy is made

For people who want to change or build it. [The README](../README.md) tells what it does and how to use it.

The Files screen shows a preview of every STL, OBJ, 3MF and G-code file in the chosen folders. Files that are not sliced yet get an estimate of grams and time from their shape (`crates/core/src/model.rs`). When ELEGOO Slicer, Orca Slicer, Bambu Studio, PrusaSlicer or Cura is installed, the app can run it without its window for exact numbers (`crates/core/src/slicer.rs`, `prusa.rs` for the settings of PrusaSlicer, and `cura.rs` for Cura): one file at a time, on one core, with a memory limit of 3 GB.

"Layers and all settings" opens a window for one file. It offers the settings that the chosen slicer lists of itself (`crates/core/src/options.rs`; `options.txt` holds the names and units), so the list follows the slicer and its version. A setting that is not in `options.txt` is not offered. Bambu Studio has other words than Orca Slicer for some choices, and replaces a word that it does not know without a message; `options::translate` gives each slicer its own. The sliced file is drawn layer by layer from an index of where its layers begin (`crates/recorder/src/layers.rs`).

Cura is different: its engine cannot read Cura's settings. Cura's window works them out, from about 750 settings with formulas in Python and up to eight layers of profiles for the printer and for each nozzle, and hands the engine the results. `cura.rs` does the same: it reads the layers that are chosen in Cura, works out the formulas with a small reader for them (`formula.rs`, which knows only what Cura's files use and runs nothing else), and gives the engine every value. A formula that it does not know is an error, and never a guess. When you choose another filament, it looks for the profile that fits, like Cura does. Projects bring the layers that were saved in them. Cura's scripts ("Post Processing") are programs and are not run; the app says so. Nothing of Cura's source was copied. Each version of Cura has a folder of its own, and the app takes the one that belongs to the installed program.

"New plate" and "Several on one plate" put models and copies together (`crates/core/src/layout.rs` for the geometry, `plates.rs` for the commands). The app writes each plate as a 3MF file with shapes and places only, in its own data folder, and makes it again when one of its models changes. From there it is sliced and printed like any other file. The slicer is told not to arrange it. "Arrange all" puts the group in the middle, away from the edges, and leaves more room between parts when the print settings have supports or a wide brim. `crates/core/tests/layout.rs` checks the places with a real Orca Slicer, Bambu Studio and PrusaSlicer.

The 3D view (`app/src/solid.tsx`) uses WebGL 2 without a library. The core sends lines and triangles as bytes (`solid` in `crates/core/src/api.rs`), at most 2 million points or 500,000 triangles. Lines that lie inside a print are read only when the outside is hidden. Nothing is drawn while nothing changes. A computer without WebGL gets the view from above.

Three parts share this repository:

- `crates/recorder`: talks to an ELEGOO Centauri Carbon 2 (`session.rs`), a Klipper printer (`moonraker.rs`),
  any printer behind OctoPrint (`octoprint.rs`), Prusa's printers (`prusalink.rs`) or those of Bambu Lab (`bambu.rs`), and follows their prints. It is also a read-only command line program that records what a Centauri Carbon 2 reports.
- `crates/core`: the filament ledger, the print folders and everything the interface can ask for.
  It has no window.
- `app`: the interface (React) and the desktop window around it (Tauri).

The app reads from the printer. It makes the printer do something only when you say so:
print a file, after you confirm it on the Files screen (`crates/core/src/send.rs`), switch its light, or move,
heat and cool for diagnosis on the Maintenance screen (`crates/core/src/care.rs`). It also turns the camera's picture on while
the Dashboard shows it, and off afterwards (`crates/core/src/camera.rs`). It keeps its data in
`%LOCALAPPDATA%\io.github.printer-buddy` on Windows and `~/.local/share/io.github.printer-buddy` on Linux. Access codes are in Windows
Credential Manager, or in the keyring of the desktop on Linux (`crates/core/src/secrets.rs`). Without a keyring they are in `codes.json`
in the data folder, which only the user can read.
Tests and simulated printers start the app with `App::start_in_folder`, which always uses that file: a made-up code has no place
among the user's passwords, and the next test would find it there.

## Projects

A project on the Files screen holds the files of one larger print, with the number of copies of each
(`crates/core/src/projects.rs`). A finished print counts by itself when its name on the printer holds the name of the file,
also with what slicers put before and after it. Several copies in one print are known by their weight, and a plate that was put
together in this app counts for every part on it. The panel "Fits after this print" on the Dashboard has one tab for all files, sliced or not,
and one for the projects. For each project the app works out which copies use what is left on the spool best, with a reserve.

## Printers

The app knows one language for printers, the messages of the Centauri Carbon 2 (`crates/recorder/src/protocol.rs`).
`moonraker.rs` translates a Klipper printer's answers into it, so the ledger and the interface need not know the
difference. `crates/core/src/connect.rs` is the only place that chooses between the kinds: another make of printer needs
a file such as `moonraker.rs`, and an entry there. Klipper counts the filament itself, and the app adds the flow factor
of each moment. It has been tested with the real Klipper and Moonraker software on a simulated printer, not yet on a real one.

OctoPrint reports no filament, but how many bytes of the sliced file it has sent. `octoprint.rs` reads that file once at
the start of a print, and then each place in it tells filament and layer (`gcode::Track`). The flow factor is not reported.
It has been tested with the real OctoPrint 2.0.3 and its virtual printer, not yet on a real one.

Prusa's printers are read through PrusaLink (`prusalink.rs`). It tells whole percent, and the app looks up in the sliced
file what was fed up to there. Files are sent to the USB drive and started; PrusaLink offers no other controls. The binary
G-code of these printers is read by `bgcode.rs`. Tested only with a stand-in made after the published firmware.

Printers of Bambu Lab (`bambu.rs`) are only read: status, layers, the camera of the P1 and A1, and the sliced file, from which
the filament follows. If the printer does not hand the file out, the app uses the one with the same name and number of layers
in the user's folders. Before it gives the access code away, the app checks that the printer's certificate was signed by Bambu
Lab and names the right serial number (`tls.rs`). The film of the X1 and H2 is not shown. With an AMS, all filament is counted
to the one chosen spool. Tested only with a stand-in made after community documents.

Neither make keeps a list of prints that the app can read: one that starts and ends while the app is closed is missing.

## Several printers

Printers and slicers can be mixed freely. What belongs to slicing is kept for each kind of printer (`crates/core/src/setup.rs`):
the slicer, its settings, the settings of each file and the sliced version. Printers of the same model share them. The app finds
the settings for a Centauri Carbon 2 or a Bambu Lab printer by the model. Klipper, OctoPrint and PrusaLink do not tell the
model, so with several printers the app asks for the right settings under Files > Settings.

## Tests with real slicers

The tests use small stand-ins. Name a real program and its settings to run those that need one; they are skipped otherwise:

    BUDDY_REAL_BAMBU=/path/bambu-studio BUDDY_BAMBU_PROFILES=/path/resources/profiles cargo test -p buddy-core

`BUDDY_REAL_SLICER` and `BUDDY_REAL_PROFILES` do the same for Orca Slicer, `BUDDY_REAL_PRUSA` and `BUDDY_PRUSA_PROFILES` for PrusaSlicer.
For Cura, `BUDDY_REAL_CURA` is the program and `BUDDY_REAL_CURA_DATA` the folder with its settings, in which at least one printer is set up.
`BUDDY_REAL_CURA_PROJECTS` is a folder with projects (`.3mf`) and the files that Cura itself made of them (the same name with `.gcode`).

## Languages

The interface speaks English, German, Spanish, French and Simplified Chinese. The first start takes the language of the system; the button at the top right changes it. The English text is the key of every dictionary in `app/src/lang`. A new language is one file there, one line in `app/src/i18n.ts` and one in `crates/core/src/lang.rs`. Log files and the database stay English. The translations were made by an AI and have not been checked by native speakers yet: corrections are welcome.

## Build and test

    cargo test
    cargo build -p buddy-core --example devserver
    cd app && npm install && npm run build && node test.mjs   # drives the interface with Playwright, in several parts beside each other
    npx tauri build --target x86_64-pc-windows-gnu            # installer for Windows; needs mingw-w64 and NSIS
    npx tauri build                                           # on Linux: .deb, .rpm and AppImage

The interface test needs `playwright` with its Chromium, and Linux: its stand-ins for slicers are shell scripts. `.github/workflows/checks.yml` shows how to
set it up, and runs it at every pull request and every push to `main`.

Do not build the installer with Rust 1.101.0 on Ubuntu 24.04: [that pair makes a program that ends at once](https://github.com/rust-lang/rust/issues/168322).
Use the version that `.github/workflows/release.yml` names. `tools/opens.ps1` tries a finished installer on a Windows that can be thrown away, and `tools/opens.sh` does the same with a package for Linux.

On Linux the app needs WebKitGTK 4.1. On Debian and Ubuntu, `libwebkit2gtk-4.1-dev librsvg2-dev` are enough to build it, with `rpm` for that package.
A program runs only where the C library is at least as new as the one it was built with. That is why the release is built in a container with
Ubuntu 22.04.

`devserver` runs the app in a browser at http://127.0.0.1:4650 with five simulated printers; it prints the addresses of those that can be added.

The Maintenance screen counts printing hours for a schedule, and compares the printer's firmware with the file
names in [a community archive](https://github.com/suchmememanyskill/cc2-firmwares). The app
reads that list once a week, and it can be switched off. The app never installs firmware.

## New versions of the app

A published copy looks for a new version at the start and once a day, tells the user, and installs it only after a click. It
checks a signature first. Nothing is installed while a file is being sliced or sent. This can be switched off; click the
version at the bottom right, or type `update`. This list and the one of firmware are all that the app reads from the internet.

`publish.json` holds the address of the repository and the public key. While it is empty, the app looks nowhere.
[RELEASING.md](RELEASING.md) tells how to publish a version.

## Copies of the data

`crates/core/src/backup.rs` copies the database once a day, before another version of the app first opens it, and before a
copy is brought back (`VACUUM INTO`, then a check of the whole copy). A copy is brought back at the next start, before
anything else reads the data. If the data cannot be read at a start, the newest good copy takes its place, and the damaged file
is kept beside it.

## Beta marks

`Kind::tested` in `crates/core/src/connect.rs` says which kinds of printer were followed on a real one. The others carry a
mark in the app. Change it there when somebody has shown that one works: a print watched to its end, with the spool weighed
before and after.

## Your own printer's details

Nothing in this repository names a real printer, and nothing should. The app asks for address and access code when you add
a printer, and keeps them on your PC only: codes where the system keeps passwords, the rest in its data folder.
For the developer tool `live`, copy `printers.example.json` to `printers.local.json` (ignored by git) and fill that in.
All sample prints, serial numbers and camera pictures in the tests are made up.

## When something does not work

The app keeps a technical log beside its daily logs: errors, crashes, and what a slicer said when it failed. It stays
below 2 MB and never leaves the computer by itself.

**Logs > Report a problem** (or the command `report`) makes one text file from it, with the version, the system, the
state of the printers and the last 14 days of the logs. Names of printers, files and spools, folders, addresses, serial
numbers and access codes are replaced by words such as `[printer 1]`. The window shows the whole text, so you can read
and change it before you save it. Attach the file to an issue; the form in `.github/ISSUE_TEMPLATE` asks for it.

Once `publish.json` holds the address of the repository, the window has a button that opens the form. The code that removes private details is in `crates/core/src/report.rs`.
