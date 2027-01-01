//! A small stand-in for Cura: a printer, two materials and an engine, all made up, in the form that Cura 5.14 uses.
use buddy_core::slicer::{Make, Slicer};
use serde_json::{json, Value};
use std::fs;
use std::os::unix::fs::PermissionsExt;
use std::path::Path;

pub fn put(p: impl AsRef<Path>, text: impl AsRef<str>) {
    fs::create_dir_all(p.as_ref().parent().unwrap()).unwrap();
    fs::write(p, text.as_ref()).unwrap();
}

pub fn script(p: &Path, text: &str) {
    put(p, text);
    fs::set_permissions(p, fs::Permissions::from_mode(0o755)).unwrap();
}

/// Keeps the settings that it gets beside itself, and writes a small print.
const ENGINE: &str = r#"#!/bin/sh
[ "$1" = slice ] || exit 0
here=$(dirname "$0"); shift
while [ $# -gt 0 ]; do case "$1" in -r) s=$2; shift;; -l) m=$2; shift;; -o) o=$2; shift;; esac; shift; done
cp "$s" "$here/last.json"; cp "$m" "$here/last.stl"
[ -f "$here/broken" ] && { echo "[2027-01-01 10:00:00.000] [error] The shape has no inside"; exit 1; }
echo "[info] Progress: slice processed in 0.1"
printf ';FLAVOR:Marlin\n;TIME:600\n;Filament used: 1m\nM104 S205\nG28\nM82\n;LAYER_COUNT:2\n;LAYER:0\nG1 X10 Y10 Z0.2 E400 F600\n;LAYER:1\nG1 X20 Y20 Z0.4 E1000\n;TIME_ELAPSED:600\n' > "$o"
"#;

fn set(kind: &str, usual: Value, more: Value) -> Value {
    let mut v = json!({"label": "x", "description": "x", "type": kind, "default_value": usual});
    v.as_object_mut().unwrap().extend(more.as_object().unwrap().clone());
    v
}

fn material(brand: &str, kind: &str, color: &str, guid: &str, heat: u32, density: f64) -> String {
    format!(r#"<?xml version="1.0" encoding="UTF-8"?>
<fdmmaterial xmlns="http://www.ultimaker.com/material" xmlns:cura="http://www.ultimaker.com/cura" version="1.3">
 <metadata><name><brand>{brand}</brand><material>{kind}</material><color>{color}</color></name><GUID>{guid}</GUID><version>1</version><color_code>#ffffff</color_code></metadata>
 <properties><density>{density}</density><diameter>1.75</diameter></properties>
 <settings><setting key="print temperature">{heat}</setting><setting key="heated bed temperature">60</setting><cura:setting key="speed_print">40</cura:setting></settings>
</fdmmaterial>"#)
}

/// The program's own folder.
pub fn program(root: &Path) {
    let one = json!({"settable_per_mesh": false, "settable_per_extruder": false});
    let r = root.join("share/cura/resources");
    script(&root.join("UltiMaker-Cura"), "#!/bin/sh\n");
    script(&root.join("CuraEngine"), ENGINE);
    put(r.join("definitions/fdmprinter.def.json"), json!({"version": 2, "name": "FDM Printer Base Description", "metadata": {"type": "machine", "visible": false, "has_materials": true, "preferred_quality_type": "normal"}, "settings": {
        "machine_settings": {"type": "category", "label": "Machine", "children": {
            "machine_name": set("str", json!("Unknown"), one.clone()),
            "machine_width": set("float", json!(100), one.clone()), "machine_depth": set("float", json!(100), one.clone()), "machine_height": set("float", json!(100), one.clone()),
            "machine_shape": set("enum", json!("rectangular"), one.clone()), "machine_center_is_zero": set("bool", json!(false), one.clone()),
            "machine_heated_bed": set("bool", json!(true), one.clone()), "machine_extruder_count": set("int", json!(1), one.clone()),
            "machine_start_gcode": set("str", json!("G28"), one.clone()), "machine_nozzle_size": set("float", json!(0.4), json!({}))}},
        "resolution": {"type": "category", "label": "Quality", "children": {
            "layer_height": set("float", json!(0.1), one.clone()),
            "line_width": set("float", json!(0.4), json!({"value": "machine_nozzle_size", "children": {"infill_line_width": set("float", json!(0.4), json!({"value": "line_width"}))}})),
            "wall_line_count": set("int", json!(3), json!({})),
            "infill_sparse_density": set("float", json!(20), json!({"children": {"infill_line_distance": set("float", json!(2), json!({"value": "0 if infill_sparse_density == 0 else (infill_line_width * 100) / infill_sparse_density"}))}})),
            "default_material_print_temperature": set("float", json!(210), json!({})), "material_print_temperature": set("float", json!(210), json!({"value": "default_material_print_temperature"})),
            "material_print_temperature_layer_0": set("float", json!(215), json!({"value": "material_print_temperature + 5"})),
            "default_material_bed_temperature": set("float", json!(60), json!({})), "material_bed_temperature": set("float", json!(60), json!({"value": "default_material_bed_temperature", "settable_per_extruder": false, "resolve": "max(extruderValues('material_bed_temperature'))"})),
            "material_diameter": set("float", json!(2.85), json!({})),
            "speed_print": set("float", json!(60), json!({"children": {"speed_wall": set("float", json!(30), json!({"value": "speed_print / 2"}))}})),
            "support_enable": set("bool", json!(false), json!({})), "support_structure": set("enum", json!("normal"), json!({})),
            "adhesion_type": set("enum", json!("brim"), one.clone()), "brim_width": set("float", json!(8), json!({})),
            "brim_line_count": set("int", json!(20), json!({"value": "math.ceil(brim_width / line_width)"}))}}}}).to_string());
    put(r.join("definitions/made_up_one.def.json"), json!({"version": 2, "name": "Made Up One", "inherits": "fdmprinter", "metadata": {"visible": true, "has_machine_quality": true, "machine_extruder_trains": {"0": "made_up_one_extruder_0"}, "quality_definition": "made_up_one"},
        "overrides": {"machine_name": {"default_value": "Made Up One"}, "machine_width": {"default_value": 200}, "machine_depth": {"default_value": 180}, "machine_start_gcode": {"default_value": "G28 ;{material_bed_temperature}"}}}).to_string());
    put(r.join("extruders/fdmextruder.def.json"), json!({"version": 2, "name": "Extruder", "metadata": {"type": "extruder"}, "settings": {"machine_settings": {"type": "category", "label": "Machine", "children": {"extruder_nr": set("str", json!("0"), json!({})), "material_diameter": set("float", json!(2.85), json!({}))}}}}).to_string());
    put(r.join("extruders/made_up_one_extruder_0.def.json"), json!({"version": 2, "name": "Extruder 1", "inherits": "fdmextruder", "metadata": {"machine": "made_up_one", "position": "0"}, "overrides": {"material_diameter": {"default_value": 1.75}}}).to_string());
    let way = |name: &str, more: &str, values: &str| format!("[general]\nversion = 4\nname = {name}\ndefinition = made_up_one\n\n[metadata]\nsetting_version = 27\ntype = quality\n{more}\n\n[values]\n{values}\n");
    for (kind, name, height) in [("normal", "Normal", 0.2), ("draft", "Draft", 0.3)] {
        put(r.join(format!("quality/made_up/made_up_{kind}.inst.cfg")), way(name, &format!("quality_type = {kind}\nglobal_quality = True"), &format!("layer_height = {height}")));
        put(r.join(format!("quality/made_up/made_up_pla_{kind}.inst.cfg")), way(name, &format!("quality_type = {kind}\nmaterial = generic_pla_175"), "wall_line_count = 4"));
    }
    // There is only a draft for this material.
    put(r.join("quality/made_up/made_up_petg_draft.inst.cfg"), way("Draft", "quality_type = draft\nmaterial = someone_petg", "wall_line_count = =2 + 3\nspeed_wall = =speed_print - 10"));
    put(r.join("materials/generic_pla_175.xml.fdm_material"), material("Generic", "PLA", "Generic", "11111111-0000-0000-0000-000000000001", 200, 1.24));
    put(r.join("materials/someone_petg.xml.fdm_material"), material("Someone", "PETG", "Blue", "11111111-0000-0000-0000-000000000002", 240, 1.27));
}

/// What Cura saves for a printer: the name of each file, and the text.
pub fn printer(user: &str, quality: &str) -> Vec<(String, String)> {
    let values = |name: &str, kind: &str, v: &str| format!("[general]\nversion = 4\nname = {name}\ndefinition = made_up_one\n\n[metadata]\nsetting_version = 27\ntype = {kind}\n\n[values]\n{v}\n");
    let pile = |name: &str, more: &str, prefix: &str, quality: &str, material: &str, ground: &str| format!("[general]\nversion = 6\nname = {name}\nid = {name}\n\n[metadata]\nsetting_version = 27\n{more}\n\n[containers]\n0 = {prefix}_user\n1 = empty_quality_changes\n2 = empty_intent\n3 = {quality}\n4 = {material}\n5 = empty_variant\n6 = {prefix}_settings\n7 = {ground}\n");
    vec![
        ("machine_instances/My printer.global.cfg".into(), pile("My printer", "type = machine", "My printer", &format!("made_up_{quality}"), "empty_material", "made_up_one")),
        ("extruders/made_up_one_extruder_0 %232.extruder.cfg".into(), pile("made_up_one_extruder_0 #2", "type = extruder_train\nposition = 0\nmachine = My printer\nenabled = True", "nozzle", &format!("made_up_pla_{quality}"), "generic_pla_175", "made_up_one_extruder_0")),
        ("user/My printer_user.inst.cfg".into(), values("My printer_user", "user", "")),
        ("user/nozzle_user.inst.cfg".into(), values("nozzle_user", "user", user)),
        ("definition_changes/My printer_settings.inst.cfg".into(), values("My printer_settings", "definition_changes", "")),
        ("definition_changes/nozzle_settings.inst.cfg".into(), values("nozzle_settings", "definition_changes", "")),
    ]
}

/// The user's folder.
pub fn chosen(data: &Path, user: &str, quality: &str) {
    let own = data.join("5.14");
    for (name, text) in printer(user, quality) {
        put(own.join(name), text);
    }
    put(own.join("cura.cfg"), "[general]\nversion = 7\n\n[metadata]\nsetting_version = 27\n\n[cura]\nactive_machine = My printer\n");
}

pub fn small(d: &Path) -> Slicer {
    program(&d.join("Cura"));
    Slicer { make: Make::Cura, exe: d.join("Cura/UltiMaker-Cura"), data: d.join("data") }
}

/// A setting that the engine got last, of the whole printer or of its nozzle.
#[allow(dead_code)]
pub fn given(root: &Path, of: &str, k: &str) -> String {
    let v: Value = serde_json::from_slice(&fs::read(root.join("last.json")).unwrap()).unwrap();
    v[of][k].as_str().unwrap_or("nothing").to_string()
}
