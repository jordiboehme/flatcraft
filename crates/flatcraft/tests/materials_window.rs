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
use flatcraft_device::PresetInfo;
use flatcraft_engine::machines::{MachineId, Machines};
use flatcraft_engine::materials::{AddedResult, CutValues, RowQuery, Shown, Through};
use flatcraft_engine::troubleshoot::Symptom;
use flatcraft_mcp::SharedSession;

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
