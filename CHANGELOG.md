# What is new

`tools/release.py` takes the part of a version from here for its page on GitHub, and the app shows it.

## Unreleased

- Files > Projects: a file that has all its copies is marked, and moves to "Completed" at the end of its project. It comes back by itself when you ask for more copies, or correct the number under "Printed". While the pointer or the keyboard is in a row, the rows stay where they are.
- A right click on a file adds it to a project or takes it out, wherever files are listed. "A new project..." makes one with this file, and opens it to be named and filled.

## 0.3.0

- Bambu Studio can be used for exact numbers, like the other slicers: with the printer, print settings, filament and plate that are chosen in it. Choose it under Files > Settings. Tested with version 2.5 on Linux, not yet on Windows.
- Printer Buddy runs on Linux: as a package for Debian, Ubuntu and Fedora, and as an AppImage for others.
- Cura can be used for exact numbers, with the printer, profile, material and changed settings that are chosen in it. 94 of its settings can be changed for one file, and projects that were saved in Cura bring their own. Scripts of Cura's menu "Post Processing" are not run. Tested with version 5.14 on Linux, not yet on Windows.
- Files that Bambu Studio has sliced show the printer, nozzle, plate and temperatures they were made for, and the name of the slicer.
- Sliced files that do not say what their filament weighs, as Cura writes them, show the grams that follow from its length. They showed 0.0 g.

## 0.2.40

- Much quicker with large projects. The Dashboard waited for seconds with thousands of files in projects, and the app could stand still for minutes when many prints had finished while it was closed.
- A device in the network that pretends to be a printer, or that sends its answers very slowly, can no longer hold the app up while it sends a file or shows a camera. What such a device says about itself is cleaned.
- Very long projects show their first 200 files; the search finds the others.
- A right click shows Printer Buddy's own menu in place of the browser's: print, slice or find a file, weigh a spool or put it on a printer, and switch a printer's light.
- The icon next to the clock tells what each printer does. Its menu leads to a printer or a page, and switches the start with Windows.

## 0.2.39

- Dashboard: each project in the panel "Fits after this print" opens and closes, and shows its progress also while it is closed. Files that a project has finished are no longer offered there; they stay in the project under Files.
- Files > Projects: when you change the copies of one file, the copies of the files that belong to it change along with it. The app finds clear cases by the names and numbers, such as "Rack_12_Jars_x3" and "Jar_x36". You can set all others with "link files...".

## 0.2.38

- Safer: harmful print files, projects and devices that pretend to be printers can no longer fill the memory, crash the app or keep it from closing.
- Commands for the slicer that are hidden in 3MF projects are removed before the app slices them.
- Quicker with thousands of files and a long history.
- Files that arrived while others were being read could stay without a picture. They no longer do.

## 0.2.37

- First beta. Printers that were not tested with a real one yet are marked "Beta".
- The app copies your data once a day and before a new version starts. Type `backup` to see the copies and to bring one back.
- If the file with your data is ever damaged, the app goes back to the newest good copy by itself.
- Printer Buddy is free software under the Apache License 2.0.

## 0.2.36

- The app can look for new versions once a day, tell you about them, and install them when you say so.
- Click the version at the bottom right to see what is new.

## 0.2.35

- Projects count finished prints by themselves, also those named by ELEGOO Slicer and several copies in one print.
- "New plate" shows your folders, so that you do not need to know file names.
- The files that make the best use of a spool are marked in the list.
