//! One Layout tab for what used to be Home and Arrange (Task 44): the
//! tabs, the group order, search targets, saved names and the folding.

mod common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::collapse::{self, Level, Mode};
use flatcraft::ui::prepare::RibbonTab;
use flatcraft::ui::ribbon::{self, SearchTarget};
use flatcraft::ui::tools::{self, GroupId};
use flatcraft_engine::session::Origin;
use flatcraft_mcp::SharedSession;
use serde_json::json;

fn select(s: &SharedSession, ids: &[u64]) {
    s.lock()
        .unwrap()
        .execute("object.select", json!({ "ids": ids }), Origin::User)
        .unwrap();
}

#[test]
fn the_ribbon_has_a_layout_tab_and_a_view_tab() {
    assert_eq!(RibbonTab::ALL, [RibbonTab::Layout, RibbonTab::View]);
    assert_eq!(RibbonTab::Layout.name(), "Layout");
    assert_eq!(RibbonTab::default(), RibbonTab::Layout);
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s, [1400.0, 900.0], 8, |app| app);
    to_prepare(&mut h);
    assert!(h.query_by_role_and_label(Role::Tab, "Layout").is_some());
    assert!(h.query_by_role_and_label(Role::Tab, "View").is_some());
    assert!(h.query_by_role_and_label(Role::Tab, "Home").is_none());
    assert!(h.query_by_role_and_label(Role::Tab, "Arrange").is_none());
}

#[test]
fn the_groups_of_layout_run_files_create_edit_size_transform_arrange() {
    let layout: Vec<GroupId> = tools::groups_of(RibbonTab::Layout).map(|g| g.id).collect();
    assert_eq!(
        layout,
        [
            GroupId::Files,
            GroupId::Create,
            GroupId::Edit,
            GroupId::Size,
            GroupId::Transform,
            GroupId::Arrange,
        ]
    );
    assert_eq!(GroupId::Transform.def().title, "Transform");
    let view: Vec<GroupId> = tools::groups_of(RibbonTab::View).map(|g| g.id).collect();
    assert_eq!(view, [GroupId::Zoom, GroupId::Show, GroupId::Panels]);
    assert_eq!(GroupId::Files.def().title, "Files");
}

#[test]
fn search_hits_for_add_edit_size_and_arrange_land_on_layout() {
    for id in [
        "object.retrace",
        "object.copies",
        "object.scale",
        "object.rotate",
        "object.mirror",
        "arrange.align",
        "arrange.distribute",
        "object.circular_copies",
    ] {
        assert_eq!(
            ribbon::search_target(id, 1),
            Some(SearchTarget::Tab(RibbonTab::Layout)),
            "{id}"
        );
    }
}

#[test]
fn pins_stay_with_their_groups() {
    let move_copy = tools::TOOLS
        .iter()
        .find(|t| t.id == "move_copy")
        .expect("Move / Copy");
    assert_eq!(move_copy.group, GroupId::Transform);
}

#[test]
fn each_action_is_in_its_group_in_order() {
    let ids = |g: GroupId| -> Vec<&str> { g.tools().map(|t| t.id).collect() };
    assert_eq!(ids(GroupId::Files), ["import", "trace", "reload", "export"]);
    assert_eq!(
        ids(GroupId::Create),
        ["text", "test_pattern", "bridge", "bridge.auto"]
    );
    assert_eq!(
        ids(GroupId::Edit),
        [
            "duplicate",
            "copies",
            "pattern.rectangular",
            "pattern.circular",
            "offset",
            "edit_shapes",
            "break_apart",
            "convert_to_paths",
            "cut",
            "copy",
            "paste",
            "paste_in_place",
            "paste_here",
            "delete"
        ]
    );
    assert_eq!(
        ids(GroupId::Transform),
        [
            "move_copy",
            "rotate",
            "rotate.left",
            "rotate.right",
            "mirror.horizontal",
            "mirror.vertical"
        ]
    );
    let mut arrange: Vec<String> = Vec::new();
    for to in ["selection", "area"] {
        for m in ["left", "centre", "right", "top", "middle", "bottom"] {
            arrange.push(format!("align.{m}.{to}"));
        }
    }
    for id in [
        "distribute.horizontal",
        "distribute.vertical",
        "auto_arrange",
        "auto_arrange.panel",
        "group",
        "ungroup",
        "auto_arrange_group",
        "auto_copy_group",
        "make_plain_group",
        "order.front",
        "order.forward",
        "order.backward",
        "order.back",
    ] {
        arrange.push(id.to_string());
    }
    assert_eq!(ids(GroupId::Arrange), arrange);
    assert!(GroupId::Size.tools().next().is_none());
    // Every action of the table is in exactly one of the groups above or
    // on the View tab.
    let layout: usize = tools::groups_of(RibbonTab::Layout)
        .map(|g| g.id.tools().count())
        .sum();
    let view: usize = tools::groups_of(RibbonTab::View)
        .map(|g| g.id.tools().count())
        .sum();
    assert_eq!(layout + view, tools::TOOLS.len());
}

