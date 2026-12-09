//! The Materials window: where it opens, its size, the list with its sort,
//! search, filters and units, the columns of a narrow window, the footer,
//! and Enter on a row, driven through egui_kittest.

mod common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::materials_window::list::{Column, visible_columns};
use flatcraft::ui::materials_window::{self as mw, text};
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::{Workspace, help, troubleshoot};
use flatcraft_core::test_pattern::{Ladder, PatternTest};
use flatcraft_device::PresetInfo;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::materials::{
    self as engine_materials, AddedResult, CutValues, HiddenPoint, NarrowWhy, RowQuery, Shown,
    Through,
};
use flatcraft_engine::session::Origin;
use flatcraft_engine::troubleshoot::Symptom;
use flatcraft_materials::record::CutResult;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::lower_standard_higher;
use flatcraft_mcp::SharedSession;
use serde_json::json;

fn tall(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a)
}

fn is_open(h: &AppHarness) -> bool {
    app(h).ui.materials.open
}

fn st(h: &AppHarness) -> &mw::MaterialsWindowState {
    &app(h).ui.materials
}

fn st_mut(h: &mut AppHarness) -> &mut mw::MaterialsWindowState {
    &mut app_mut(h).ui.materials
}

/// Opens the window the way Window > Materials does.
fn open(h: &mut AppHarness) {
    let doc = app(h).session.lock().unwrap().doc().id();
    let a = Cmd::Materials.action(doc, &[]).unwrap();
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![a]);
    h.run_plan();
    assert!(is_open(h));
}

fn close(h: &mut AppHarness) {
    h.get_by_role_and_label(Role::Button, text::CLOSE_NAME)
        .click();
    h.run_plan();
    assert!(!is_open(h));
}

/// The first seeded machine: File Output, a Cameo 2 by its preset.
fn file_output(s: &SharedSession) -> MachineId {
    s.lock().unwrap().machines.list[0].id.clone()
}

/// The engine's rows for `q` on the job's machine, by id.
fn engine_ids(s: &SharedSession, q: RowQuery) -> Vec<String> {
    let g = s.lock().unwrap();
    let q = RowQuery {
        machine: Some(g.machines.list[0].id.clone()),
        ..q
    };
    flatcraft_engine::materials::rows(&g, &q)
        .into_iter()
        .map(|r| r.id)
        .collect()
}

fn search(h: &mut AppHarness, what: &str) {
    h.get_by_role_and_label(Role::TextInput, text::SEARCH)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, text::SEARCH)
        .type_text(what);
    h.run_plan();
}

#[test]
fn the_window_opens_from_each_entry_point() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);

    // The shortcut: Cmd+Shift+M, the key of Window > Materials.
    let row = help::SHORTCUTS
        .iter()
        .find(|r| r.what == text::TITLE)
        .unwrap();
    assert_eq!(row.key(), Some(egui::Key::M));
    assert!(row.modifiers.command && row.modifiers.shift);
    if cfg!(target_os = "macos") {
        // The menu bar owns the key there: its item runs the row's action.
        open(&mut h);
    } else {
        h.key_press_modifiers(
            egui::Modifiers::COMMAND | egui::Modifiers::SHIFT,
            egui::Key::M,
        );
        h.run_plan();
        assert!(is_open(&h), "Cmd+Shift+M");
    }
    close(&mut h);

    // The Window menu.
    open(&mut h);
    close(&mut h);

    // The material picker's last entry, on the Cut bar: the window opens
    // on the job's material.
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    h.get_by_label("Material").click();
    h.run_plan();
    // The last entry: below the fold of the list.
    h.get_by_label(text::BROWSE).scroll_to_me();
    h.run_plan();
    h.get_by_label(text::BROWSE).click();
    h.run_plan();
    assert!(is_open(&h), "Browse materials...");
    let material = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));
    close(&mut h);

    // The Job card's button on the material row.
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    st_mut(&mut h).selected = None;
    h.get_by_role_and_label(Role::Button, text::OPEN_IN).click();
    h.run_plan();
    assert!(is_open(&h), "the Job card");
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));
    close(&mut h);

    // The Materials row in Settings, over the Settings window.
    h.get_by_role_and_label(Role::Button, "Settings").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Tab, "Cutting").click();
    h.run_plan();
    // The default material's picker sets a setting, not the job: no
    // "Browse materials..." there; the Materials row opens the window.
    h.get_by_label("Default material").click();
    h.run_plan();
    assert!(h.query_by_label("Copy paper").is_some(), "its list is open");
    assert!(h.query_by_label(text::BROWSE).is_none());
    h.get_by_label("Default material").click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, text::SETTINGS_OPEN)
        .click();
    h.run_plan();
    assert!(is_open(&h), "Settings");
    assert!(app(&h).ui.show_settings, "Settings stays open under it");
    // Escape closes the Materials window only.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(!is_open(&h));
    assert!(app(&h).ui.show_settings);
    h.get_by_role_and_label(Role::Button, "Cancel").click();
    h.run_plan();

    // The troubleshooter's force item, over the troubleshooter.
    app_mut(&mut h).ui.workspace = Workspace::Cut;
    h.run_plan();
    h.get_by_role_and_label(Role::Button, troubleshoot::LABEL)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, Symptom::NotThrough.label())
        .click();
    h.run_plan();
    st_mut(&mut h).selected = None;
    h.get_by_role_and_label(Role::Button, text::TROUBLESHOOT_OPEN)
        .click();
    h.run_plan();
    assert!(is_open(&h), "the troubleshooter");
    assert!(app(&h).ui.troubleshoot.open, "the helper stays under it");
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));
    close(&mut h);
    assert!(app(&h).ui.troubleshoot.open);
}

#[test]
fn the_window_size_is_the_fixed_size() {
    assert_eq!(mw::SIZE, egui::vec2(1040.0, 760.0));
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    let rect = st(&h).rect.unwrap();
    assert_eq!(rect.size(), mw::SIZE);
    // A small screen keeps a margin around it.
    assert_eq!(
        mw::window_size(egui::vec2(800.0, 600.0)),
        egui::vec2(768.0, 568.0)
    );
}

#[test]
fn rows_are_types_and_products_sorted_by_group_type_brand() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    let ids = st(&h).shown_ids();
    assert_eq!(ids, engine_ids(&s, RowQuery::default()));
    assert_eq!(ids.len(), 14 + 6, "one row per type and per product");
    assert_eq!(st(&h).sort, None, "the engine's order");
    // A type's products come right after it, and the groups keep their
    // order.
    let g = s.lock().unwrap();
    let data = &g.materials.data;
    let group = |id: &str| {
        let m = data.material_ref(id).unwrap();
        flatcraft_materials::facts::MaterialGroup::ALL
            .iter()
            .position(|x| *x == m.group)
    };
    for w in ids.windows(2) {
        assert!(group(&w[0]) <= group(&w[1]), "{w:?}");
    }
    let at = |id: &str| ids.iter().position(|x| x == id).unwrap();
    let vinyl = at("adhesive-vinyl-permanent");
    // The type comes before its products.
    assert!(at("orafol-oracal-651-eu") > vinyl);
    assert!(at("orafol-oracal-651-us") > at("orafol-oracal-651-eu"));
    // The Brand cell of a type says Any.
    drop(g);
    assert_eq!(
        st(&h).cell_text("copy-paper", Column::Brand).as_deref(),
        Some(text::ANY)
    );
}

