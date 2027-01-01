//! Cura as an AppImage, which is one file: the app takes the engine and its settings out of it once. The AppImage is a
//! script that does what a real one does with `--appimage-extract`.
#![cfg(target_os = "linux")]
mod cura_stand_in;
use buddy_core::slicer::{choose, slice, Slicer, Tune};
use cura_stand_in::*;
use std::fs;

#[test]
fn the_engine_is_taken_out_of_an_appimage() {
    let d = tempfile::tempdir().unwrap();
    std::env::set_var("XDG_CACHE_HOME", d.path().join("cache"));
    let (s, inside, cube) = (small(d.path()), d.path().join("Cura"), d.path().join("cube.stl"));
    let s = Slicer { exe: d.path().join("UltiMaker-Cura-5.14.1-linux-X64.AppImage"), ..s };
    script(&s.exe, &format!("#!/bin/sh\n[ \"$1\" = --appimage-extract ] || exit 1\necho \"$2\" >> '{0}/taken'\ncd '{1}' && for f in $2; do [ -e \"$f\" ] || continue; mkdir -p \"$OLDPWD/squashfs-root/$(dirname \"$f\")\"; cp -r \"$f\" \"$OLDPWD/squashfs-root/$(dirname \"$f\")/\"; done\n", d.path().display(), inside.display()));
    chosen(&s.data, "", "normal");
    fs::write(&cube, buddy_core::model::cube(20.0)).unwrap();
    for _ in 0..2 {
        let p = choose(&s, &[], None).unwrap().0;
        slice(&s, &p, &cube, &Tune::default(), &d.path().join("work"), None, &|| false).unwrap();
    }
    let kept: Vec<_> = fs::read_dir(d.path().join("cache/printer-buddy")).unwrap().flatten().collect();
    assert_eq!(kept.len(), 1);
    assert_eq!(given(&kept[0].path(), "global", "layer_height"), "0.2");
    let taken = fs::read_to_string(d.path().join("taken")).unwrap();
    assert_eq!(taken.lines().filter(|l| *l == "CuraEngine").count(), 1, "only once");
}