#[test]
fn the_layout_fold_order_is_the_table() {
    // Arrange goes first (one-click helpers, also on the context menu and
    // the keys), so Transform, the fields and the labels of Edit and
    // Files stay longest. Edit (Duplicate and Delete have keys) becomes a
    // tile before Transform. Create, with its few big buttons, goes last.
    let names: Vec<&str> = tools::groups_of(RibbonTab::Layout)
        .map(|g| g.title)
        .collect();
    let order: Vec<String> = tools::fold_table(RibbonTab::Layout)
        .into_iter()
        .map(|(i, m)| format!("{} {m:?}", names[i]))
        .collect();
    assert_eq!(
        order,
        [
            "Arrange Icons",
            "Arrange Collapsed",
            "Transform Icons",
            "Position and size Icons",
            "Edit Icons",
            "Files Icons",
            "Edit Collapsed",
            "Transform Collapsed",
            "Files Collapsed",
            "Create Icons",
            "Create Collapsed",
        ]
    );
    // Every group goes icon-only before it becomes a tile, and the steps
    // are 1, 2, 3 and so on, each used once: the ladder never skips or
    // repeats a state.
    for tab in RibbonTab::ALL {
        let mut ranks: Vec<u8> = Vec::new();
        for g in tools::groups_of(tab) {
            ranks.push(g.fold.icons);
            if let Some(tile) = g.fold.tile {
                assert!(g.fold.icons < tile, "{}", g.title);
                ranks.push(tile);
            }
        }
        ranks.sort();
        let want: Vec<u8> = (1..=ranks.len() as u8).collect();
        assert_eq!(ranks, want, "{tab:?}");
    }
    // The View tab folds from the right, as every bar did before.
    let keep = vec![false; 3];
    assert_eq!(tools::fold_table(RibbonTab::View), collapse::steps(&keep));
}

#[test]
fn at_1400_pt_no_group_of_layout_is_folded() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s, [1400.0, 900.0], 8, |app| app);
    to_prepare(&mut h);
    h.run_plan();
    assert_eq!(collapse::level(&h.ctx, ribbon::bar_id()), Some(Level::Full));
}

#[test]
fn arrange_folds_first() {
    // The whole Layout tab, Create with its Text, Test pattern and Bridge
    // buttons included, fits at 1400 pt; at 1100 pt Arrange is its tile.
    for (width, height) in [(900.0, 600.0), (1100.0, 900.0)] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        select(&s, &[a]);
        let mut h = harness_sized(&dir, s, [width, height], 8, |app| app);
        to_prepare(&mut h);
        h.run_plan();
        let mode = |g: GroupId| layout_mode(&h, g);
        assert_eq!(
            mode(GroupId::Arrange),
            Mode::Collapsed,
            "{width}: Arrange is a tile"
        );
        assert_ne!(
            mode(GroupId::Size),
            Mode::Collapsed,
            "{width}: Size is never a tile"
        );
        if width == 1100.0 {
            // Create keeps its labels, Files shows its icons; Edit keeps
            // its buttons; Transform is one of the most used groups: it
            // stays on the bar.
            assert_eq!(mode(GroupId::Files), Mode::Icons, "{width}: Files");
            assert_eq!(mode(GroupId::Create), Mode::Full, "{width}: Create");
            assert_ne!(mode(GroupId::Edit), Mode::Collapsed, "{width}: Edit");
            assert_ne!(mode(GroupId::Transform), Mode::Collapsed, "{width}");
            let level = collapse::level(&h.ctx, ribbon::bar_id());
            assert_eq!(level, Some(Level::Folded(6)), "{level:?}");
        }
    }
}

/// The mode of the Layout group `g` at the ribbon's fold level.
fn layout_mode(h: &AppHarness, g: GroupId) -> Mode {
    let level = collapse::level(&h.ctx, ribbon::bar_id()).expect("the ribbon was drawn");
    let table = tools::fold_table(RibbonTab::Layout);
    let n = tools::groups_of(RibbonTab::Layout).count();
    let modes = collapse::modes_in(&table, n, level);
    let i = tools::groups_of(RibbonTab::Layout)
        .position(|d| d.id == g)
        .unwrap();
    modes[i]
}