#[test]
fn clicking_a_header_sorts_and_again_reverses() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    let products = |h: &AppHarness| -> Vec<String> {
        st(h)
            .shown_ids()
            .into_iter()
            .filter_map(|id| st(h).cell_text(&id, Column::Product))
            .collect()
    };
    h.get_by_role_and_label(Role::Button, text::COL_PRODUCT)
        .click();
    h.run_plan();
    assert_eq!(st(&h).sort, Some((Column::Product, false)));
    let up = products(&h);
    let named: Vec<&String> = up.iter().filter(|p| *p != text::NONE).collect();
    assert_eq!(named.len(), 6);
    let mut sorted = named.clone();
    sorted.sort_by_key(|p| p.to_lowercase());
    assert_eq!(named, sorted);
    // Types have no product: they go last.
    assert!(up[..6].iter().all(|p| p != text::NONE), "{up:?}");
    h.get_by_role_and_label(Role::Button, text::COL_PRODUCT)
        .click();
    h.run_plan();
    assert_eq!(st(&h).sort, Some((Column::Product, true)));
    let down = products(&h);
    let named_down: Vec<&String> = down.iter().filter(|p| *p != text::NONE).collect();
    let mut reversed = sorted.clone();
    reversed.reverse();
    assert_eq!(named_down, reversed);
    assert!(down[..6].iter().all(|p| p != text::NONE), "still last");
    // A third click goes back to the grouped order.
    h.get_by_role_and_label(Role::Button, text::COL_PRODUCT)
        .click();
    h.run_plan();
    assert_eq!(st(&h).sort, None);
    assert_eq!(st(&h).shown_ids(), engine_ids(&s, RowQuery::default()));
}

#[test]
fn typing_in_search_filters_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    search(&mut h, "651");
    assert_eq!(
        st(&h).shown_ids(),
        ["orafol-oracal-651-eu", "orafol-oracal-651-us"]
    );
    // The search card's examples find rows.
    for word in text::SEARCH_EXAMPLES {
        assert!(text::SEARCH_HINT.contains(word), "{word}");
        let found = engine_ids(
            &s,
            RowQuery {
                query: word.into(),
                ..RowQuery::default()
            },
        );
        assert!(!found.is_empty(), "{word} finds nothing");
    }
    // Typing in the field never uses a row: Enter stays the field's.
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert!(is_open(&h));
}

#[test]
fn filters_narrow_the_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = file_output(&s);
    {
        let mut g = s.lock().unwrap();
        // A setting for copy paper (also a cut that worked), and a cut
        // of vellum that worked without a setting.
        g.save_as_my_setting(
            "copy-paper",
            &machine,
            CutValues {
                speed: 5,
                force: 10,
                passes: 1,
                blade_depth: None,
            },
        )
        .unwrap();
        g.add_result(AddedResult {
            material: "vellum".into(),
            machine: machine.clone(),
            blade_depth: None,
            speed: 5,
            force: 8,
            passes: 1,
            through: Through::Yes,
            backing: None,
            month: "2026-11".into(),
            also_my_setting: false,
        })
        .unwrap();
    }
    let mut h = tall(&dir, &s);
    open(&mut h);
    let all = st(&h).shown_ids().len();
    // The filter bar shows every filter.
    for name in [text::MACHINE, text::TYPE, text::BRAND, text::SHOWN] {
        assert!(h.query_all_by_label(name).count() > 0, "{name}");
    }

    st_mut(&mut h).type_filter = Some("adhesive-vinyl-permanent".into());
    h.run_plan();
    let ids = st(&h).shown_ids();
    assert_eq!(
        ids,
        engine_ids(
            &s,
            RowQuery {
                type_id: Some("adhesive-vinyl-permanent".into()),
                ..RowQuery::default()
            }
        )
    );
    assert!(ids.len() < all && ids.contains(&"adhesive-vinyl-permanent".to_string()));
    st_mut(&mut h).type_filter = None;

    st_mut(&mut h).brand_filter = Some("ORAFOL".into());
    h.run_plan();
    assert_eq!(st(&h).shown_ids().len(), 6, "the products of ORAFOL");
    st_mut(&mut h).brand_filter = None;

    for (shown, must) in [
        (Shown::HasMySetting, vec!["copy-paper"]),
        (Shown::TriedHere, vec!["copy-paper", "vellum"]),
        (Shown::StartingGuessesOnly, vec![]),
    ] {
        st_mut(&mut h).shown = shown;
        h.run_plan();
        let ids = st(&h).shown_ids();
        assert_eq!(
            ids,
            engine_ids(
                &s,
                RowQuery {
                    shown,
                    ..RowQuery::default()
                }
            ),
            "{shown:?}"
        );
        assert!(ids.len() < all, "{shown:?} narrows");
        for id in must {
            assert!(ids.contains(&id.to_string()), "{shown:?}: {id}");
        }
        if shown == Shown::HasMySetting {
            assert_eq!(ids, ["copy-paper"]);
        }
        if shown == Shown::StartingGuessesOnly {
            assert!(!ids.contains(&"copy-paper".to_string()));
        }
    }
}

#[test]
fn units_switch_shows_grams_and_mm_s() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    search(&mut h, "copy");
    let cell = |h: &AppHarness| st(h).cell_text("copy-paper", Column::Suggests).unwrap();
    assert_eq!(cell(&h), "5 · 10 · 1");
    // The machine's numbers are named after its model.
    h.get_by_role_and_label(Role::Button, "Cameo 2");
    h.get_by_role_and_label(Role::Button, text::GRAMS).click();
    h.run_plan();
    assert_eq!(cell(&h), "50 mm/s · 70 g · 1");
    h.get_by_role_and_label(Role::Button, "Cameo 2").click();
    h.run_plan();
    assert_eq!(cell(&h), "5 · 10 · 1");
}

