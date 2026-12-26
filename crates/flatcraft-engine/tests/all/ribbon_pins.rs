//! The ribbon actions pinned as buttons: stored in the preferences,
//! read-modify-write, with defaults for files that do not have them.

use flatcraft_engine::prefs::{
    Preferences, RIBBON_PIN_IDS, Theme, clean_ribbon_pins, default_ribbon_pins,
};

fn strings(ids: &[&str]) -> Vec<String> {
    ids.iter().map(|s| s.to_string()).collect()
}

fn write(dir: &tempfile::TempDir, text: &str) {
    std::fs::write(dir.path().join("preferences.toml"), text).unwrap();
}

/// The pins of a new install, in table order: the buttons the ribbon
/// showed (Rectangular pattern now in Edit; Move / Copy, the quarter
/// turns and both mirrors in Transform), Offset in Edit, Arrange once and
/// Group for Arrange. The Files group shows Import, Trace and Reload; the
/// Create group Text, Handwriting, Shapes, Test pattern and Bridge.
const NEW_INSTALL: [&str; 28] = [
    "import",
    "trace",
    "reload",
    "text",
    "handwriting",
    "shapes",
    "test_pattern",
    "bridge",
    "duplicate",
    "copies",
    "pattern.rectangular",
    "offset",
    "delete",
    "move_copy",
    "rotate.left",
    "rotate.right",
    "mirror.horizontal",
    "mirror.vertical",
    "auto_arrange",
    "group",
    "zoom.fit",
    "zoom.100",
    "view.grid",
    "view.rulers",
    "view.kept",
    "view.material_colours",
    "panel.objects",
    "panel.settings",
];

#[test]
fn a_new_install_pins_what_the_ribbon_showed() {
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences::load(dir.path());
    assert_eq!(p.ribbon_pins, strings(&NEW_INSTALL));
    assert_eq!(Preferences::default().ribbon_pins, default_ribbon_pins());
    assert!(
        p.ribbon_pins
            .iter()
            .all(|d| RIBBON_PIN_IDS.contains(&d.as_str()))
    );
    assert!(p.tool_cards.is_empty());
}

#[test]
fn pin_and_unpin_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let current = Preferences::default();
    let (p, written) = Preferences::update(dir.path(), &current, |p| {
        p.ribbon_pins.push("align.left.area".into());
        p.ribbon_pins.retain(|id| id != "view.grid");
    });
    written.unwrap();
    assert!(p.ribbon_pins.contains(&"align.left.area".to_string()));
    let loaded = Preferences::load(dir.path());
    assert_eq!(loaded.ribbon_pins, p.ribbon_pins);
    assert!(!loaded.ribbon_pins.contains(&"view.grid".to_string()));
    // The new key is written, the old one is not.
    let text = std::fs::read_to_string(dir.path().join("preferences.toml")).unwrap();
    assert!(
        text.contains("ribbon_pins") && !text.contains("arrange_pins"),
        "{text}"
    );
}

#[test]
fn an_empty_list_stays_empty() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir, "ribbon_pins = []\n");
    assert!(Preferences::load(dir.path()).ribbon_pins.is_empty());
}

#[test]
fn old_files_without_pins_get_the_defaults() {
    let dir = tempfile::tempdir().unwrap();
    write(&dir, "rotate_each = true\n");
    let p = Preferences::load(dir.path());
    assert!(p.rotate_each);
    assert_eq!(p.ribbon_pins, default_ribbon_pins());
}

#[test]
fn unknown_ids_and_repeats_are_dropped() {
    assert_eq!(
        clean_ribbon_pins(&strings(&["zoom.fit", "warp_drive", "zoom.fit"])),
        ["zoom.fit"]
    );
    // Only unknown ids: the defaults.
    assert_eq!(
        clean_ribbon_pins(&strings(&["teleport"])),
        default_ribbon_pins()
    );
    let dir = tempfile::tempdir().unwrap();
    write(&dir, "ribbon_pins = [\"teleport\", \"warp_drive\"]\n");
    assert_eq!(
        Preferences::load(dir.path()).ribbon_pins,
        default_ribbon_pins()
    );
}

#[test]
fn the_tool_card_values_round_trip() {
    let dir = tempfile::tempdir().unwrap();
    let current = Preferences::default();
    let (_, written) = Preferences::update(dir.path(), &current, |p| {
        p.tool_cards
            .insert("arrange.auto spacing_mm".into(), "2.5".into());
    });
    written.unwrap();
    let p = Preferences::load(dir.path());
    assert_eq!(p.tool_cards["arrange.auto spacing_mm"], "2.5");
}

#[test]
fn every_default_pin_is_an_id_in_table_order() {
    let defaults = default_ribbon_pins();
    let places: Vec<usize> = defaults
        .iter()
        .map(|d| {
            RIBBON_PIN_IDS
                .iter()
                .position(|id| id == d)
                .unwrap_or_else(|| panic!("{d}"))
        })
        .collect();
    assert!(places.windows(2).all(|w| w[0] < w[1]), "{defaults:?}");
}