#[test]
fn reload_is_in_the_files_group() {
    let reload = tools::by_id("reload").expect("Reload is in the table");
    assert_eq!(reload.group, GroupId::Files);
    assert_eq!(GroupId::Files.def().tab, RibbonTab::Layout);
    // Its own card, still.
    assert!(reload.description.contains("linked files"));
    // On the bar by default: Import, Trace and Reload; Export waits in
    // the list. The test patterns start from Home and from Create.
    let pins = flatcraft_engine::prefs::default_ribbon_pins();
    let bar: Vec<&str> = GroupId::Files
        .tools()
        .filter(|t| pins.iter().any(|p| p == t.id))
        .map(|t| t.id)
        .collect();
    assert_eq!(bar, ["import", "trace", "reload"]);
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s, [1400.0, 900.0], 8, |app| app);
    to_prepare(&mut h);
    h.run_plan();
    // Nothing linked: dimmed, with the reason, as before.
    let b = h.get_by_role_and_label(Role::Button, "Reload");
    assert!(b.accesskit_node().is_disabled());
    let files = h.get_by_role_and_label(Role::Button, "Files").rect();
    let import = h.get_by_role_and_label(Role::Button, "Import").rect();
    let reload = h.get_by_role_and_label(Role::Button, "Reload").rect();
    // Reload sits in the Files group, right of Import.
    assert!(reload.left() > import.left());
    assert!(
        reload.right() <= files.right() + 0.5,
        "{reload:?} {files:?}"
    );
}

#[test]
fn there_is_no_linked_files_group() {
    for g in tools::GROUPS {
        assert_ne!(g.title, "Linked files");
        assert_ne!(g.title, "Add");
    }
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s, [1400.0, 900.0], 8, |app| app);
    to_prepare(&mut h);
    h.run_plan();
    assert!(
        h.query_by_role_and_label(Role::Button, "Linked files")
            .is_none()
    );
    assert!(h.query_by_role_and_label(Role::Button, "Add").is_none());
    h.get_by_role_and_label(Role::Button, "Files");
}

#[test]
fn reload_is_reachable_at_every_fold_level() {
    let reload = tools::by_id("reload").unwrap();
    let mut tile = false;
    // 700 pt is below the smallest window, so every group is a tile.
    for width in [1920.0, 1400.0, 1100.0, 1000.0, 900.0, 700.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        select(&s, &[a]);
        let height = if width <= 900.0 { 600.0 } else { 900.0 };
        let mut h = harness_sized(&dir, s, [width, height], 8, |app| app);
        to_prepare(&mut h);
        h.run_plan();
        let mode = layout_mode(&h, GroupId::Files);
        if h.query_by_role_and_label(Role::Button, "Reload").is_some() {
            assert_ne!(mode, Mode::Collapsed, "{width}");
            continue;
        }
        // A tile: its list has the Reload row.
        assert_eq!(mode, Mode::Collapsed, "{width}: Reload is missing");
        tile = true;
        h.get_by_role_and_label(Role::Button, "Files").click();
        h.run_plan();
        h.get_by_label(&reload.row_name());
    }
    assert!(tile, "the tile's list was checked at least once");
}

#[test]
fn snap_is_reachable_at_every_fold_level() {
    let mut tile = false;
    // 700 pt is below the smallest window, so every group is a tile.
    for width in [1920.0, 1400.0, 1100.0, 1000.0, 900.0, 700.0] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        let a = import_square(&s);
        select(&s, &[a]);
        let height = if width <= 900.0 { 600.0 } else { 900.0 };
        let mut h = harness_sized(&dir, s, [width, height], 8, |app| app);
        to_prepare(&mut h);
        h.run_plan();
        let mode = layout_mode(&h, GroupId::Arrange);
        if h.query_by_role_and_label(Role::CheckBox, "Snap").is_some() {
            assert_ne!(mode, Mode::Collapsed, "{width}");
            continue;
        }
        // A tile: the switch and its targets head its list.
        assert_eq!(mode, Mode::Collapsed, "{width}: Snap is missing");
        tile = true;
        h.get_by_role_and_label(Role::Button, "Arrange").click();
        h.run_plan();
        h.get_by_role_and_label(Role::CheckBox, "Snap");
        h.get_by_role_and_label(Role::CheckBox, "Matching sizes");
    }
    assert!(tile, "the tile's list was checked at least once");
}