/// Adds a machine of the export preset `preset` and returns it.
fn export_machine(s: &SharedSession, preset: &str) -> MachineId {
    let mut g = s.lock().unwrap();
    let info = PresetInfo {
        id: preset.into(),
        name: "Cricut Design Space (SVG)".into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| id = Some(m.add(&info, true)));
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

#[test]
fn the_units_switch_is_dimmed_for_an_export_machine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cricut = export_machine(&s, "cricut-design-space-svg");
    let mut h = tall(&dir, &s);
    open(&mut h);
    assert!(!disabled_button(&h, text::GRAMS));
    st_mut(&mut h).machine = Some(cricut);
    h.run_plan();
    assert!(disabled_button(&h, text::GRAMS));
    assert!(disabled_button(&h, text::MACHINE_UNITS));
    // FlatCraft has no numbers for this app: nothing is made up.
    assert_eq!(
        st(&h).cell_text("copy-paper", Column::Suggests).as_deref(),
        Some(text::NONE)
    );
    // The dimmed switch and the empty value cells say why, plainly.
    assert_eq!(text::EXPORT_NO_VALUES, text::UNITS_EXPORT_WHY);
    assert!(text::UNITS_EXPORT_WHY.contains("cuts from its own app"));
    assert!(text::UNITS_EXPORT_WHY.contains("Pick a machine FlatCraft cuts with"));
    assert!(!text::UNITS_EXPORT_WHY.contains("grams"));
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
    h.get_by_role_and_label(Role::Button, text::GRAMS).hover();
    h.run_plan();
    assert!(shows(&h, "cuts from its own app"), "the dimmed card");
}

/// True when some node's label or value contains `text` (a hover card).
fn shows(h: &AppHarness, text: &str) -> bool {
    h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().is_some_and(|l| l.contains(text)) || a.value().is_some_and(|v| v.contains(text))
    })
}

#[test]
fn opening_on_a_material_clears_what_hides_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    search(&mut h, "651");
    st_mut(&mut h).shown = Shown::HasMySetting;
    st_mut(&mut h).brand_filter = Some("ORAFOL".into());
    h.run_plan();
    close(&mut h);
    let material = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    assert!(!st(&h).shown_ids().contains(&material), "hidden first");
    h.get_by_role_and_label(Role::Button, text::OPEN_IN).click();
    h.run_plan();
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));
    assert!(st(&h).shown_ids().contains(&material), "listed");
    assert!(st(&h).query.is_empty());
    assert_eq!(st(&h).shown, Shown::Everything);
    // The detail panel shows it, not "Pick a material...".
    assert!(h.query_by_label(text::PICK_ONE).is_none());
    let name = st(&h).cell_text(&material, Column::Type).unwrap();
    assert!(h.query_all_by_label(&name).count() >= 2, "row and details");
}

#[test]
fn a_blade_change_builds_the_rows_again() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let machine = file_output(&s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            "copy-paper",
            &machine,
            CutValues {
                speed: 5,
                force: 10,
                passes: 1,
                blade_depth: None,
            },
        )
        .unwrap();
    let mut h = tall(&dir, &s);
    open(&mut h);
    assert_eq!(
        st(&h)
            .cell_text("copy-paper", Column::YourSetting)
            .as_deref(),
        Some("5 · 10 · 1")
    );
    let builds = st(&h).builds();
    // Another blade in the machine (no revision of the material data):
    // the setting was made with the other one, so it does not count.
    s.lock().unwrap().machines.list[0].blade = Some("another-blade".into());
    h.run_plan();
    assert!(st(&h).builds() > builds);
    assert_eq!(
        st(&h)
            .cell_text("copy-paper", Column::YourSetting)
            .as_deref(),
        Some(text::NONE)
    );
}

fn disabled_button(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .is_disabled()
}

#[test]
fn a_narrow_window_drops_columns_from_the_right() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [760.0, 900.0], 8, |a| a);
    open(&mut h);
    let narrow = st(&h).columns().to_vec();
    assert!(!narrow.contains(&Column::MatTack));
    assert!(!narrow.contains(&Column::Backing));
    assert!(h.query_by_label(text::COL_MAT_TACK).is_none());
    assert!(h.query_by_label(text::COL_BACKING).is_none());
    // Dropped from the right: what is left starts at Brand.
    assert_eq!(narrow, Column::ALL[..narrow.len()]);
    // Every head that shows sits inside the list, left of the details.
    let window = st(&h).rect.unwrap();
    let detail_left = window.right() - flatcraft::ui::metrics::RIGHT_PANEL_W;
    for c in &narrow {
        let r = h.get_by_role_and_label(Role::Button, c.label()).rect();
        assert!(r.right() <= detail_left, "{c:?} reaches into the details");
    }

    // At the full size every column that fits shows: more than here.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    let wide = st(&h).columns().to_vec();
    assert!(wide.len() > narrow.len());
    assert!(wide.contains(&Column::Confidence), "{wide:?}");
    assert_eq!(wide, Column::ALL[..wide.len()]);
    assert_eq!(visible_columns(f32::MAX), Column::ALL);
    assert_eq!(visible_columns(0.0), [Column::Brand]);
}

#[test]
fn the_footer_counts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    h.get_by_label("14 types · 6 products · 0 reports · 0 of your cuts");
    h.get_by_role_and_label(Role::Button, text::NEW_MATERIAL);
    // The rows are built once, not on every frame.
    let builds = st(&h).builds();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(st(&h).builds(), builds);
}

#[test]
fn enter_on_a_row_uses_it_in_this_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    search(&mut h, "vellum");
    h.get_by_role_and_label(Role::ListItem, "Vellum, any brand")
        .click();
    h.run_plan();
    assert_eq!(st(&h).selected.as_deref(), Some("vellum"));
    let before = undo_len(&s);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let step = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    assert_eq!(step, "vellum");
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    // A short notice says so.
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == text::used("Vellum")),
        "the notice"
    );

    // On Home there is no document: Enter does nothing.
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    st_mut(&mut h).selected = Some("copy-paper".into());
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let step = s
        .lock()
        .unwrap()
        .doc()
        .document
        .job
        .primary()
        .material_id
        .clone();
    assert_eq!(step, "vellum");
}

// ---------------------------------------------------------------- detail panel

/// The details of the selected material, as the panel shows them.
fn detail(h: &AppHarness) -> flatcraft_engine::materials::Detail {
    st(h).detail().expect("details").clone()
}

/// Selects `id` in the window.
fn pick(h: &mut AppHarness, id: &str) {
    st_mut(h).selected = Some(id.into());
    h.run_plan();
}

/// Cards show at once.
fn quick_cards(h: &mut AppHarness) {
    h.ctx
        .global_style_mut(|s| s.interaction.tooltip_delay = 0.0);
}

/// Scrolls the button `name` into view and clicks it.
fn press(h: &mut AppHarness, name: &str) {
    h.get_by_role_and_label(Role::Button, name).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::Button, name).click();
    h.run_plan();
}