#[test]
fn pins_of_moved_actions_stay_pinned() {
    // Pins are action ids, so they stay where they are when an action moves.
    let dir = tempfile::tempdir().unwrap();
    let moved = [
        "pattern.circular",
        "pattern.rectangular",
        "rotate",
        "mirror.vertical",
        "ungroup",
        "auto_arrange.panel",
    ];
    write(&dir, &format!("ribbon_pins = {moved:?}\n"));
    assert_eq!(Preferences::load(dir.path()).ribbon_pins, strings(&moved));
}

#[test]
fn handwriting_is_pinned_once_for_old_preferences() {
    let dir = tempfile::tempdir().unwrap();
    // The pins of 0.1.0 to 0.4.0, untouched and changed.
    let old: Vec<&str> = (NEW_INSTALL.iter().copied())
        .filter(|id| *id != "handwriting")
        .collect();
    write(&dir, &format!("ribbon_pins = {old:?}\n"));
    assert_eq!(
        Preferences::load(dir.path()).ribbon_pins,
        strings(&NEW_INSTALL)
    );
    write(&dir, "ribbon_pins = [\"zoom.fit\", \"text\"]\n");
    let p = Preferences::load(dir.path());
    assert_eq!(p.ribbon_pins, ["zoom.fit", "text", "handwriting"]);
    // Who does not have Text has a ribbon of their own.
    write(&dir, "ribbon_pins = [\"zoom.fit\"]\n");
    assert_eq!(Preferences::load(dir.path()).ribbon_pins, ["zoom.fit"]);
    // Taken off, it stays off.
    let mut p = Preferences::default();
    p.ribbon_pins.retain(|id| id != "handwriting");
    p.save(dir.path()).unwrap();
    assert_eq!(Preferences::load(dir.path()).ribbon_pins, p.ribbon_pins);
}

#[test]
fn a_file_with_old_keys_loads_with_defaults_and_ignores_them() {
    let dir = tempfile::tempdir().unwrap();
    write(
        &dir,
        "arrange_pins = [\"mirror\"]\npin_defaults_version = 0\nmcp_enabled = true\nmcp_port = 7000\nrotate_each = true\n",
    );
    let p = Preferences::load(dir.path());
    assert!(p.rotate_each);
    assert_eq!(p.ribbon_pins, default_ribbon_pins());
    assert_eq!(p.theme, Theme::System, "a file without theme: the default");
}

#[test]
fn the_auto_copy_and_normal_group_rows_follow_auto_arrange_and_are_not_pinned() {
    let at = |id: &str| RIBBON_PIN_IDS.iter().position(|p| *p == id).unwrap();
    assert_eq!(at("auto_copy_group"), at("auto_arrange_group") + 1);
    assert_eq!(at("make_plain_group"), at("auto_arrange_group") + 2);
    let pins = default_ribbon_pins();
    for id in ["auto_arrange_group", "auto_copy_group", "make_plain_group"] {
        assert!(!pins.iter().any(|p| p == id), "{id}");
    }
    // A pin of them is kept.
    let kept = clean_ribbon_pins(&strings(&["auto_copy_group", "make_plain_group"]));
    assert_eq!(kept, strings(&["auto_copy_group", "make_plain_group"]));
}

#[test]
fn convert_to_paths_follows_break_apart_and_is_not_pinned() {
    let at = |id: &str| RIBBON_PIN_IDS.iter().position(|p| *p == id).unwrap();
    assert_eq!(RIBBON_PIN_IDS.len(), 71);
    assert_eq!(at("convert_to_paths"), at("break_apart") + 1);
    assert_eq!(at("split_by_colour"), at("convert_to_paths") + 1);
    assert!(
        !default_ribbon_pins()
            .iter()
            .any(|p| p == "convert_to_paths")
    );
    let kept = clean_ribbon_pins(&strings(&["convert_to_paths"]));
    assert_eq!(kept, strings(&["convert_to_paths"]));
}

#[test]
fn pin_ids_follow_the_table() {
    assert_eq!(RIBBON_PIN_IDS.len(), 71);
    let at = |id: &str| RIBBON_PIN_IDS.iter().position(|p| *p == id).unwrap();
    // The Shapes split button and its six shapes come right after Text and
    // Handwriting.
    let shapes = [
        "shapes",
        "shapes.menu",
        "shape.line",
        "shape.rectangle",
        "shape.ellipse",
        "shape.polygon",
        "shape.star",
        "shape.heart",
    ];
    assert_eq!(at("handwriting"), at("text") + 1);
    for (i, id) in shapes.iter().enumerate() {
        assert_eq!(at(id), at("handwriting") + 1 + i, "{id}");
    }
    assert_eq!(at("test_pattern"), at("shape.heart") + 1);
}

#[test]
fn new_installs_pin_shapes() {
    let pins = default_ribbon_pins();
    let at = |id: &str| pins.iter().position(|p| p == id).unwrap();
    assert_eq!(at("handwriting"), at("text") + 1);
    assert_eq!(at("shapes"), at("handwriting") + 1);
    // Only the split button: the chevron and the six shapes wait in the
    // list.
    for id in [
        "shapes.menu",
        "shape.line",
        "shape.rectangle",
        "shape.ellipse",
        "shape.polygon",
        "shape.star",
        "shape.heart",
    ] {
        assert!(!pins.iter().any(|p| p == id), "{id}");
    }
}
