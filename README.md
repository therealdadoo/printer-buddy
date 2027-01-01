# Printer Buddy

Know how much filament is left on every spool, before you start the next print.

Printer Buddy is a free app for Windows and Linux that stands beside your 3D printer and your slicer. It follows your prints,
counts the filament of each spool, and tells you which of your files still fit on what is left.

**This is a beta.** So far it has been used with one real printer, an ELEGOO Centauri Carbon 2. It needs people with other
printers and slicers to try it.
See [what has been tested](#what-has-been-tested), and [tell how it works for you](#tell-how-it-works).

![Dashboard with a running print, the spool on the printer and the files that still fit](docs/pictures/dashboard.png)

*The pictures show simulated printers and made-up files.*

## What it does

- **Spools:** an inventory of your filament. Every print is taken off the spool that you put on the printer, also a
  print that was stopped. Weigh a spool now and then, and the app corrects itself. It warns when a filament runs low.
- **Plan:** shows your folders of print files with pictures, grams and time, and says what fits on the spool. Projects keep
  track of larger prints with many parts.
- **Slice:** runs the slicer that you already have, without its window, for exact numbers. You can change its settings for a
  file, put several models on one plate, and look at the layers in 3D.
- **Watch:** temperatures, progress, time left, camera and history of several printers at once.
- **Print:** sends a file to the printer and starts it, after you have confirmed it.
- **Look after the printer:** a maintenance schedule by printing hours, a check for new firmware, and controls for diagnosis.

In English, German, Spanish, French and Chinese, and with colours that you choose.

![Files with pictures, grams, time and what fits on the spool](docs/pictures/files.png)

![Spools with what is left on each](docs/pictures/spools.png)

## Install it

### Windows

You need Windows 11. It may run on Windows 10 too, but nobody has tried yet.

1. Load `Printer-Buddy_..._x64-setup.exe` from the newest release on the page "Releases" of this repository.
2. Start it. Windows may say "Windows protected your PC", because the installer does not carry a paid certificate yet.
   Choose "More info", then "Run anyway". If you would rather not, [build it yourself](docs/DEVELOPING.md#build-and-test).
3. Allow the network access that Windows asks for. The app needs it to find your printer.

### Linux

You need a PC with a 64-bit processor of Intel or AMD. Load the file for your system from the newest release on the page "Releases":

- **Debian 12, Ubuntu 22.04, Linux Mint 21, or newer:** `Printer-Buddy_..._amd64.deb`. Install it with
  `sudo apt install ./Printer-Buddy_..._amd64.deb`, or open it with your software centre.
- **Fedora 38 or newer:** `Printer-Buddy_..._x86_64.rpm`. Install it with `sudo dnf install ./Printer-Buddy_..._x86_64.rpm`.
- **Others with glibc 2.35 or newer:** `Printer-Buddy_..._x86_64.AppImage`. Allow it to run
  (`chmod +x`), then start it.

Good to know:

- On GNOME, the icon next to the clock needs the extension "AppIndicator". Without it, start the app again to bring its window back.
- Access codes go into the keyring of your desktop. Where there is none, they go into a file that only your user can read.
- A slicer is found when it is installed as a package, as a Flatpak, or as an AppImage in a usual folder. You can also choose it by hand.

### Then

1. Choose "Add a printer". The app says where your printer shows its address and its code.
2. Add a spool, and the folder in which you keep your print files.

Keep the app running while you print: it can stay beside the clock without a window.

## What has been tested

| Printer | How it was tested | What the app can do |
|---|---|---|
| ELEGOO Centauri Carbon 2, LAN Only mode | On a real one. Over the second half of a 22-hour print, the live count stayed within 0.5% of the sliced file. Not compared with a scale yet | Everything |
| Any printer with Klipper and Moonraker | With the real Klipper on a simulated printer | Follow, print, controls |
| OctoPrint | With the real OctoPrint and its virtual printer | Follow, print, some controls |
| Prusa with PrusaLink | With a stand-in only | Follow, print |
| Bambu Lab, LAN access | With a stand-in only | Follow only |

| Slicer | How it was tested |
|---|---|
| ELEGOO Slicer | The real program, on Windows |
| Orca Slicer | The real program, on Linux |
| PrusaSlicer | The real program, on Linux |
| Bambu Studio | The real program (2.5), on Linux |
| Cura | The real program (5.14), on Linux. The app works out Cura's settings itself; they were compared with Cura's own for its printers |

Files from other slicers can be read and counted if they hold the usual notes about filament and time.

## Does my printer have to be in "LAN Only" mode?

The app always talks to the printer itself, over your home network, and never through a maker's cloud. What that takes:

- **ELEGOO Centauri Carbon 2:** yes, switch on LAN Only mode at the printer. Without it the printer does not let the app in.
- **Klipper, OctoPrint, PrusaLink:** no special mode. The printer only has to be in the same network.
- **Bambu Lab:** the app needs LAN access with the access code. Depending on the model and its firmware, that takes LAN Only mode and
  Developer Mode as well. This was not tested with a real printer.

The computer and the printer must be in the same home network. The printer needs no internet.

## What it cannot do yet

- Several filaments in one print (CANVAS, AMS, MMU): all of it is counted to one spool.
- Run on macOS.
- With Cura: run the scripts of its menu "Post Processing", or slice a project in which single objects have settings of their own.
- Start prints on Bambu Lab printers.
- Know a print that started and ended while the app was closed, on Prusa and Bambu Lab printers. The others keep a list.
- Know exactly what a print used that was stopped while the app was closed. It is then estimated.
- Read models from STEP files without a slicer.

## Safety

A 3D printer heats and moves. Stay near it when you start a print or use the controls, above all with a printer that is marked
"Beta" in the app. The app never starts, heats or moves anything without your click, and never installs firmware. It comes without
any warranty.

## Your data stays with you

There is no account and no tracking. Spools, prints and settings are in a file on your computer, and access codes are where
your system keeps passwords (Windows Credential Manager, or the keyring on Linux). The app reads only two things from the
internet, both from GitHub, and you can switch off both:
the list of new versions of the app, and the list of firmware for the Centauri Carbon 2.

The app copies its data once a day and before every new version. Type `backup` in the command line, or open "Copies of your data"
on the Printers screen, to bring a copy back.

## Tell how it works

Both good and bad news help. Under "Issues", choose:

- **How a printer or slicer works:** you tried it with your printer. The most useful test: weigh the spool, print, weigh it
  again, and compare that with what the app counted.
- **Report a problem:** something went wrong. In the app, "Logs", then "Report a problem", makes a file for it. Names, addresses and
  codes are replaced in that file, and you can read all of it before you attach it.

The translations were made by an AI and have not been checked by native speakers. Corrections are welcome.

## Build or change it

[docs/DEVELOPING.md](docs/DEVELOPING.md) explains how it is made, built and tested. It is written in Rust and TypeScript, with Tauri.

## Licence and credits

[Apache License 2.0](LICENSE). [THIRD-PARTY.md](THIRD-PARTY.md) lists every library, data source and picture with its licence.

- Weights of common empty reels: [SpoolmanDB](https://github.com/Donkie/SpoolmanDB) (MIT, Copyright (c) 2024 Donkie), and the product pages of ELEGOO.
- Facts about how printers talk: the documentation of [elegoo-homeassistant](https://github.com/danielcherubini/elegoo-homeassistant) (MIT),
  [elegoo-link](https://github.com/ELEGOO-3D/elegoo-link) (Apache 2.0), [Moonraker](https://moonraker.readthedocs.io), [OctoPrint](https://docs.octoprint.org),
  PrusaLink's [published interface](https://github.com/prusa3d/Prusa-Link-Web) and firmware, and [OpenBambuAPI](https://github.com/Doridian/OpenBambuAPI). No code was copied.

Printer Buddy is a project of its own. It does not belong to ELEGOO, Bambu Lab, Prusa Research, OctoPrint, Klipper or any other maker
named here, and none of them has endorsed it. Their names belong to them.