/// Hovers the node `role` named `name` and tells whether a shown text
/// contains `text`; then moves the pointer away.
fn card_says(h: &mut AppHarness, role: Role, name: &str, text: &str) -> bool {
    h.get_by_role_and_label(role, name).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(role, name).hover();
    h.run_plan();
    h.run_plan();
    let found = shows(h, text);
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

/// Whether the card of `name` has a line that is exactly `text`.
fn card_is(h: &mut AppHarness, role: Role, name: &str, text: &str) -> bool {
    h.get_by_role_and_label(role, name).scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(role, name).hover();
    h.run_plan();
    h.run_plan();
    let found = h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().as_deref() == Some(text) || a.value().as_deref() == Some(text)
    });
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

/// Opens a folded section of the detail panel by its header's name.
fn unfold(h: &mut AppHarness, name: &str) {
    press(h, name);
}

/// The active step of the active document.
fn active_step(s: &SharedSession) -> flatcraft_core::document::Step {
    let g = s.lock().unwrap();
    let doc = &g.doc().document;
    let id = doc.active_step();
    doc.job.steps.iter().find(|st| st.id == id).unwrap().clone()
}

fn set_material(s: &SharedSession, id: &str) {
    run_cmd(s, "job.set_material", json!({ "id": id }));
}

fn run_cmd(s: &SharedSession, cmd: &str, params: serde_json::Value) -> serde_json::Value {
    s.lock()
        .unwrap()
        .execute(cmd, params, Origin::User)
        .unwrap()
}

fn save_setting(s: &SharedSession, material: &str, force: u8) {
    let m = file_output(s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            material,
            &m,
            CutValues {
                speed: 5,
                force,
                passes: 1,
                blade_depth: None,
            },
        )
        .unwrap();
}

/// A result of copy paper at `force` that went `through`.
fn add_paper(s: &SharedSession, force: u8, through: Through) {
    let machine = file_output(s);
    s.lock()
        .unwrap()
        .add_result(AddedResult {
            material: "copy-paper".into(),
            machine,
            blade_depth: None,
            speed: 5,
            force,
            passes: 1,
            through,
            backing: None,
            month: "2026-11".into(),
            also_my_setting: false,
        })
        .unwrap();
}

/// Cuts a force ladder of copy paper (`ladder` when given, else the one
/// the command picks; `narrow` for "Narrow it down"), sends it and
/// returns the entry and the index of the ladder's first run.
fn cut_a_ladder(
    s: &SharedSession,
    ladder: Option<Ladder>,
    narrow: bool,
) -> (flatcraft_engine::cutlog::CutEntry, u32) {
    let added = run_cmd(
        s,
        "materials.force_ladder",
        json!({ "id": "copy-paper", "narrow": narrow }),
    );
    if let Some(l) = ladder {
        run_cmd(
            s,
            "object.set_test_pattern",
            json!({ "id": added["id"], "ladder": { "start_force": l.start_force, "step": l.step, "count": l.count } }),
        );
    }
    let step = added["step"].as_u64().unwrap() as u32;
    run_cmd(s, "job.send", json!({}));
    let e = s.lock().unwrap().cut_log().entries.last().unwrap().clone();
    let first = e
        .steps
        .iter()
        .position(|st| st.step_id == Some(step) && st.ladder.is_some())
        .unwrap() as u32;
    (e, first)
}

/// A rated wide ladder of copy paper: 1 to 13 in steps of 2, shallow
/// below 5, worked from 5 on.
fn rated_wide_ladder(s: &SharedSession) {
    let wide = Ladder {
        start_force: 1,
        step: 2,
        count: 7,
    };
    let (e, first) = cut_a_ladder(s, Some(wide), false);
    use CutResult::*;
    let squares = [
        (1, Some(TooShallow)),
        (3, Some(TooShallow)),
        (5, Some(Worked)),
        (7, Some(Worked)),
        (9, Some(Worked)),
        (11, Some(Worked)),
        (13, Some(Worked)),
    ];
    s.lock()
        .unwrap()
        .record_ladder(&e.id, first, &squares)
        .unwrap();
}

#[test]
fn nothing_selected_says_pick_a_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    st_mut(&mut h).selected = None;
    h.run_plan();
    h.get_by_label(text::PICK_ONE);
    assert!(h.query_by_label(text::ACTIONS_TITLE).is_none());
    pick(&mut h, "copy-paper");
    assert!(h.query_by_label(text::PICK_ONE).is_none());
    let name = detail(&h).material.display_name();
    assert!(h.query_all_by_label(&name).count() >= 1, "the heading");
    h.get_by_role_and_label(Role::Button, text::SUGGESTS_TITLE);
    h.get_by_role_and_label(Role::Button, text::ACTIONS_TITLE);
}

#[test]
fn the_detail_shows_setting_suggestion_range_and_word() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    save_setting(&s, "copy-paper", 10);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let d = detail(&h);
    let SettingState::Active(set) = &d.setting else {
        panic!("a setting: {:?}", d.setting)
    };
    // Your setting: the values and the day of its cut, not only the month.
    h.get_by_role_and_label(Role::Button, text::SETTING_NAME);
    assert!(
        h.query_all_by_label("speed 5 · force 10 · 1 pass").count() >= 1,
        "the setting's values"
    );
    h.get_by_label(&text::setting_from(&text::day_words(
        &flatcraft::ui::outcome::day(&set.at),
    )));
    // Side by side with FlatCraft's suggestion, its range, word and count.
    let sug = d.pools[0].1.clone().unwrap();
    h.get_by_role_and_label(Role::Button, text::SUGGESTS_TITLE);
    h.get_by_label(&text::range(
        &sug.range.0.to_string(),
        &sug.range.1.to_string(),
    ));
    h.get_by_label(&text::confidence(
        sug.confidence.word(),
        sug.counts.total,
        sug.counts.own,
    ));
    assert!(sug.counts.own >= 1);
    // A material nobody cut: no setting, the starting guess.
    pick(&mut h, "vellum");
    assert!(
        h.query_by_label(text::SETTING_NAME).is_none(),
        "no Your setting section"
    );
    h.get_by_label(&text::confidence("Starting guess", 0, 0));
}

#[test]
fn lower_standard_higher_set_the_active_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    let sug = detail(&h).pools[0].1.clone().unwrap();
    let range = s
        .lock()
        .unwrap()
        .profiles
        .plotter("file-output-gpgl-cameo2")
        .unwrap()
        .force_range;
    let [lower, standard, higher] = lower_standard_higher(&sug, range);
    assert!(lower < higher, "{lower} {standard} {higher}");
    for (name, force) in [
        (text::HIGHER, higher),
        (text::LOWER, lower),
        (text::STANDARD, standard),
    ] {
        let before = undo_len(&s);
        press(&mut h, name);
        let step = active_step(&s);
        assert_eq!(step.force, Some(force), "{name}");
        assert_eq!(step.speed, Some(sug.speed), "{name}");
        assert_eq!(step.passes, Some(sug.passes), "{name}");
        assert_eq!(undo_len(&s), before + 1, "{name}: one undo step");
    }
    // Another material in the window: its numbers would land on copy
    // paper, so the buttons rest until it is in the job.
    pick(&mut h, "vellum");
    assert!(disabled_button(&h, text::HIGHER));
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::Button,
        text::HIGHER,
        &text::other_material("Copy paper")
    ));
    press(&mut h, text::USE_IN_JOB);
    assert_eq!(active_step(&s).material_id, "vellum");
    assert!(!disabled_button(&h, text::HIGHER));
    assert!(disabled_button(&h, text::USE_IN_JOB), "it is in the job");
    // Another machine than the job's: its numbers are not the job's.
    let other = {
        let mut g = s.lock().unwrap();
        let info = PresetInfo {
            id: "file-output-gpgl-cameo2".into(),
            name: "Second Cameo".into(),
            system: true,
            inherits: None,
            simulator: false,
            developer: false,
            import_hint: None,
        };
        let dir = g.config_dir.clone();
        let mut id = None;
        let (fresh, written) =
            Machines::update(&dir, &g.machines, |m| id = Some(m.add(&info, true)));
        written.unwrap();
        g.machines = fresh;
        id.unwrap()
    };
    let name = s.lock().unwrap().machines.get(&other).unwrap().name.clone();
    st_mut(&mut h).machine = Some(other);
    h.run_plan();
    assert!(disabled_button(&h, text::HIGHER));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::HIGHER,
        &text::other_machine(&name, &file_output_name(&s))
    ));
}

#[test]
fn job_actions_are_dimmed_without_a_document() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    save_setting(&s, "copy-paper", 10);
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    for name in [
        text::USE_THIS,
        text::LOWER,
        text::STANDARD,
        text::HIGHER,
        text::USE_IN_JOB,
        text::SAVE_SETTING,
    ] {
        assert!(disabled_button(&h, name), "{name}");
    }
    // A force ladder makes its own document.
    assert!(!disabled_button(&h, text::LADDER));
    quick_cards(&mut h);
    for name in [text::LOWER, text::USE_IN_JOB, text::SAVE_SETTING] {
        assert!(
            card_says(&mut h, Role::Button, name, text::NO_DOCUMENT),
            "{name}"
        );
    }
    assert_eq!(
        text::NO_DOCUMENT,
        "Open a project first: these set the values of the job you are working on."
    );
}

#[test]
fn cut_a_force_ladder_without_a_document_makes_one() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // The open document is not empty, so a new one is made.
    import_square(&s);
    let (old, old_steps) = {
        let g = s.lock().unwrap();
        (g.doc().id(), g.doc().document.job.steps.len())
    };
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    press(&mut h, text::LADDER);
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 2, "a new document");
    assert_ne!(g.doc().id(), old);
    assert!(g.doc().path.is_none(), "untitled");
    let steps = &g.doc().document.job.steps;
    let ladder = steps.last().unwrap();
    assert_eq!(ladder.name, engine_materials::LADDER_STEP);
    assert_eq!(ladder.material_id, "copy-paper");
    let i = g.doc_index(old).unwrap();
    assert_eq!(g.docs[i].document.job.steps.len(), old_steps, "untouched");
    assert_eq!(g.docs[i].document.objects.len(), 1);
    drop(g);
    assert!(!is_open(&h), "the window steps aside for the ladder");
    assert_eq!(app(&h).ui.workspace, Workspace::Prepare);
}

#[test]
fn cut_a_force_ladder_adds_a_step_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    let (docs, steps) = {
        let g = s.lock().unwrap();
        (g.docs.len(), g.doc().document.job.steps.len())
    };
    open(&mut h);
    pick(&mut h, "vellum");
    let before = undo_len(&s);
    press(&mut h, text::LADDER);
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), docs, "the same document");
    let job = &g.doc().document.job;
    assert_eq!(job.steps.len(), steps + 1);
    let last = job.steps.last().unwrap();
    assert_eq!(last.name, engine_materials::LADDER_STEP);
    assert_eq!(last.material_id, "vellum");
    let o = g
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.step == last.id)
        .unwrap();
    let p = o.test_pattern.as_ref().unwrap();
    assert_eq!(
        p.tests,
        std::collections::BTreeSet::from([PatternTest::ForceLadder]),
        "the force ladder alone"
    );
}

#[test]
fn narrow_it_down_is_dimmed_until_a_rated_wide_ladder() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    quick_cards(&mut h);
    // Always there, dimmed with the reason the engine gives.
    assert!(disabled_button(&h, text::NARROW));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::NARROW,
        text::NARROW_NO_LADDER
    ));
    // Each reason has its own card.
    let whys = [
        NarrowWhy::NoData,
        NarrowWhy::NoRatedLadder,
        NarrowWhy::RangeNarrow,
        NarrowWhy::EdgeNarrowed,
    ]
    .map(text::narrow_why);
    for (i, w) in whys.iter().enumerate() {
        assert!(w.ends_with('.') && !w.contains('\u{2014}'), "{w}");
        assert!(!whys[..i].contains(w), "{w} twice");
    }
    // After a rated wide ladder there is an edge to narrow.
    rated_wide_ladder(&s);
    h.run_plan();
    assert!(!disabled_button(&h, text::NARROW));
    let steps = s.lock().unwrap().doc().document.job.steps.len();
    press(&mut h, text::NARROW);
    let g = s.lock().unwrap();
    let job = &g.doc().document.job;
    assert_eq!(job.steps.len(), steps + 1);
    let last = job.steps.last().unwrap();
    assert_eq!(last.name, engine_materials::LADDER_STEP);
    let o = g
        .doc()
        .document
        .objects
        .iter()
        .find(|o| o.step == last.id)
        .unwrap();
    assert_eq!(o.test_pattern.as_ref().unwrap().ladder.step, 1);
}

#[test]
fn own_contradictions_are_named() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_paper(&s, 9, Through::Yes);
    add_paper(&s, 9, Through::No);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let line = detail(&h).disagree.expect("a disagreement");
    assert_eq!(
        line,
        "Your cuts disagree: force 9 worked once and was too shallow once. A new blade, a different roll?"
    );
    h.get_by_label(&line);
    quick_cards(&mut h);
    assert!(card_says(&mut h, Role::Label, &line, text::DISAGREE_HINT));
}

#[test]
fn hidden_points_fold_at_the_end_with_a_count() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for force in [8, 9, 10, 11] {
        add_paper(&s, force, Through::Yes);
    }
    {
        let mut g = s.lock().unwrap();
        let ids: Vec<String> = g
            .cut_log()
            .records()
            .iter()
            .map(|r| r.local.id.clone())
            .collect();
        for id in &ids[1..] {
            g.set_hidden(
                HiddenPoint::Own {
                    record_id: id.clone(),
                    cut: 0,
                },
                true,
            )
            .unwrap();
        }
    }
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let d = detail(&h);
    assert_eq!(d.hidden, 3);
    // The month reads as a word month: "Dec 2026", not "2026-12".
    let month = text::month(&d.cuts[0].month);
    assert_ne!(month, d.cuts[0].month);
    assert!(d.cuts.last().unwrap().hidden, "hidden at the end");
    let n = detail(&h).cuts.len();
    unfold(&mut h, &text::cuts_title(n));
    let line = format!("Your added result, {month}: worked.");
    assert!(
        h.query_all_by_label_contains(&line).next().is_some(),
        "{line}"
    );
    let buttons = |h: &AppHarness, label: &str| {
        h.query_all_by_role(Role::Button)
            .filter(|n| {
                n.accesskit_node()
                    .label()
                    .is_some_and(|l| l.starts_with(&format!("{label}: ")))
            })
            .count()
    };
    // One shown cut; the three hidden ones are folded under "3 hidden".
    assert_eq!(buttons(&h, text::LEAVE_OUT), 1);
    assert_eq!(buttons(&h, text::PUT_BACK), 0);
    unfold(&mut h, &text::hidden(3));
    assert_eq!(buttons(&h, text::PUT_BACK), 3);
    // Put one back: it counts again.
    let name = h
        .query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| l.starts_with(&format!("{}: ", text::PUT_BACK)))
        .unwrap();
    press(&mut h, &name);
    assert_eq!(detail(&h).hidden, 2);
    h.get_by_role_and_label(Role::Button, &text::hidden(2));
    assert_eq!(buttons(&h, text::LEAVE_OUT), 2);
}

#[test]
fn a_worked_ladder_square_can_become_my_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    set_material(&s, "copy-paper");
    rated_wide_ladder(&s);
    let machine = file_output(&s);
    // Ladder squares never make a setting on their own.
    assert!(matches!(
        s.lock().unwrap().your_setting("copy-paper", &machine, None),
        SettingState::None
    ));
    let mut h = tall(&dir, &s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    let n = detail(&h).cuts.len();
    unfold(&mut h, &text::cuts_title(n));
    let save = |h: &AppHarness| -> Vec<String> {
        h.query_all_by_role(Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .filter(|l| l.starts_with(&format!("{}: ", text::SAVE_SETTING)))
            .collect()
    };
    // Only the five squares that worked offer it.
    let offered = save(&h);
    assert_eq!(offered.len(), 5, "{offered:?}");
    let seven = offered
        .iter()
        .find(|l| l.contains("force 7."))
        .unwrap()
        .clone();
    press(&mut h, &seven);
    match s.lock().unwrap().your_setting("copy-paper", &machine, None) {
        SettingState::Active(set) => assert_eq!(set.force, 7),
        other => panic!("{other:?}"),
    }
    assert!(
        app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text == text::saved_setting("Copy paper")),
        "the notice"
    );
}

#[test]
fn the_suggestion_card_names_the_type_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    save_setting(&s, "adhesive-vinyl-permanent", 10);
    let product = engine_ids(
        &s,
        RowQuery {
            type_id: Some("adhesive-vinyl-permanent".into()),
            ..RowQuery::default()
        },
    )
    .into_iter()
    .find(|id| id != "adhesive-vinyl-permanent")
    .unwrap();
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &product);
    let d = detail(&h);
    let hint = "You have a setting for Adhesive vinyl (permanent): speed 5, force 10.";
    assert_eq!(d.type_hint.as_deref(), Some(hint));
    let sug = d.pools[0].1.clone().unwrap();
    let p = if sug.passes == 1 { "pass" } else { "passes" };
    let mut line = format!(
        "speed {} · force {} · {} {p}",
        sug.speed, sug.force, sug.passes
    );
    if let Some(d) = sug.blade_depth {
        line.push_str(&format!(" · blade {d}"));
    }
    quick_cards(&mut h);
    // The values line's card ends with the type's setting.
    let grams = match sug.speed_mm_s {
        Some(v) => format!("About {:.0} g at {v:.0} mm/s.", sug.grams),
        None => format!("About {:.0} g.", sug.grams),
    };
    let card = format!("{} {grams} {hint}", text::SUGGESTION_HINT);
    assert!(card_is(&mut h, Role::Label, &line, &card), "{card}");
    assert!(card_says(&mut h, Role::Button, text::SUGGESTS_TITLE, hint));
}

#[test]
fn every_detail_action_has_its_card() {
    let cards = [
        text::SETTING_HINT,
        text::SUGGESTION_HINT,
        text::SAVE_SETTING_HINT,
        text::LSH_HINT,
        text::LADDER_HINT,
        text::NARROW_HINT,
        text::ADD_RESULT_HINT,
        text::STARTING_GUESS_HINT,
        text::DIALLED_IN_HINT,
        text::A_FEW_CUTS_HINT,
        text::WELL_TESTED_HINT,
        text::USE_THIS_HINT,
        text::USE_THIS_NO_SETTING,
        text::USE_IN_JOB_HINT,
        text::USE_IN_JOB_ALREADY,
        text::COPY_HINT,
        text::EDIT_HINT,
        text::DELETE_HINT,
        text::LINK_HINT,
        text::LINK_NO_MATCH,
        text::LINK_BUILT_IN,
        text::LINK_NEW_KIND,
        text::UNLINK_HINT,
        text::NO_DOCUMENT,
        text::PIN_HINT,
        text::UNPIN_HINT,
        text::RANGE_HINT,
        text::POOLS_HINT,
        text::DISAGREE_HINT,
        text::NO_SUGGESTION,
        text::FACTS_HINT,
        text::FACT_CUT_HINT,
        text::FACT_GRAMMAGE_HINT,
        text::FACT_OVERCUT_HINT,
        text::FACT_FROM_BACK_HINT,
        text::TIPS_HINT,
        text::NO_TIPS,
        text::NOTES_HINT,
        text::CUTS_HINT,
        text::NO_CUTS,
        text::HIDDEN_HINT,
        text::CUT_HINT,
        text::LEAVE_OUT_HINT,
        text::PUT_BACK_HINT,
        text::HIDE_POINT_HINT,
        text::SHOW_POINT_HINT,
        text::DELETE_RESULT_HINT,
        text::SAVE_CUT_HINT,
        text::CUT_OTHER_BLADE,
        text::CUT_OLD_BLADE,
        text::NARROW_NO_DATA,
        text::NARROW_NO_LADDER,
        text::NARROW_RANGE_NARROW,
        text::NARROW_EDGE_DONE,
        text::NO_RANGE,
        engine_materials::LADDER_NEEDS_MACHINE,
        engine_materials::BUILT_IN,
        engine_materials::ALREADY_YOURS,
    ];
    for c in cards {
        assert!(!c.is_empty());
        assert!(c.ends_with('.'), "{c}");
        assert!(!c.contains('\u{2014}'), "{c}");
    }
    for c in [
        text::other_material("Vellum"),
        text::other_machine("My Cameo", "File Output"),
        text::cut_elsewhere("My Cameo"),
        text::heading_hint("My Cameo"),
        text::setting_from(&text::day_words("2026-12-03")),
        text::range("8", "11"),
        text::linked("My vinyl"),
        text::saved_setting("Vellum"),
        text::ladder_added("Vellum"),
    ] {
        assert!(c.ends_with('.') && !c.contains('\u{2014}'), "{c}");
    }
    // The verbatim copy of the spec.
    assert_eq!(text::range("8", "11"), "Works from about 8 to 11.");
    assert_eq!(text::month("2026-12"), "Dec 2026");
    assert_eq!(text::month("2026-01"), "Jan 2026");
    assert_eq!(text::month("someday"), "someday");
    assert_eq!(
        engine_materials::LADDER_NEEDS_MACHINE,
        "A force ladder needs a machine FlatCraft drives. Pick a plotter in the job first."
    );

    // Each button of the panel shows its card on hover.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    save_setting(&s, "copy-paper", 10);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    quick_cards(&mut h);
    for (name, card) in [
        (text::PIN, text::PIN_HINT),
        (text::USE_THIS, text::USE_THIS_HINT),
        (text::LOWER, text::LSH_HINT),
        (text::STANDARD, text::LSH_HINT),
        (text::HIGHER, text::LSH_HINT),
        (text::USE_IN_JOB, text::USE_IN_JOB_HINT),
        (text::SAVE_SETTING, text::SAVE_SETTING_HINT),
        (text::LADDER, text::LADDER_HINT),
        (text::NARROW, text::NARROW_HINT),
        (text::ADD_RESULT, text::ADD_RESULT_HINT),
        (text::COPY, text::COPY_HINT),
        (text::EDIT, text::EDIT_HINT),
        (text::DELETE, text::DELETE_HINT),
        (text::LINK, text::LINK_HINT),
        (text::SUGGESTS_TITLE, text::SUGGESTION_HINT),
        (text::SETTING_NAME, text::SETTING_HINT),
        (text::ACTIONS_TITLE, text::ACTIONS_HINT),
        (text::FACTS_TITLE, text::FACTS_HINT),
        (text::TIPS_NAME, text::TIPS_HINT),
    ] {
        assert!(card_says(&mut h, Role::Button, name, card), "{name}");
    }
    // The Cuts header is named as it reads.
    let cuts = text::cuts_title(detail(&h).cuts.len());
    assert!(card_says(&mut h, Role::Button, &cuts, text::CUTS_HINT));
    // Dimmed ones say why: a built-in material stays as it ships.
    for name in [text::EDIT, text::DELETE] {
        assert!(disabled_button(&h, name), "{name}");
        assert!(
            card_says(&mut h, Role::Button, name, engine_materials::BUILT_IN),
            "{name}"
        );
    }
    assert!(card_says(
        &mut h,
        Role::Button,
        text::LINK,
        text::LINK_BUILT_IN
    ));
    // The notes field and the confidence word have theirs too.
    assert!(card_says(
        &mut h,
        Role::MultilineTextInput,
        text::NOTES_FIELD,
        text::NOTES_HINT
    ));
    // The pin keeps the material for the graph, and lets it go again.
    press(&mut h, text::PIN);
    assert_eq!(st(&h).pinned.as_deref(), Some("copy-paper"));
    press(&mut h, text::UNPIN);
    assert_eq!(st(&h).pinned, None);
}

#[test]
fn notes_save_when_the_field_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    search(&mut h, "vellum");
    pick(&mut h, "copy-paper");
    let field = |h: &AppHarness| {
        h.get_by_role_and_label(Role::MultilineTextInput, text::NOTES_FIELD)
            .value()
            .unwrap_or_default()
    };
    h.get_by_role_and_label(Role::MultilineTextInput, text::NOTES_FIELD)
        .scroll_to_me();
    h.run_plan();
    h.get_by_role_and_label(Role::MultilineTextInput, text::NOTES_FIELD)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::MultilineTextInput, text::NOTES_FIELD)
        .type_text("Bought at the fair \u{2014} great roll");
    h.run_plan();
    // Not saved while typing.
    assert!(s.lock().unwrap().materials.data.own.notes.is_empty());
    // Leaving the field saves it; the long dash comes back as "-".
    let name = detail(&h).material.display_name();
    h.get_by_label(&name).click();
    h.run_plan();
    h.run_plan();
    let saved = "Bought at the fair - great roll";
    assert_eq!(
        s.lock().unwrap().materials.data.own.notes.get("copy-paper"),
        Some(&saved.to_string())
    );
    let file = std::fs::read_to_string(dir.path().join("materials/own/notes.toml")).unwrap();
    assert!(file.contains(saved), "{file}");
    assert_eq!(field(&h), saved);
    // Text left in the field when another material is picked is saved
    // for the one it was written for.
    h.get_by_role_and_label(Role::MultilineTextInput, text::NOTES_FIELD)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::MultilineTextInput, text::NOTES_FIELD)
        .type_text(" Cuts like butter.");
    h.run_plan();
    h.get_by_role_and_label(Role::ListItem, "Vellum, any brand")
        .click();
    h.run_plan();
    h.run_plan();
    assert_eq!(st(&h).selected.as_deref(), Some("vellum"));
    assert_eq!(
        s.lock().unwrap().materials.data.own.notes.get("copy-paper"),
        Some(&format!("{saved} Cuts like butter."))
    );
    assert_eq!(field(&h), "", "vellum has no notes");
}

#[test]
fn a_linked_copy_shows_on_its_built_in_product_with_unlink() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let shipped = engine_ids(
        &s,
        RowQuery {
            query: "651".into(),
            ..RowQuery::default()
        },
    )
    .into_iter()
    .find(|id| {
        material_ref(&s, id)
            .region
            .as_deref()
            .is_some_and(|r| r.eq_ignore_ascii_case("eu"))
    })
    .unwrap();
    let own = {
        let mut g = s.lock().unwrap();
        let own = g
            .new_material(engine_materials::NewMaterial {
                name: "My 651".into(),
                brand: Some("ORAFOL".into()),
                type_id: "adhesive-vinyl-permanent".into(),
                facts: flatcraft_materials::model::FactsOverride::default(),
                new_kind: false,
            })
            .unwrap();
        g.link(&own, &shipped).unwrap();
        own
    };
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &shipped);
    h.get_by_label(&text::linked("My 651"));
    quick_cards(&mut h);
    let name = text::unlink_name("My 651");
    assert!(card_says(&mut h, Role::Button, &name, text::UNLINK_HINT));
    press(&mut h, &name);
    let g = s.lock().unwrap();
    assert!(g.materials.data.own.links.is_empty());
    assert_eq!(g.materials.data.canonical(&own), own);
    drop(g);
    h.run_plan();
    assert!(h.query_by_label(&text::linked("My 651")).is_none());
}

/// The name of the first seeded machine, File Output.
fn file_output_name(s: &SharedSession) -> String {
    s.lock().unwrap().machines.list[0].name.clone()
}

/// Adds a machine of the preset `preset` named `name` and returns it.
fn add_named_machine(s: &SharedSession, preset: &str, name: &str) -> MachineId {
    let mut g = s.lock().unwrap();
    let info = PresetInfo {
        id: preset.into(),
        name: name.into(),
        system: true,
        inherits: None,
        simulator: false,
        developer: false,
        import_hint: None,
    };
    let dir = g.config_dir.clone();
    let mut id = None;
    let (fresh, written) = Machines::update(&dir, &g.machines, |m| id = Some(m.add(&info, true)));
    written.unwrap();
    g.machines = fresh;
    id.unwrap()
}

#[test]
fn cut_a_force_ladder_on_home_uses_the_window_machines_plotter() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let usb = add_named_machine(&s, "silhouette-cameo-2", "Desk Cameo");
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Home;
    h.run_plan();
    open(&mut h);
    st_mut(&mut h).machine = Some(usb);
    pick(&mut h, "copy-paper");
    assert!(!disabled_button(&h, text::LADDER));
    press(&mut h, text::LADDER);
    let g = s.lock().unwrap();
    assert_eq!(g.docs.len(), 2, "a new document");
    let job = &g.doc().document.job;
    assert_eq!(job.plotter_id, "silhouette-cameo-2", "the window's machine");
    assert_eq!(
        job.steps.last().unwrap().name,
        engine_materials::LADDER_STEP
    );
    drop(g);
    assert!(
        !app(&h)
            .ui
            .toasts
            .iter()
            .any(|t| t.text.contains("leave the machine out")),
        "no refusal"
    );
}

#[test]
fn cut_a_force_ladder_is_dimmed_for_a_machine_of_another_plotter() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let usb = add_named_machine(&s, "silhouette-cameo-2", "Desk Cameo");
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    assert!(!disabled_button(&h, text::LADDER));
    st_mut(&mut h).machine = Some(usb);
    h.run_plan();
    assert!(disabled_button(&h, text::LADDER));
    assert!(disabled_button(&h, text::NARROW));
    quick_cards(&mut h);
    let why = text::other_machine("Desk Cameo", &file_output_name(&s));
    assert!(why.contains("at the top of this window"), "{why}");
    assert!(card_says(&mut h, Role::Button, text::LADDER, &why));
}

#[test]
fn use_this_is_dimmed_without_a_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    quick_cards(&mut h);
    // The job's material on the job's machine, but no setting: the job
    // cuts with the suggestion, so there is nothing to use.
    assert!(!disabled_button(&h, text::HIGHER), "the job's material");
    assert!(disabled_button(&h, text::USE_THIS));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::USE_THIS,
        text::USE_THIS_NO_SETTING
    ));
    // Still true after Higher set other values.
    press(&mut h, text::HIGHER);
    assert!(disabled_button(&h, text::USE_THIS));
    // With a setting it works.
    save_setting(&s, "copy-paper", 10);
    h.run_plan();
    assert!(!disabled_button(&h, text::USE_THIS));
}

#[test]
fn the_detail_follows_the_units_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    save_setting(&s, "copy-paper", 10);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let machine = "speed 5 · force 10 · 1 pass";
    let grams = "50 mm/s · 70 g · 1 pass";
    assert!(h.query_all_by_label(machine).count() >= 1);
    assert_eq!(h.query_all_by_label(grams).count(), 0);
    h.get_by_role_and_label(Role::Button, text::GRAMS).click();
    h.run_plan();
    assert!(
        h.query_all_by_label(grams).count() >= 1,
        "the setting in grams"
    );
    assert_eq!(h.query_all_by_label(machine).count(), 0);
    let sug = detail(&h).pools[0].1.clone().unwrap();
    assert!(sug.range.0 < sug.range.1, "a range to show");
    assert!(
        h.query_all_by_label_contains("Works from about ").any(|n| n
            .accesskit_node()
            .value()
            .is_some_and(|v| v.ends_with(" g.") && v.contains(" g to "))),
        "the range in grams"
    );
    h.get_by_role_and_label(Role::Button, "Cameo 2").click();
    h.run_plan();
    assert!(h.query_all_by_label(machine).count() >= 1);
}

#[test]
fn a_ladder_square_of_another_blade_cannot_become_my_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    set_material(&s, "copy-paper");
    rated_wide_ladder(&s);
    let mut h = tall(&dir, &s);
    to_prepare(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    let n = detail(&h).cuts.len();
    unfold(&mut h, &text::cuts_title(n));
    quick_cards(&mut h);
    let seven = |h: &AppHarness| -> String {
        h.query_all_by_role(Role::Button)
            .filter_map(|n| n.accesskit_node().label())
            .find(|l| l.starts_with(&format!("{}: ", text::SAVE_SETTING)) && l.contains("force 7."))
            .unwrap()
    };
    let name = seven(&h);
    assert!(!disabled_button(&h, &name), "the blade it was cut with");
    // A new blade went in after the ladder.
    s.lock().unwrap().machines.list[0].new_blade_at = Some("2099-01-01T00:00:00Z".into());
    h.run_plan();
    assert!(disabled_button(&h, &name));
    assert!(card_says(&mut h, Role::Button, &name, text::CUT_OLD_BLADE));
    // Another blade in the machine.
    {
        let mut g = s.lock().unwrap();
        g.machines.list[0].new_blade_at = None;
        g.machines.list[0].blade = Some("another-blade".into());
    }
    h.run_plan();
    let name = seven(&h);
    assert!(disabled_button(&h, &name));
    assert!(card_says(
        &mut h,
        Role::Button,
        &name,
        text::CUT_OTHER_BLADE
    ));
    // Another machine at the top of the window: pick the one it was cut on.
    {
        let mut g = s.lock().unwrap();
        g.machines.list[0].blade = None;
    }
    let other = add_named_machine(&s, "file-output-gpgl-cameo2", "Second Cameo");
    st_mut(&mut h).machine = Some(other);
    h.run_plan();
    let name = seven(&h);
    assert!(disabled_button(&h, &name));
    assert!(card_says(
        &mut h,
        Role::Button,
        &name,
        &text::cut_elsewhere(&file_output_name(&s))
    ));
}
