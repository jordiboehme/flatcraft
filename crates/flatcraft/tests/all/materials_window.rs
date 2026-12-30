//! Materials: the ways there, the list with its sort, search, filters and
//! units, the columns of a narrow window, the line at the foot, Enter on a
//! row, the design a click works on and the bar, driven through egui_kittest.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::materials_window::list::{Column, visible_columns};
use flatcraft::ui::materials_window::{self as mw, text};
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::rails::{self, SidePanel};
use flatcraft::ui::{Action, Workspace, help, metrics, settings_window, troubleshoot};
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
    app(h).ui.workspace == Workspace::Materials
}

fn st(h: &AppHarness) -> &mw::MaterialsWindowState {
    &app(h).ui.materials
}

fn st_mut(h: &mut AppHarness) -> &mut mw::MaterialsWindowState {
    &mut app_mut(h).ui.materials
}

/// Goes to Materials the way Window > Materials does.
fn open(h: &mut AppHarness) {
    let doc = app(h).session.lock().unwrap().doc().id();
    let a = Cmd::Materials.action(doc, &[]).unwrap();
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![a]);
    h.run_plan();
    assert!(is_open(h));
}

fn close(h: &mut AppHarness) {
    let place = app(h).ui.place;
    go(h, place);
    assert!(!is_open(h));
}

/// Goes to the workspace `w` the way its key does.
fn go(h: &mut AppHarness, w: Workspace) {
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![Action::SetWorkspace(w)]);
    h.run_plan();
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
    in_window(h, Role::TextInput, text::SEARCH).click();
    h.run_plan();
    in_window(h, Role::TextInput, text::SEARCH).type_text(what);
    h.run_plan();
}

/// The material of the job's only step.
fn job_material(s: &SharedSession) -> String {
    active_step(s).material_id
}

/// Cmd+6 and Cmd+Shift+M, View and Window > Materials and the switcher lead
/// to Materials as it was; the ways from a design pick its material.
#[test]
fn every_way_leads_to_materials() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);

    // The keys, and the menu items that show them. On macOS the menu bar
    // owns the keys and runs the row's action.
    let row = |key: egui::Key, shift: bool| {
        help::SHORTCUTS
            .iter()
            .find(|r| r.key() == Some(key) && r.modifiers.command && r.modifiers.shift == shift)
            .expect("a row")
    };
    let (own, old) = (row(egui::Key::Num6, false), row(egui::Key::M, true));
    assert_eq!(
        (own.what, help::SHOW_MATERIALS),
        ("Show Materials", own.what)
    );
    assert_eq!(old.what, text::TITLE);
    let view = Cmd::parse("flatcraft.workspace.Materials").expect("View > Materials");
    assert_eq!(view, Cmd::Workspace(Workspace::Materials));
    let ways = [
        (own.run.expect("a global key"))(0),
        (old.run.expect("a global key"))(0),
        view.action(0, &[]).unwrap(),
        Cmd::Materials.action(0, &[]).unwrap(),
    ];
    for way in ways {
        go(&mut h, Workspace::Jobs);
        st_mut(&mut h).selected = Some("vellum".into());
        let ctx = h.ctx.clone();
        app_mut(&mut h).apply(&ctx, vec![way.clone()]);
        h.run_plan();
        assert!(is_open(&h), "{way:?}");
        assert_eq!(st(&h).selected.as_deref(), Some("vellum"), "as it was");
    }

    // The switcher.
    go(&mut h, Workspace::Jobs);
    in_window(&h, Role::Button, "Workspace").click();
    h.run_plan();
    h.run_plan();
    h.query_all_by_role_and_label(Role::Button, "Materials")
        .max_by(|a, b| a.rect().top().total_cmp(&b.rect().top()))
        .expect("a row in the list")
        .click();
    h.run_plan();
    assert!(is_open(&h), "from the switcher");

    // The material picker's last entry, on the Prepare bar.
    let material = job_material(&s);
    go(&mut h, Workspace::Prepare);
    h.get_by_label("Material").click();
    h.run_plan();
    // The last entry: below the fold of the list.
    h.get_by_label(text::BROWSE).scroll_to_me();
    h.run_plan();
    h.get_by_label(text::BROWSE).click();
    h.run_plan();
    assert!(is_open(&h), "Browse materials...");
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));

    // The Prepare bar's Material list.
    go(&mut h, Workspace::Prepare);
    st_mut(&mut h).selected = None;
    let name = flatcraft::ui::cut_bar::EDIT_MATERIAL;
    let footer = flatcraft::ui::cut_bar::footer_name(flatcraft::ui::cut_bar::BarGroup::Material);
    in_window(&h, Role::Button, &footer).click();
    h.run_plan();
    in_window(&h, Role::Button, name).click();
    h.run_plan();
    assert!(is_open(&h), "the Prepare bar's list");
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));

    // The Job card's button on the material row.
    go(&mut h, Workspace::Layout);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    st_mut(&mut h).selected = None;
    in_window(&h, Role::Button, text::OPEN_IN).click();
    h.run_plan();
    assert!(is_open(&h), "the Job card");
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));

    // The troubleshooter's force item: the helper closes.
    go(&mut h, Workspace::Prepare);
    in_window(&h, Role::Button, troubleshoot::LABEL).click();
    h.run_plan();
    in_window(&h, Role::Button, Symptom::NotThrough.label()).click();
    h.run_plan();
    st_mut(&mut h).selected = None;
    in_window(&h, Role::Button, text::TROUBLESHOOT_OPEN).click();
    h.run_plan();
    assert!(is_open(&h), "the troubleshooter");
    assert!(!app(&h).ui.troubleshoot.open, "the helper closed");
    assert!(!flatcraft::ui::modal_open(app(&h)));
    assert_eq!(st(&h).selected.as_deref(), Some(material.as_str()));
    // What it was opened from is where a ladder leads back to.
    assert_eq!(app(&h).ui.place, Workspace::Prepare);
}

/// "Go to Materials" in Settings closes Settings; while a change there is
/// not stored it is dimmed and says why.
#[test]
fn the_way_from_settings_closes_it() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    quick_cards(&mut h);
    in_window(&h, Role::Button, "Settings").click();
    h.run_plan();
    in_window(&h, Role::Tab, "Jobs").click();
    h.run_plan();
    // The default material's picker sets a setting, not the job: no
    // "Browse materials..." there.
    h.get_by_label("Default material").click();
    h.run_plan();
    assert!(h.query_by_label("Copy paper").is_some(), "its list is open");
    assert!(h.query_by_label(text::BROWSE).is_none());
    h.get_by_label("Default material").click();
    h.run_plan();
    assert_eq!(text::SETTINGS_OPEN, "Go to Materials");
    let turn = |h: &mut AppHarness| {
        let draft = app_mut(h).ui.settings.draft.as_mut().unwrap();
        draft.keyboard_start ^= true;
        h.run_plan();
    };
    turn(&mut h);
    assert!(disabled_button(&h, text::SETTINGS_OPEN));
    let why = settings_window::STORE_FIRST;
    assert!(card_says(&mut h, Role::Button, text::SETTINGS_OPEN, why));
    turn(&mut h);
    in_window(&h, Role::Button, text::SETTINGS_OPEN).click();
    h.run_plan();
    assert!(is_open(&h));
    assert!(!app(&h).ui.show_settings, "Settings closed");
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
    in_window(&h, Role::Button, text::COL_PRODUCT).click();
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
    in_window(&h, Role::Button, text::COL_PRODUCT).click();
    h.run_plan();
    assert_eq!(st(&h).sort, Some((Column::Product, true)));
    let down = products(&h);
    let named_down: Vec<&String> = down.iter().filter(|p| *p != text::NONE).collect();
    let mut reversed = sorted.clone();
    reversed.reverse();
    assert_eq!(named_down, reversed);
    assert!(down[..6].iter().all(|p| p != text::NONE), "still last");
    // A third click goes back to the grouped order.
    in_window(&h, Role::Button, text::COL_PRODUCT).click();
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
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
        g.add_result(AddedResult {
            material: "vellum".into(),
            machine: machine.clone(),
            blade: None,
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
    assert_eq!(cell(&h), "10 · 15 · 1");
    // The machine's numbers are named after its model.
    in_window(&h, Role::Button, "Cameo 2");
    in_window(&h, Role::Button, text::GRAMS).click();
    h.run_plan();
    assert_eq!(cell(&h), "100 mm/s · 105 g · 1");
    in_window(&h, Role::Button, "Cameo 2").click();
    h.run_plan();
    assert_eq!(cell(&h), "10 · 15 · 1");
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
    in_window(&h, Role::Button, text::GRAMS).hover();
    h.run_plan();
    assert!(shows(&h, "cuts from its own app"), "the dimmed card");
}

/// True when some node's label or value contains `text` (a hover card).
fn shows(h: &AppHarness, text: &str) -> bool {
    let text = &flatcraft::ui::groups::full(text);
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
    to_layout(&mut h);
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
    in_window(&h, Role::Button, text::OPEN_IN).click();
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
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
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
    common::blade_in(&mut s.lock().unwrap().machines.list[0], "another-blade");
    h.run_plan();
    assert!(st(&h).builds() > builds);
    assert_eq!(
        st(&h)
            .cell_text("copy-paper", Column::YourSetting)
            .as_deref(),
        Some(text::NONE)
    );
}

/// The node `role` named `name` that is drawn last: a dialog over what is
/// behind it, the details over the bar ("Make my own copy" is in both).
fn in_window<'a>(h: &'a AppHarness, role: Role, name: &'a str) -> egui_kittest::Node<'a> {
    h.query_all_by_role_and_label(role, name)
        .last()
        .unwrap_or_else(|| panic!("no {role:?} named {name:?}"))
}

fn disabled_button(h: &AppHarness, name: &str) -> bool {
    in_window(h, Role::Button, name)
        .accesskit_node()
        .is_disabled()
}

/// Folds or opens the panel with the details.
fn fold_details(h: &mut AppHarness, folded: bool) {
    let panels = &mut app_mut(h).ui.prepare.panels;
    panels.set_collapsed(SidePanel::MaterialDetails, folded);
    h.run_plan();
}

#[test]
fn a_narrow_window_drops_columns_from_the_right() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [900.0, 900.0], 8, |a| a);
    // With the details open: less room for the list.
    fold_details(&mut h, false);
    open(&mut h);
    let narrow = st(&h).columns().to_vec();
    assert!(!narrow.contains(&Column::MatTack));
    assert!(!narrow.contains(&Column::Backing));
    assert!(h.query_by_label(text::COL_MAT_TACK).is_none());
    assert!(h.query_by_label(text::COL_BACKING).is_none());
    // Dropped from the right: what is left starts at Brand.
    assert_eq!(narrow, Column::ALL[..narrow.len()]);
    // Every head that shows sits inside the list, left of the details.
    let list = st(&h).rect.unwrap();
    for c in &narrow {
        let r = in_window(&h, Role::Button, c.label()).rect();
        assert!(r.right() <= list.right(), "{c:?} reaches into the details");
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
    in_window(&h, Role::Button, text::NEW_MATERIAL);
    // The rows are built once, not on every frame.
    let builds = st(&h).builds();
    for _ in 0..5 {
        h.step();
    }
    assert_eq!(st(&h).builds(), builds);
}

/// The rows of the list in the window, top to bottom: (name, top, bottom).
fn list_rows(h: &AppHarness) -> Vec<(String, f32, f32)> {
    let window = st(h).rect.expect("the window is open");
    let mut rows: Vec<(String, f32, f32)> = h
        .root()
        .children_recursive()
        .filter(|n| n.accesskit_node().role() == Role::ListItem)
        .filter(|n| window.contains(n.rect().center()))
        .map(|n| {
            let label = n.accesskit_node().label().unwrap_or_default().to_string();
            (label, n.rect().top(), n.rect().bottom())
        })
        .collect();
    rows.sort_by(|a, b| a.1.total_cmp(&b.1));
    rows
}

/// The list draws as many rows as fit: no blank room under the last row
/// while more rows follow.
#[test]
fn the_list_draws_as_many_rows_as_fit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    st_mut(&mut h).selected = None;
    h.run_plan();
    let rows = list_rows(&h);
    let footer = h
        .get_by_label("14 types · 6 products · 0 reports · 0 of your cuts")
        .rect()
        .top();
    let last = rows.last().expect("rows").2;
    assert!(
        rows.len() == 20 || footer - last < 2.0 * metrics::ROW,
        "{} rows, the last ends at {last}, the footer starts at {footer}",
        rows.len()
    );
}

/// Opened on a row the list does not show yet, the list scrolls that row
/// to its top, whole, with no part of a row above it.
#[test]
fn opening_on_a_row_scrolls_it_to_the_top() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A low window: the list shows only some of the rows.
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 420.0], 8, |a| a);
    let ids = engine_ids(&s, RowQuery::default());
    // Not in view, and far enough from the end that the list can bring it
    // to its top.
    let pick = ids[9].clone();
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(
        &ctx,
        vec![Action::OpenMaterials {
            select: Some(pick.clone()),
        }],
    );
    h.run_plan();
    let rows = list_rows(&h);
    assert!(rows.len() < ids.len(), "the list scrolls: {rows:?}");
    let name = st(&h).detail().expect("details").material.display_name();
    let top = &rows[0];
    assert!(top.0.starts_with(&name), "{name} is the top row: {rows:?}");
}

#[test]
fn enter_on_a_row_uses_it_in_this_job() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    search(&mut h, "vellum");
    in_window(&h, Role::ListItem, "Vellum, any brand").click();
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
            .any(|t| t.text == text::used("Vellum", "Untitled 1")),
        "the notice"
    );

    // From Home there is no design to put it on: Enter does nothing.
    go(&mut h, Workspace::Home);
    open(&mut h);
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
    in_window(h, Role::Button, name).scroll_to_me();
    h.run_plan();
    in_window(h, Role::Button, name).click();
    h.run_plan();
}

/// Hovers the node `role` named `name` and tells whether a shown text
/// contains `text`; then moves the pointer away.
fn card_says(h: &mut AppHarness, role: Role, name: &str, text: &str) -> bool {
    in_window(h, role, name).scroll_to_me();
    h.run_plan();
    in_window(h, role, name).hover();
    h.run_plan();
    h.run_plan();
    let found = common::cards_saying(h, text) > 0;
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    found
}

/// Whether the card of `name` has a line that is exactly `text`.
fn card_is(h: &mut AppHarness, role: Role, name: &str, text: &str) -> bool {
    in_window(h, role, name).scroll_to_me();
    h.run_plan();
    in_window(h, role, name).hover();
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
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
}

/// A result of copy paper at `force` that went `through`.
fn add_paper(s: &SharedSession, force: u8, through: Through) {
    add_paper_at(s, None, force, through);
}

/// As [`add_paper`], with the blade cap at `cap`.
fn add_paper_at(s: &SharedSession, cap: Option<u8>, force: u8, through: Through) {
    let machine = file_output(s);
    s.lock()
        .unwrap()
        .add_result(AddedResult {
            material: "copy-paper".into(),
            machine,
            blade: None,
            blade_depth: cap,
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
        .record_ladder(&e.id, first, &squares, "")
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
    in_window(&h, Role::Button, text::SUGGESTS_TITLE);
    in_window(&h, Role::Button, text::ACTIONS_TITLE);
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
    in_window(&h, Role::Button, text::SETTING_NAME);
    assert!(
        h.query_all_by_label("speed 5 · force 10 · 1 pass").count() >= 1,
        "the setting's values"
    );
    h.get_by_label(&text::setting_from(&text::day_words(
        &flatcraft::ui::outcome::day(&set.at),
    )));
    // Side by side with FlatCraft's suggestion, its range, word and count.
    let sug = d.pools[0].1.clone().unwrap();
    in_window(&h, Role::Button, text::SUGGESTS_TITLE);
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
    to_layout(&mut h);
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

/// A pen step draws at the pen's own values: the window's buttons that
/// set or save the job's values rest, with the Job card's reason, and a
/// click saves nothing and leaves the pen's force alone.
#[test]
fn the_windows_job_buttons_are_dimmed_on_a_pen_step() {
    use flatcraft::ui::inspector::job::PEN_VALUES_WHY;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A setting, so "Use this" has values to put in.
    save_setting(&s, "copy-paper", 10);
    import_square(&s);
    set_material(&s, "copy-paper");
    let step = active_step(&s).id.0;
    run_cmd(&s, "steps.set", json!({ "id": step, "tool": "pen" }));
    let pen = active_step(&s);
    assert_eq!(pen.tool, flatcraft_core::document::Tool::Pen);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    let buttons = [
        text::USE_THIS,
        text::LOWER,
        text::STANDARD,
        text::HIGHER,
        text::SAVE_SETTING,
    ];
    for name in buttons {
        assert!(disabled_button(&h, name), "{name}");
    }
    // Putting copy paper into the job stays: it is already there.
    quick_cards(&mut h);
    for name in buttons {
        assert!(
            card_says(&mut h, Role::Button, name, PEN_VALUES_WHY),
            "{name}"
        );
    }
    let records = s.lock().unwrap().cut_log().records().len();
    for name in buttons {
        press(&mut h, name);
    }
    assert_eq!(active_step(&s).force, pen.force, "the pen's force");
    assert_eq!(active_step(&s).speed, pen.speed, "the pen's speed");
    assert_eq!(
        s.lock().unwrap().cut_log().records().len(),
        records,
        "nothing saved"
    );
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
    assert_eq!(app(&h).ui.workspace, Workspace::Layout);
}

#[test]
fn cut_a_force_ladder_adds_a_step_at_the_end() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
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
    to_layout(&mut h);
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
        NarrowWhy::NoMachine,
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

/// The range line of copy paper after `ratings` (force, how it went).
fn range_line(ratings: &[(u8, Through)]) -> String {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for (force, through) in ratings {
        add_paper_at(&s, Some(2), *force, *through);
    }
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let value = |n: egui_kittest::Node| n.accesskit_node().value().unwrap_or_default();
    let mut lines: Vec<String> = ["Works ", "No working range"]
        .iter()
        .flat_map(|t| h.query_all_by_label_contains(t).map(value))
        .filter(|l| l.starts_with("Works ") || l.starts_with("No working range"))
        .collect();
    assert_eq!(lines.len(), 1, "{lines:?}");
    lines.remove(0)
}

/// One good cut disagrees with nothing: the range shows the force that
/// worked, and nothing says that the cuts do not agree.
#[test]
fn one_good_cut_never_disagrees() {
    for force in [1, 3, 5] {
        let line = range_line(&[(force, Through::Yes)]);
        assert_eq!(line, format!("Works at about {force}."));
    }
    assert_eq!(
        range_line(&[(9, Through::Yes)]),
        "Works from about 9 to 23."
    );
    assert_eq!(
        range_line(&[(33, Through::Yes)]),
        "Works from about 12 to 33."
    );
    // One that did not go through disagrees with nothing, too.
    let line = range_line(&[(33, Through::No)]);
    assert_eq!(line, "No working range yet: too few cuts so far.");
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
    in_window(&h, Role::Button, &text::hidden(2));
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
    to_layout(&mut h);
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
    let card = flatcraft::ui::groups::with_note(text::SUGGESTION_HINT, &format!(" {grams} {hint}"));
    let card = flatcraft::ui::groups::full(&card);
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
        text::IN_USE_HINT,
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
        text::NARROW_NO_MACHINE,
        text::NARROW_NO_DATA,
        text::NARROW_NO_LADDER,
        text::NARROW_RANGE_NARROW,
        text::NARROW_EDGE_DONE,
        text::NO_RANGE,
        text::NO_RANGE_YET,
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
        text::other_blade("45° blade", "60° blade"),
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
        "A force ladder needs a machine FlatCraft drives. Pick a machine in the job first."
    );

    // Each button of the panel shows its card on hover.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    save_setting(&s, "copy-paper", 10);
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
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
        in_window(h, Role::MultilineTextInput, text::NOTES_FIELD)
            .value()
            .unwrap_or_default()
    };
    in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD).scroll_to_me();
    h.run_plan();
    in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD).click();
    h.run_plan();
    in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD)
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
    in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD).click();
    h.run_plan();
    in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD).type_text(" Cuts like butter.");
    h.run_plan();
    in_window(&h, Role::ListItem, "Vellum, any brand").click();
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
                cleared: Default::default(),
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
    to_layout(&mut h);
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
    assert!(why.contains("pick File Output in the toolbar"), "{why}");
    assert!(card_says(&mut h, Role::Button, text::LADDER, &why));
}

#[test]
fn use_this_says_in_use_without_a_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    quick_cards(&mut h);
    // The job's material on the job's machine, but no setting: the job
    // cuts with the suggestion, and "In use" says so.
    assert!(!disabled_button(&h, text::HIGHER), "the job's material");
    assert!(
        h.query_by_role_and_label(Role::Button, text::USE_THIS)
            .is_none()
    );
    assert!(card_says(
        &mut h,
        Role::Label,
        text::IN_USE,
        text::IN_USE_HINT
    ));
    // After Higher set other values, Use this puts the suggestion back.
    press(&mut h, text::HIGHER);
    assert!(!disabled_button(&h, text::USE_THIS));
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
    in_window(&h, Role::Button, text::GRAMS).click();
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
    in_window(&h, Role::Button, "Cameo 2").click();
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
    to_layout(&mut h);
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
        common::blade_in(&mut g.machines.list[0], "another-blade");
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

// ------------------------------------------------- own materials (Task 6)

/// True when a node reads exactly `title` (a form's title).
fn titled(h: &AppHarness, title: &str) -> bool {
    h.root().children_recursive().any(|n| {
        let a = n.accesskit_node();
        a.label().as_deref() == Some(title) || a.value().as_deref() == Some(title)
    })
}

/// Replaces what the text field `name` holds with `with`.
fn retype(h: &mut AppHarness, name: &str, with: &str) {
    in_window(h, Role::TextInput, name).click();
    h.run_plan();
    h.key_press_modifiers(egui::Modifiers::COMMAND, egui::Key::A);
    h.run_plan();
    if with.is_empty() {
        h.key_press(egui::Key::Backspace);
    } else {
        in_window(h, Role::TextInput, name).type_text(with);
    }
    h.run_plan();
}

/// Opens the combo `combo` and picks `choice` in its list.
fn choose(h: &mut AppHarness, combo: &str, choice: &str) {
    in_window(h, Role::ComboBox, combo).click();
    h.run_plan();
    // A long list scrolls: bring the choice into view first.
    h.query_all_by_label(choice)
        .rfind(|n| n.accesskit_node().role() != Role::ComboBox)
        .unwrap_or_else(|| panic!("no {choice} in {combo}"))
        .scroll_to_me();
    h.run_plan();
    let at = h
        .query_all_by_label(choice)
        .rfind(|n| n.accesskit_node().role() != Role::ComboBox)
        .unwrap_or_else(|| panic!("no {choice} in {combo}"))
        .rect()
        .center();
    click_at(h, at);
    h.run_plan();
}

/// The labels of the combo `combo`'s list (it is opened and closed).
fn choices(h: &mut AppHarness, combo: &str) -> Vec<String> {
    in_window(h, Role::ComboBox, combo).click();
    h.run_plan();
    let popup = h
        .query_all_by_role(Role::Button)
        .chain(h.query_all_by_role(Role::Label))
        .filter_map(|n| n.accesskit_node().label())
        .collect::<Vec<_>>();
    h.key_press(egui::Key::Escape);
    h.run_plan();
    popup
}

/// The text field `name`'s text.
fn field(h: &AppHarness, name: &str) -> String {
    in_window(h, Role::TextInput, name)
        .accesskit_node()
        .value()
        .unwrap_or_default()
}

fn own_vinyl(s: &SharedSession, name: &str, brand: &str) -> String {
    s.lock()
        .unwrap()
        .new_material(engine_materials::NewMaterial {
            name: name.into(),
            brand: (!brand.is_empty()).then(|| brand.into()),
            type_id: "adhesive-vinyl-permanent".into(),
            facts: flatcraft_materials::model::FactsOverride::default(),
            new_kind: false,
            cleared: Default::default(),
        })
        .unwrap()
}

#[test]
fn new_material_form_needs_a_type() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    press(&mut h, text::NEW_MATERIAL);
    assert!(titled(&h, text::NEW_TITLE));
    quick_cards(&mut h);
    // Every field says what it is for.
    for (role, name, card) in [
        (Role::TextInput, text::FORM_NAME, text::FORM_NAME_HINT),
        (Role::TextInput, text::FORM_BRAND, text::FORM_BRAND_HINT),
        (
            Role::ComboBox,
            text::FORM_TYPE,
            engine_materials::PICK_A_TYPE,
        ),
        (
            Role::CheckBox,
            text::FORM_NEW_KIND,
            text::FORM_NEW_KIND_HINT,
        ),
    ] {
        assert!(card_says(&mut h, role, name, card), "{name}");
    }
    // Save waits for a name, then for a type; the card says so.
    assert!(disabled_button(&h, text::FORM_SAVE));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::FORM_SAVE,
        engine_materials::NEEDS_A_NAME
    ));
    in_window(&h, Role::TextInput, text::FORM_NAME).click();
    h.run_plan();
    in_window(&h, Role::TextInput, text::FORM_NAME).type_text("Glitter card \u{2014} gold");
    h.run_plan();
    assert!(disabled_button(&h, text::FORM_SAVE));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::FORM_SAVE,
        engine_materials::PICK_A_TYPE
    ));
    // The facts come from the type picked: card is weighed in grams.
    assert!(h.query_by_label(text::FORM_GRAMMAGE).is_none());
    choose(&mut h, text::FORM_TYPE, "Cardstock (heavy)");
    assert!(!disabled_button(&h, text::FORM_SAVE));
    let heavy = material_ref(&s, "cardstock-heavy");
    let shown = field(&h, text::FORM_GRAMMAGE);
    assert!(!shown.is_empty(), "prefilled from the type");
    assert_eq!(
        field(&h, text::FORM_OVERCUT),
        format!("{}", heavy.facts.overcut_mm)
    );
    // A new kind has no brand: the brand field is dimmed and says why.
    in_window(&h, Role::CheckBox, text::FORM_NEW_KIND).click();
    h.run_plan();
    assert!(
        in_window(&h, Role::TextInput, text::FORM_BRAND)
            .accesskit_node()
            .is_disabled()
    );
    assert!(card_says(
        &mut h,
        Role::TextInput,
        text::FORM_BRAND,
        text::FORM_BRAND_NEW_KIND
    ));
    in_window(&h, Role::CheckBox, text::FORM_NEW_KIND).click();
    h.run_plan();
    // Escape closes the form only, and keeps nothing.
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(is_open(&h));
    assert!(!titled(&h, text::NEW_TITLE));
    assert!(s.lock().unwrap().materials.data.own.products.is_empty());
    // Again, and saved: an own product of that type with nothing of its
    // own but its name, shown and picked in the list.
    press(&mut h, text::NEW_MATERIAL);
    in_window(&h, Role::TextInput, text::FORM_NAME).click();
    h.run_plan();
    in_window(&h, Role::TextInput, text::FORM_NAME).type_text("Glitter card \u{2014} gold");
    h.run_plan();
    choose(&mut h, text::FORM_TYPE, "Cardstock (heavy)");
    press(&mut h, text::FORM_SAVE);
    let g = s.lock().unwrap();
    let (id, p) = g.materials.data.own.products.iter().next().unwrap();
    let id = id.clone();
    assert_eq!(
        p.product, "Glitter card - gold",
        "the long dash is saved as -"
    );
    assert_eq!(p.type_id, "cardstock-heavy");
    assert_eq!(p.brand, "");
    assert_eq!(
        p.facts,
        flatcraft_materials::model::FactsOverride::default(),
        "untouched facts follow the type"
    );
    drop(g);
    h.run_plan();
    assert!(!titled(&h, text::NEW_TITLE));
    assert_eq!(st(&h).selected.as_deref(), Some(id.as_str()));
    assert_eq!(detail(&h).material.name, "Glitter card - gold");
    assert!(st(&h).shown_ids().contains(&id));
}

#[test]
fn make_my_own_copy_opens_edit_on_the_copy() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "orafol-oracal-641");
    press(&mut h, text::COPY);
    let copy = {
        let g = s.lock().unwrap();
        let (id, p) = g.materials.data.own.products.iter().next().unwrap();
        assert_eq!(p.based_on.as_deref(), Some("orafol-oracal-641"));
        id.clone()
    };
    h.run_plan();
    assert_eq!(st(&h).selected.as_deref(), Some(copy.as_str()));
    assert!(titled(&h, text::EDIT_TITLE));
    assert_eq!(field(&h, text::FORM_NAME), "ORACAL 641 (my copy)");
    assert_eq!(field(&h, text::FORM_BRAND), "ORAFOL");
    // Edit is no new kind: the tick is dimmed with the engine's reason.
    assert!(
        in_window(&h, Role::CheckBox, text::FORM_NEW_KIND)
            .accesskit_node()
            .is_disabled()
    );
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        text::FORM_NEW_KIND,
        engine_materials::KIND_STAYS
    ));
    // One fact changed: only it becomes the copy's own.
    retype(&mut h, text::FORM_OVERCUT, "1.5");
    press(&mut h, text::FORM_SAVE);
    let facts = |s: &SharedSession| {
        s.lock().unwrap().materials.data.own.products[&copy]
            .facts
            .clone()
    };
    assert_eq!(
        facts(&s),
        flatcraft_materials::model::FactsOverride {
            overcut_mm: Some(1.5),
            ..Default::default()
        }
    );
    h.run_plan();
    assert!(!titled(&h, text::EDIT_TITLE));
    // Editing the name only keeps the fact changed before.
    press(&mut h, text::EDIT);
    assert_eq!(field(&h, text::FORM_OVERCUT), "1.5");
    retype(&mut h, text::FORM_NAME, "My 641");
    press(&mut h, text::FORM_SAVE);
    let g = s.lock().unwrap();
    let p = &g.materials.data.own.products[&copy];
    assert_eq!(p.product, "My 641");
    assert_eq!(p.facts.overcut_mm, Some(1.5));
    assert_eq!(p.based_on.as_deref(), Some("orafol-oracal-641"));
}

#[test]
fn delete_asks_and_names_the_fallback() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let own = own_vinyl(&s, "My vinyl", "");
    set_material(&s, &own);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &own);
    press(&mut h, text::DELETE);
    assert!(shows(&h, &text::delete_title("My vinyl")));
    assert!(shows(&h, &text::delete_body("Adhesive vinyl (permanent)")));
    assert_eq!(
        text::delete_body("Adhesive vinyl (permanent)"),
        "Projects that use it switch to Adhesive vinyl (permanent). Your cuts stay in your log."
    );
    assert!(shows(&h, &text::delete_users(1, 0).unwrap()));
    // Keep it: nothing changes.
    in_window(&h, Role::Button, text::KEEP).click();
    h.run_plan();
    assert!(
        s.lock()
            .unwrap()
            .materials
            .data
            .own
            .products
            .contains_key(&own)
    );
    assert!(!shows(&h, &text::delete_title("My vinyl")));
    // The default material is not deleted: Delete is dimmed and says why.
    s.lock().unwrap().prefs.default_material = own.clone();
    h.run_plan();
    assert!(disabled_button(&h, text::DELETE));
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::Button,
        text::DELETE,
        engine_materials::IS_DEFAULT
    ));
    // Deleted: the project falls back to its type.
    s.lock().unwrap().prefs.default_material = "copy-paper".into();
    press(&mut h, text::DELETE);
    in_window(&h, Role::Button, text::DELETE_CONFIRM).click();
    h.run_plan();
    assert!(
        !s.lock()
            .unwrap()
            .materials
            .data
            .own
            .products
            .contains_key(&own)
    );
    assert_eq!(st(&h).selected, None);
    assert!(!shows(&h, &text::delete_title("My vinyl")));
    let g = s.lock().unwrap();
    let step = g.doc().document.job.primary().clone();
    assert_eq!(
        g.resolve_step(&g.doc().document, &step).unwrap().id,
        "adhesive-vinyl-permanent"
    );
    drop(g);
    // A refusal of the engine shows in the question, which stays: an own
    // type that an own product still uses.
    let kind = new_kind(&s, "Hand paper");
    s.lock()
        .unwrap()
        .new_material(engine_materials::NewMaterial {
            name: "Blue hand paper".into(),
            type_id: kind.clone(),
            ..Default::default()
        })
        .unwrap();
    pick(&mut h, &kind);
    press(&mut h, text::DELETE);
    in_window(&h, Role::Button, text::DELETE_CONFIRM).click();
    h.run_plan();
    assert!(shows(&h, "Blue hand paper still uses it as their type"));
    assert!(shows(&h, &text::delete_title("Hand paper")));
    assert!(
        s.lock()
            .unwrap()
            .materials
            .data
            .own
            .types
            .contains_key(&kind)
    );
}

/// A new kind of material made from heavy cardstock.
fn new_kind(s: &SharedSession, name: &str) -> String {
    s.lock()
        .unwrap()
        .new_material(engine_materials::NewMaterial {
            name: name.into(),
            type_id: "cardstock-heavy".into(),
            new_kind: true,
            ..Default::default()
        })
        .unwrap()
}

#[test]
fn the_link_offer_shows_on_a_matching_own_product() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let own = own_vinyl(&s, "ORACAL 641", "ORAFOL");
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &own);
    let offer = text::link_offer("ORACAL 641");
    assert_eq!(
        text::link_offer("ORACAL 651 (EU)"),
        "Good news: ORACAL 651 (EU) is now in the database. Link yours to it? Your cuts then count for it, and your notes stay."
    );
    assert!(shows(&h, &offer));
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::Button,
        text::LINK_YOURS,
        text::LINK_YOURS_HINT
    ));
    // Link to... offers the match first and products of the same type only.
    press(&mut h, text::LINK);
    assert!(titled(&h, text::LINK_TITLE));
    assert_eq!(
        in_window(&h, Role::ComboBox, text::LINK_FIELD)
            .accesskit_node()
            .value()
            .as_deref(),
        Some("ORACAL 641")
    );
    let list = choices(&mut h, text::LINK_FIELD);
    assert!(list.iter().any(|l| l == "ORACAL 951"), "{list:?}");
    assert!(!list.iter().any(|l| l == "ORACAL 631"), "another type");
    in_window(&h, Role::Button, text::FORM_CANCEL).click();
    h.run_plan();
    assert!(!titled(&h, text::LINK_TITLE));
    // The offer's button links at once; the built-in one shows the copy.
    press(&mut h, text::LINK_YOURS);
    assert_eq!(
        s.lock()
            .unwrap()
            .materials
            .data
            .own
            .links
            .get(&own)
            .map(String::as_str),
        Some("orafol-oracal-641")
    );
    assert_eq!(st(&h).selected.as_deref(), Some("orafol-oracal-641"));
    h.get_by_label(&text::linked("ORACAL 641"));
    // No offer on a product nothing matches; Link to... still lists the
    // products of its type.
    let other = own_vinyl(&s, "Shiny roll", "Mine");
    pick(&mut h, &other);
    assert!(!shows(&h, "Good news"));
    assert!(!disabled_button(&h, text::LINK));
}

#[test]
fn add_result_lists_only_driven_machines() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cricut = export_machine(&s, "cricut-design-space-svg");
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    // The window shows the export machine: the result is for a machine
    // FlatCraft drives, so the form picks one.
    st_mut(&mut h).machine = Some(cricut.clone());
    h.run_plan();
    press(&mut h, text::ADD_RESULT);
    assert!(titled(&h, text::ADD_TITLE));
    let name = file_output_name(&s);
    assert_eq!(
        in_window(&h, Role::ComboBox, text::ADD_MACHINE)
            .accesskit_node()
            .value()
            .as_deref(),
        Some(name.as_str())
    );
    let list = choices(&mut h, text::ADD_MACHINE);
    assert!(list.contains(&name), "{list:?}");
    assert!(
        !list.iter().any(|l| l == "Cricut Design Space (SVG)"),
        "{list:?}"
    );
    in_window(&h, Role::Button, text::FORM_CANCEL).click();
    h.run_plan();
    // Without a machine FlatCraft drives the action is dimmed and says so.
    {
        let mut g = s.lock().unwrap();
        let dir = g.config_dir.clone();
        let file = g.machines.list[0].id.clone();
        let (fresh, written) = Machines::update(&dir, &g.machines, |m| m.remove(&file));
        written.unwrap();
        g.machines = fresh;
    }
    h.run_plan();
    assert!(disabled_button(&h, text::ADD_RESULT));
    quick_cards(&mut h);
    assert_eq!(
        text::ADD_NO_MACHINE,
        "Add a result needs one of your machines that FlatCraft drives. Add one in Machines."
    );
    assert!(card_says(
        &mut h,
        Role::Button,
        text::ADD_RESULT,
        text::ADD_NO_MACHINE
    ));
}

#[test]
fn add_result_with_also_save_makes_a_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    press(&mut h, text::ADD_RESULT);
    // The month starts at this month; Also save is off.
    let month = &flatcraft_engine::cutlog::now()[..7];
    assert_eq!(field(&h, text::ADD_MONTH), month);
    assert_ne!(
        in_window(&h, Role::CheckBox, text::ALSO_SETTING)
            .accesskit_node()
            .toggled(),
        Some(egui::accesskit::Toggled::True)
    );
    // Add waits for the answers.
    assert!(disabled_button(&h, text::ADD_CONFIRM));
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::Button,
        text::ADD_CONFIRM,
        text::ANSWER_FIRST
    ));
    retype(&mut h, text::ADD_SPEED, "5");
    retype(&mut h, text::ADD_FORCE, "12");
    retype(&mut h, text::ADD_PASSES, "1");
    retype(&mut h, text::ADD_MONTH, "2026-11");
    // Not through: the backing question is dimmed.
    in_window(&h, Role::RadioButton, text::THROUGH_NO).click();
    h.run_plan();
    assert!(
        in_window(&h, Role::RadioButton, text::BACKING_YES)
            .accesskit_node()
            .is_disabled()
    );
    // A cut that did not work is no setting: the engine's reason shows
    // in the form, and nothing is written.
    in_window(&h, Role::CheckBox, text::ALSO_SETTING).click();
    h.run_plan();
    press(&mut h, text::ADD_CONFIRM);
    assert!(shows(&h, engine_materials::SETTING_NEEDS_WORKED));
    assert!(titled(&h, text::ADD_TITLE), "the form stays open");
    assert!(s.lock().unwrap().cut_log().records().is_empty());
    // A force out of range: the engine's words again.
    in_window(&h, Role::RadioButton, text::THROUGH_YES).click();
    h.run_plan();
    in_window(&h, Role::RadioButton, text::BACKING_NO).click();
    h.run_plan();
    retype(&mut h, text::ADD_FORCE, "99");
    press(&mut h, text::ADD_CONFIRM);
    assert!(shows(&h, "The force must be from 1 to 33"));
    assert!(s.lock().unwrap().cut_log().records().is_empty());
    // Worked, and saved as the setting too: one cut, the setting.
    retype(&mut h, text::ADD_FORCE, "12");
    press(&mut h, text::ADD_CONFIRM);
    assert!(!titled(&h, text::ADD_TITLE));
    let g = s.lock().unwrap();
    let records = g.cut_log().records().to_vec();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].record.date, "2026-11");
    assert_eq!(
        records[1].local.same_cut_as.as_ref(),
        Some(&records[0].local.id)
    );
    drop(g);
    h.run_plan();
    let d = detail(&h);
    match &d.setting {
        SettingState::Active(set) => assert_eq!((set.speed, set.force, set.passes), (5, 12, 1)),
        other => panic!("no setting: {other:?}"),
    }
    assert_eq!(d.cuts.iter().filter(|c| c.own).count(), 1, "counted once");
    assert!(shows(&h, &text::saved_setting("Copy paper")));
}

#[test]
fn the_form_cards_are_plain_words() {
    let cards = [
        text::NEW_MATERIAL_HINT,
        text::FORM_NAME_HINT,
        text::FORM_BRAND_HINT,
        text::FORM_BRAND_NEW_KIND,
        text::FORM_TYPE_EDIT_HINT,
        text::FORM_TYPE_OWN_WHY,
        text::FORM_MEASURE_HINT,
        text::FORM_BACKING_HINT,
        text::FORM_MAT_TACK_HINT,
        text::FORM_NEW_KIND_HINT,
        text::FORM_SAVE_HINT,
        text::FORM_CANCEL_HINT,
        text::DELETE_CONFIRM_HINT,
        text::KEEP_HINT,
        text::LINK_BODY,
        text::LINK_FIELD_HINT,
        text::LINK_CONFIRM_HINT,
        text::LINK_PICK_FIRST,
        text::LINK_YOURS_HINT,
        text::LINK_NO_MATCH,
        text::ADD_NO_MACHINE,
        text::ADD_MATERIAL_HINT,
        text::ADD_MACHINE_HINT,
        text::ADD_DEPTH_HINT,
        text::ADD_SPEED_HINT,
        text::ADD_FORCE_HINT,
        text::ADD_PASSES_HINT,
        text::THROUGH_Q_HINT,
        text::BACKING_Q_HINT,
        text::BACKING_NOT_ASKED,
        text::ADD_MONTH_HINT,
        text::ALSO_SETTING_HINT,
        text::ADD_CONFIRM_HINT,
        text::ANSWER_FIRST,
        text::ADDED,
        text::MAT_Q_HINT,
        engine_materials::PICK_A_TYPE,
        engine_materials::NEEDS_A_NAME,
        engine_materials::KIND_STAYS,
        engine_materials::IS_DEFAULT,
    ];
    for c in cards {
        plain_words(c);
    }
    for c in [
        text::delete_body("Vellum"),
        text::delete_users(2, 3).unwrap(),
        text::link_offer("ORACAL 641"),
        text::depth_auto("AutoBlade"),
        text::whole_number("force", "10"),
        text::band_format("grammage"),
        text::decimal("overcut", "0.5"),
    ] {
        plain_words(&c);
    }
    assert_eq!(text::delete_users(0, 0), None);
    assert!(text::delete_title("Vellum").ends_with('?'));
}

/// A card in plain words: a sentence ending, no em-dash, no ids, file
/// names or paths, and no sentence longer than 30 words.
fn plain_words(c: &str) {
    assert!(!c.trim().is_empty());
    assert!(c.ends_with('.'), "{c}");
    assert!(!c.contains('\u{2014}'), "{c}");
    assert!(
        !c.contains('_') && !c.contains(".toml") && !c.contains('/'),
        "{c}"
    );
    for sentence in flatcraft::ui::groups::full(c).split(". ") {
        assert!(sentence.split_whitespace().count() <= 30, "{sentence}");
    }
}

#[test]
fn the_yours_badge_keeps_clear_of_the_pin() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let own = own_vinyl(
        &s,
        "A very long name for my own roll of glossy vinyl",
        "Brand With A Rather Long Name",
    );
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &own);
    let pin = in_window(&h, Role::Button, text::PIN).rect();
    let badge = h
        .root()
        .children_recursive()
        .filter(|n| n.accesskit_node().value().as_deref() == Some(text::YOURS))
        .map(|n| n.rect())
        .find(|r| r.max.y > pin.min.y && r.min.y < pin.max.y)
        .expect("the heading's badge");
    assert!(!badge.intersects(pin), "{badge:?} {pin:?}");
    assert!(badge.max.x <= pin.min.x);
}

#[test]
fn a_new_material_follows_the_type_it_is_given() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    press(&mut h, text::NEW_MATERIAL);
    retype(&mut h, text::FORM_NAME, "Shimmer");
    choose(&mut h, text::FORM_TYPE, "Cardstock (heavy)");
    retype(&mut h, text::FORM_OVERCUT, "2");
    let heavy = field(&h, text::FORM_GRAMMAGE);
    let heavy_tack = material_ref(&s, "cardstock-heavy").facts.mat_tack;
    choose(&mut h, text::FORM_TYPE, "Copy paper");
    let paper = material_ref(&s, "copy-paper");
    // What the person typed stays; the rest follows the new type.
    assert_eq!(field(&h, text::FORM_OVERCUT), "2");
    let gsm = match paper.facts.grammage_gsm {
        None => String::new(),
        Some(flatcraft_materials::facts::Band::One(v)) => format!("{v}"),
        Some(flatcraft_materials::facts::Band::Range([a, b])) => format!("{a}-{b}"),
    };
    assert_eq!(field(&h, text::FORM_GRAMMAGE), gsm);
    assert_ne!(heavy, gsm, "the grammage changed with the type");
    assert_ne!(heavy_tack, paper.facts.mat_tack);
    assert_eq!(
        in_window(&h, Role::ComboBox, text::FORM_MAT_TACK)
            .accesskit_node()
            .value()
            .as_deref(),
        Some(paper.facts.mat_tack.label())
    );
    press(&mut h, text::FORM_SAVE);
    let g = s.lock().unwrap();
    let p = g.materials.data.own.products.values().next().unwrap();
    assert_eq!(p.type_id, "copy-paper");
    assert_eq!(
        p.facts,
        flatcraft_materials::model::FactsOverride {
            overcut_mm: Some(2.0),
            ..Default::default()
        }
    );
}

#[test]
fn editing_a_new_kind_keeps_its_own_type() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let kind = new_kind(&s, "Hand paper");
    let starts = s.lock().unwrap().materials.data.own.types[&kind]
        .start
        .clone();
    assert!(!starts.is_empty());
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &kind);
    press(&mut h, text::EDIT);
    // Its type is itself: dimmed, with why.
    let combo = in_window(&h, Role::ComboBox, text::FORM_TYPE);
    assert!(combo.accesskit_node().is_disabled());
    assert_eq!(
        combo.accesskit_node().value().as_deref(),
        Some("Hand paper")
    );
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::ComboBox,
        text::FORM_TYPE,
        text::FORM_TYPE_OWN_WHY
    ));
    // Emptying the grammage leaves it with none; the overcut changes.
    assert!(!field(&h, text::FORM_GRAMMAGE).is_empty());
    retype(&mut h, text::FORM_GRAMMAGE, "");
    retype(&mut h, text::FORM_OVERCUT, "1");
    press(&mut h, text::FORM_SAVE);
    assert!(!titled(&h, text::EDIT_TITLE));
    let g = s.lock().unwrap();
    let t = &g.materials.data.own.types[&kind];
    assert_eq!(t.grammage_gsm, None);
    assert_eq!(t.overcut_mm, 1.0);
    assert_eq!(t.start, starts);
    assert_eq!(t.name, "Hand paper");
}

#[test]
fn facts_out_of_range_are_refused_in_plain_words() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    press(&mut h, text::NEW_MATERIAL);
    retype(&mut h, text::FORM_NAME, "Odd card");
    choose(&mut h, text::FORM_TYPE, "Cardstock (heavy)");
    for (field_name, bad, says) in [
        (
            text::FORM_OVERCUT,
            "-1",
            "The overcut must be from 0 to 5 mm.",
        ),
        (
            text::FORM_OVERCUT,
            "50",
            "The overcut must be from 0 to 5 mm.",
        ),
    ] {
        retype(&mut h, field_name, bad);
        press(&mut h, text::FORM_SAVE);
        assert!(shows(&h, says), "{bad}");
    }
    retype(&mut h, text::FORM_OVERCUT, "0.5");
    retype(&mut h, text::FORM_GRAMMAGE, "300-250");
    press(&mut h, text::FORM_SAVE);
    assert!(shows(
        &h,
        "The grammage must be a number above 0, or a range from low to high"
    ));
    // No file names or field ids, and nothing written.
    assert!(!shows(&h, ".toml"));
    assert!(!shows(&h, "_mm"));
    assert!(titled(&h, text::NEW_TITLE));
    assert!(s.lock().unwrap().materials.data.own.products.is_empty());
    // The engine says the same for a thickness written the wrong way round.
    let refused = s
        .lock()
        .unwrap()
        .new_material(engine_materials::NewMaterial {
            name: "Odd vinyl".into(),
            type_id: "adhesive-vinyl-permanent".into(),
            facts: flatcraft_materials::model::FactsOverride {
                thickness_um: Some(flatcraft_materials::facts::Band::Range([90.0, 70.0])),
                ..Default::default()
            },
            ..Default::default()
        });
    let e = refused.unwrap_err();
    assert!(
        e.starts_with("The thickness must be a number above 0"),
        "{e}"
    );
    plain_words(&e);
}

#[test]
fn add_result_prefills_for_the_chosen_machine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cricut = export_machine(&s, "cricut-design-space-svg");
    let second = add_named_machine(&s, "file-output-gpgl-cameo2", "Second Cameo");
    add_named_machine(&s, "test-machine", "Workbench test");
    let suggests = |m: &MachineId| {
        let g = s.lock().unwrap();
        let d = engine_materials::detail(&g, "copy-paper", Some(m)).unwrap();
        let sg = d.pools[0].1.clone().unwrap();
        (
            sg.speed.to_string(),
            sg.force.to_string(),
            sg.passes.to_string(),
        )
    };
    let first = suggests(&file_output(&s));
    let other = suggests(&second);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    // The window shows the export machine: the form cuts on File Output
    // and takes its values.
    st_mut(&mut h).machine = Some(cricut);
    h.run_plan();
    press(&mut h, text::ADD_RESULT);
    let shown = |h: &AppHarness| {
        (
            field(h, text::ADD_SPEED),
            field(h, text::ADD_FORCE),
            field(h, text::ADD_PASSES),
        )
    };
    assert_eq!(shown(&h), first);
    // Test machines are not offered.
    let list = choices(&mut h, text::ADD_MACHINE);
    assert!(list.iter().any(|l| l == "Second Cameo"), "{list:?}");
    assert!(!list.iter().any(|l| l == "Workbench test"), "{list:?}");
    // Another machine: its values come in over what was typed.
    retype(&mut h, text::ADD_FORCE, "17");
    assert_eq!(field(&h, text::ADD_FORCE), "17");
    choose(&mut h, text::ADD_MACHINE, "Second Cameo");
    assert_eq!(shown(&h), other);
    assert_ne!(field(&h, text::ADD_FORCE), "17");
    // Added: the notice says so.
    in_window(&h, Role::RadioButton, text::THROUGH_YES).click();
    h.run_plan();
    in_window(&h, Role::RadioButton, text::BACKING_NO).click();
    h.run_plan();
    press(&mut h, text::ADD_CONFIRM);
    assert!(!titled(&h, text::ADD_TITLE));
    assert!(shows(&h, text::ADDED));
    let g = s.lock().unwrap();
    let r = g.cut_log().records().last().unwrap().clone();
    assert_eq!(r.local.machine_id, second.0);
}

#[test]
fn form_labels_fit_their_column() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let h = tall(&dir, &s);
    let font = h.ctx.global_style().text_styles[&egui::TextStyle::Body].clone();
    for label in [
        text::FORM_NAME,
        text::FORM_BRAND,
        text::FORM_TYPE,
        text::FORM_CUT,
        text::FORM_THICKNESS,
        text::FORM_GRAMMAGE,
        text::FORM_MAT_TACK,
        text::FORM_OVERCUT,
        text::LINK_FIELD,
        text::ADD_MATERIAL,
        text::ADD_MACHINE,
        text::ADD_DEPTH,
        text::ADD_SPEED,
        text::ADD_FORCE,
        text::ADD_PASSES,
        text::ADD_MONTH,
    ] {
        let w = h.ctx.fonts_mut(|f| {
            f.layout_no_wrap(label.to_string(), font.clone(), egui::Color32::WHITE)
                .size()
                .x
        });
        assert!(
            w <= flatcraft::ui::metrics::LABEL_MAX - flatcraft::ui::metrics::SPACE_4,
            "{label}: {w}"
        );
    }
}

/// Review fix: a material nobody knows has only invented values, so the
/// window's "Save as my setting" stays dimmed and says what to do.
#[test]
fn save_as_my_setting_is_dimmed_for_a_material_with_no_data() {
    let dir = tempfile::tempdir().unwrap();
    let types = dir
        .path()
        .join(flatcraft_materials::own::OWN_DIR)
        .join("types");
    std::fs::create_dir_all(&types).unwrap();
    std::fs::write(
        types.join("own-mystery-foil.toml"),
        "id = \"own-mystery-foil\"\nname = \"Mystery foil\"\ngroup = \"other\"\n\
         cut_intent = \"kiss\"\nbacking = true\ncut_from_back = false\nmat_tack = \"light\"\n\
         overcut_mm = 0.5\ncorner_mode = \"Arc\"\ntrack_enhancing = false\n\
         reverse_alternate_passes = false\ntips = \"\"\n",
    )
    .unwrap();
    let s = session(&dir);
    s.lock()
        .unwrap()
        .execute(
            "job.set_material",
            serde_json::json!({ "id": "own-mystery-foil" }),
            flatcraft_engine::session::Origin::User,
        )
        .unwrap();
    let mut h = tall(&dir, &s);
    app_mut(&mut h).ui.workspace = Workspace::Layout;
    h.run_plan();
    open(&mut h);
    pick(&mut h, "own-mystery-foil");
    assert!(disabled_button(&h, text::SAVE_SETTING));
    quick_cards(&mut h);
    assert!(card_says(
        &mut h,
        Role::Button,
        text::SAVE_SETTING,
        flatcraft_engine::materials::NOTHING_TO_SAVE
    ));
    // The machine is fine: "Narrow it down" says what is missing.
    assert!(disabled_button(&h, text::NARROW));
    assert!(card_says(
        &mut h,
        Role::Button,
        text::NARROW,
        text::NARROW_NO_DATA
    ));
    assert!(!text::NARROW_NO_DATA.contains("Pick a machine"));
}

// ------------------------------------------------- the card walk (Task 10)

/// One control of a window: its accesskit id (as text), role, name and
/// whether it is dimmed.
struct Control {
    id: String,
    role: Role,
    label: String,
    disabled: bool,
}

/// The roles a person can hover and act on: buttons, fields, choices and
/// the list's rows. The Materials window adds [`MARKS`].
const WALKED: [Role; 8] = [
    Role::Button,
    Role::TextInput,
    Role::MultilineTextInput,
    Role::SpinButton,
    Role::ComboBox,
    Role::CheckBox,
    Role::RadioButton,
    Role::ListItem,
];

/// The graph's plot, its marks and the list's clip marks. Only the
/// Materials window walks them: a dialog's badge is a picture, no control.
const MARKS: [Role; 2] = [Role::Image, Role::Canvas];

/// Whether `n` reads `text` (as its name or, for a label, its value).
fn reads(n: &egui_kittest::Node<'_>, text: &str) -> bool {
    let a = n.accesskit_node();
    a.label().as_deref() == Some(text) || a.value().as_deref() == Some(text)
}

/// The controls of the dialog that holds a node reading `anchor`. Only its
/// nodes count, so what is behind it neither hides nor adds one. Materials
/// and Machines are no dialogs: there, without one that reads `anchor`, it
/// is everything from the workspace tile down.
fn window_controls(h: &AppHarness, anchor: &str, marks: bool) -> Vec<Control> {
    let dialog = |n: &egui_kittest::Node<'_>| n.accesskit_node().role() == Role::Dialog;
    let holds = |d: &egui_kittest::Node<'_>| d.children_recursive().any(|n| reads(&n, anchor));
    let here = [Workspace::Materials, Workspace::Machines].contains(&app(h).ui.workspace)
        && !h
            .root()
            .children_recursive()
            .any(|n| dialog(&n) && holds(&n));
    let window = h
        .root()
        .children_recursive()
        .filter(|n| here || dialog(n))
        .filter(|d| holds(d))
        .reduce(|first, last| if here { first } else { last })
        .unwrap_or_else(|| panic!("no window holds {anchor}"));
    window
        .children_recursive()
        // What is above in the title bar comes before the tile; a row
        // that is scrolled out of sight may stand at its height.
        .skip_while(|n| here && n.accesskit_node().label().as_deref() != Some("Workspace"))
        .filter(|n| {
            let role = n.accesskit_node().role();
            WALKED.contains(&role) || (marks && MARKS.contains(&role))
        })
        .map(|n| {
            let a = n.accesskit_node();
            Control {
                id: format!("{:?}", a.id()),
                role: a.role(),
                label: a.label().unwrap_or_default(),
                disabled: a.is_disabled(),
            }
        })
        .collect()
}

/// Every text the app shows now (a label node keeps its text as value).
fn all_texts(h: &AppHarness) -> std::collections::BTreeSet<String> {
    h.root()
        .children_recursive()
        .filter_map(|n| {
            let a = n.accesskit_node();
            if a.role() == Role::Label {
                a.value()
            } else {
                a.label()
            }
        })
        .collect()
}

/// How often each text shows now (a mark's card repeats the mark's name).
fn text_counts(h: &AppHarness) -> std::collections::BTreeMap<String, usize> {
    let mut counts = std::collections::BTreeMap::new();
    for n in h.root().children_recursive() {
        let a = n.accesskit_node();
        let t = if a.role() == Role::Label {
            a.value()
        } else {
            a.label()
        };
        if let Some(t) = t {
            *counts.entry(t).or_insert(0) += 1;
        }
    }
    counts
}

/// Moves the pointer to an empty corner and waits until no card is left,
/// so the next card can only come from the next hovered control.
fn clear_hover(h: &mut AppHarness) -> std::collections::BTreeSet<String> {
    h.hover_at(egui::pos2(1395.0, 1195.0));
    let mut before = all_texts(h);
    for _ in 0..10 {
        h.run_plan();
        let now = all_texts(h);
        if now == before {
            return now;
        }
        before = now;
    }
    panic!("a hover card did not go away");
}

/// What a walk saw: the controls by role and name, how many were dimmed,
/// and the ones that showed no card.
struct Walk {
    seen: Vec<(Role, String)>,
    dimmed: usize,
    missing: Vec<String>,
}

impl Walk {
    fn has(&self, role: Role, label: &str) -> bool {
        self.seen.iter().any(|(r, l)| *r == role && l == label)
    }

    fn has_prefix(&self, role: Role, prefix: &str) -> bool {
        self.seen
            .iter()
            .any(|(r, l)| *r == role && l.starts_with(prefix))
    }
}

/// A sentence of more than a few words: what a card says.
fn sentence(t: &str) -> bool {
    t.len() > 20 && t.ends_with(['.', '!', '?'])
}

/// Hovers every control of the window that holds `anchor`. A card is the
/// new text the hover brought: a sentence of more than a few words.
fn walk(h: &mut AppHarness, anchor: &str, marks: bool) -> Walk {
    let controls = window_controls(h, anchor, marks);
    let mut missing = Vec::new();
    let find = |h: &AppHarness, id: &str| {
        h.root()
            .children_recursive()
            .find(|n| format!("{:?}", n.accesskit_node().id()) == id)
            .map(|n| n.rect().center())
    };
    for c in &controls {
        if let Some(n) = h
            .root()
            .children_recursive()
            .find(|n| format!("{:?}", n.accesskit_node().id()) == c.id)
        {
            n.scroll_to_me();
        }
        h.run_plan();
        let before = clear_hover(h);
        let Some(at) = find(h, &c.id) else {
            missing.push(format!("{:?} {} (gone)", c.role, c.label));
            continue;
        };
        h.hover_at(at);
        // A mark of the graph has a card that names it: its title is the
        // head of the mark's name ("Start value", "Your setting"), or, for a
        // rated cut, "Rated cut" over the cut's own line, which then shows
        // once more than before. Any other control shows a new sentence.
        let mark = c.role == Role::Image;
        let counted = text_counts(h);
        let shown = (0..20).any(|_| {
            h.run_plan();
            if mark {
                let now = text_counts(h);
                let more = |t: &str| {
                    now.get(t).copied().unwrap_or(0) > counted.get(t).copied().unwrap_or(0)
                };
                let titled = now
                    .keys()
                    .any(|t| more(t) && t != &c.label && c.label.starts_with(&format!("{t}:")));
                titled || (more(text::CUT_TITLE) && more(&c.label))
            } else {
                all_texts(h).difference(&before).any(|t| sentence(t))
            }
        });
        if !shown {
            missing.push(format!("{:?} {} (dimmed {})", c.role, c.label, c.disabled));
        }
    }
    clear_hover(h);
    Walk {
        seen: controls.iter().map(|c| (c.role, c.label.clone())).collect(),
        dimmed: controls.iter().filter(|c| c.disabled).count(),
        missing,
    }
}

/// Walks the window that holds `anchor` and checks that every control
/// showed a card and that there were at least `least` of them.
fn walk_all(h: &mut AppHarness, anchor: &str, what: &str, least: usize) -> Walk {
    let w = walk(h, anchor, anchor == text::DETAILS_TITLE);
    assert_eq!(
        w.missing,
        Vec::<String>::new(),
        "{what}: controls without a card"
    );
    assert!(
        w.seen.len() >= least,
        "{what}: only {} controls",
        w.seen.len()
    );
    w
}

/// Two blades for the Cameo 2, so Manage machines shows the blade combo.
fn two_blades(s: &SharedSession) {
    let mut g = s.lock().unwrap();
    let mut db = (*flatcraft_materials::Database::shipped()).clone();
    db.machines
        .get_mut("silhouette-cameo-2")
        .unwrap()
        .blades
        .push("silhouette-premium".into());
    db.blades.insert(
        "silhouette-premium".into(),
        flatcraft_materials::model::Blade {
            id: "silhouette-premium".into(),
            name: "Premium blade".into(),
            depth_range: None,
            ..Default::default()
        },
    );
    let own = g.materials.data.own.clone();
    g.replace_materials(flatcraft_materials::Materials::new(
        vec![std::sync::Arc::new(db)],
        own,
    ));
}

/// Every button, combo, field, row and mark of Materials, its
/// forms (New material, Edit, Link to, Add a result, the delete
/// question), "How did it go?" (a design step and a force ladder) and the
/// blade row of Machines shows a card when hovered.
#[test]
fn every_control_in_the_window_has_a_card() {
    use flatcraft::ui::manage_machines as manage;
    use flatcraft::ui::outcome::{self, RatingDialog};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    common::materials::with_reports(&s);
    import_square(&s);
    set_material(&s, "copy-paper");
    common::materials::own_cuts(&s);
    // Another vinyl cut that worked, so the suggestion lies between two and
    // its mark on none.
    let good = Some(engine_materials::Backing::No);
    common::materials::add(&s, common::materials::VINYL_651, 1, 11, Through::Yes, good);
    // A rated wide ladder: Narrow it down and the squares' Save as my
    // setting show; the job it was sent with has a design step too.
    rated_wide_ladder(&s);
    // One own cut left out of the fit, for the hidden fold.
    {
        let mut g = s.lock().unwrap();
        let id = g.cut_log().records()[0].local.id.clone();
        g.set_hidden(
            HiddenPoint::Own {
                record_id: id,
                cut: 0,
            },
            true,
        )
        .unwrap();
    }
    let own = own_vinyl(&s, "ORACAL 641", "ORAFOL");
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    quick_cards(&mut h);

    // The list with copy paper picked and every fold of its details open.
    pick(&mut h, "copy-paper");
    let d = detail(&h);
    assert!(d.hidden >= 1, "a hidden cut");
    press(&mut h, text::FACTS_TITLE);
    press(&mut h, text::TIPS_NAME);
    unfold(&mut h, &text::cuts_title(d.cuts.len()));
    unfold(&mut h, &text::hidden(d.hidden));
    let w = walk_all(&mut h, text::DETAILS_TITLE, "the list with copy paper", 75);
    for name in [
        text::USE_THIS,
        text::SAVE_SETTING,
        text::LADDER,
        text::NARROW,
        text::NEW_MATERIAL,
        text::GRAPH,
        text::COL_YOUR_SETTING,
    ] {
        assert!(w.has(Role::Button, name), "{name}");
    }
    for prefix in [
        text::LEAVE_OUT,
        text::PUT_BACK,
        text::HIDE_POINT,
        text::DELETE_RESULT,
        text::SAVE_SETTING,
    ] {
        assert!(
            w.has_prefix(Role::Button, &format!("{prefix}: ")),
            "{prefix} on a cut"
        );
    }
    for name in [text::MACHINE, text::TYPE, text::BRAND, text::SHOWN] {
        assert!(w.has(Role::ComboBox, name), "{name}");
    }
    assert!(w.has(Role::TextInput, text::SEARCH));
    assert!(w.has(Role::MultilineTextInput, text::NOTES_FIELD));
    assert!(w.seen.iter().any(|(r, _)| *r == Role::ListItem), "rows");
    assert!(w.dimmed >= 3, "dimmed: {}", w.dimmed);

    // An own product: Edit, Delete and Link to apply, with the link offer.
    pick(&mut h, &own);
    let w = walk_all(
        &mut h,
        text::DETAILS_TITLE,
        "the list with an own product",
        55,
    );
    assert!(w.has(Role::Button, text::LINK_YOURS));

    // The graph, on a product with reports and own cuts.
    press(&mut h, text::GRAPH);
    pick(&mut h, common::materials::VINYL_651);
    h.run_plan();
    let w = walk_all(&mut h, text::DETAILS_TITLE, "the graph", 50);
    assert!(w.has(Role::Button, text::FIT_ALL));
    assert!(w.has(Role::Canvas, text::PLOT_NAME));
    assert!(
        w.seen.iter().filter(|(r, _)| *r == Role::Image).count() >= 5,
        "the marks"
    );
    press(&mut h, text::LIST);

    // New material, once a type is picked so the facts show.
    press(&mut h, text::NEW_MATERIAL);
    choose(&mut h, text::FORM_TYPE, "Adhesive vinyl (permanent)");
    let w = walk_all(&mut h, text::NEW_TITLE, "New material", 12);
    assert!(w.has(Role::CheckBox, text::FORM_NEW_KIND));
    assert!(w.has(Role::CheckBox, text::FORM_STEADY));
    press(&mut h, text::FORM_CANCEL);

    // Edit, the delete question and Link to on the own product.
    pick(&mut h, &own);
    press(&mut h, text::EDIT);
    walk_all(&mut h, text::EDIT_TITLE, "Edit", 12);
    press(&mut h, text::FORM_CANCEL);
    press(&mut h, text::DELETE);
    walk_all(&mut h, text::KEEP, "the delete question", 3);
    press(&mut h, text::KEEP);
    press(&mut h, text::LINK);
    walk_all(&mut h, text::LINK_TITLE, "Link to", 3);
    press(&mut h, text::FORM_CANCEL);

    // Add a result, before and after the first answer.
    pick(&mut h, "copy-paper");
    press(&mut h, text::ADD_RESULT);
    let w = walk_all(&mut h, text::ADD_TITLE, "Add a result", 14);
    assert!(w.has(Role::RadioButton, text::THROUGH_NO));
    in_window(&h, Role::RadioButton, text::THROUGH_NO).click();
    h.run_plan();
    walk_all(&mut h, text::ADD_TITLE, "Add a result after No", 14);
    press(&mut h, text::FORM_CANCEL);
    close(&mut h);

    // "How did it go?" on the job with a design step and the ladder, its
    // More open; then after "No", with the second question dimmed.
    let entry = s.lock().unwrap().cut_log().entries.last().unwrap().clone();
    let rating = RatingDialog::about(&entry, &s.lock().unwrap()).expect("rateable");
    assert!(!rating.blocks.is_empty() && !rating.ladders.is_empty());
    app_mut(&mut h).ui.outcome = Some(rating);
    h.run_plan();
    in_window(&h, Role::Button, outcome::MORE).click();
    h.run_plan();
    let w = walk_all(&mut h, outcome::TITLE, "How did it go?", 40);
    assert!(w.has(Role::RadioButton, outcome::THROUGH_YES));
    assert!(w.has(Role::CheckBox, outcome::NEW_BLADE));
    assert!(w.has(Role::Button, outcome::SAVE));
    assert!(
        w.seen
            .iter()
            .any(|(r, l)| *r == Role::RadioButton && l.contains(outcome::SKIP)),
        "the ladder grid"
    );
    in_window(&h, Role::RadioButton, outcome::THROUGH_NO).click();
    h.run_plan();
    let w = walk_all(&mut h, outcome::TITLE, "How did it go? after No", 40);
    assert!(w.dimmed >= 2, "the second question is dimmed");
    in_window(&h, Role::Button, outcome::CANCEL).click();
    h.run_plan();
    assert!(app(&h).ui.outcome.is_none());

    // Machines: the blade row with one blade (its name as text) and
    // with two (a combo), and "I put in a new blade".
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::ManageMachines]);
    h.run_plan();
    app_mut(&mut h).ui.manage.selected = Some(file_output(&s));
    h.run_plan();
    let w = walk_all(&mut h, flatcraft::ui::machines::list::TITLE, "Machines", 10);
    assert!(w.has(Role::Button, manage::NEW_BLADE));
    let before = clear_hover(&mut h);
    let at = h.get_by_label("Ratchet blade").rect().center();
    h.hover_at(at);
    h.run_plan();
    h.run_plan();
    assert!(
        all_texts(&h)
            .difference(&before)
            .any(|t| t == manage::BLADE_HINT),
        "the one blade's card"
    );
    two_blades(&s);
    h.run_plan();
    let w = walk_all(
        &mut h,
        flatcraft::ui::machines::list::TITLE,
        "Machines with two blades",
        10,
    );
    assert!(w.has(Role::ComboBox, manage::BLADE));
}

// ------------------------------------------------- Steady feed (0.3.0)

/// Whether the tick box `name` of the window is ticked.
fn ticked(h: &AppHarness, name: &str) -> bool {
    in_window(h, Role::CheckBox, name)
        .accesskit_node()
        .toggled()
        == Some(egui::accesskit::Toggled::True)
}

fn tick_disabled(h: &AppHarness, name: &str) -> bool {
    in_window(h, Role::CheckBox, name)
        .accesskit_node()
        .is_disabled()
}

/// New material with `name`, of the type named `type_name`.
fn new_form(h: &mut AppHarness, name: &str, type_name: &str) {
    press(h, text::NEW_MATERIAL);
    in_window(h, Role::TextInput, text::FORM_NAME).click();
    h.run_plan();
    in_window(h, Role::TextInput, text::FORM_NAME).type_text(name);
    h.run_plan();
    choose(h, text::FORM_TYPE, type_name);
}

fn own_steady(s: &SharedSession, id: &str) -> Option<bool> {
    s.lock().unwrap().materials.data.own.products[id]
        .facts
        .track_enhancing
}

#[test]
fn new_material_has_a_steady_feed_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    quick_cards(&mut h);
    new_form(&mut h, "Long vinyl", "Adhesive vinyl (permanent)");
    // File Output is a Cameo 2: the switch applies, and it starts off.
    assert!(!tick_disabled(&h, text::FORM_STEADY));
    assert!(!ticked(&h, text::FORM_STEADY));
    assert_eq!(
        text::FORM_STEADY,
        flatcraft::ui::profiles_window::STEADY_FEED
    );
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        text::FORM_STEADY,
        text::FORM_STEADY_HINT
    ));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        text::FORM_STEADY,
        "feed rollers"
    ));
    in_window(&h, Role::CheckBox, text::FORM_STEADY).click();
    h.run_plan();
    assert!(ticked(&h, text::FORM_STEADY));
    press(&mut h, text::FORM_SAVE);
    let id = {
        let g = s.lock().unwrap();
        let (id, p) = g.materials.data.own.products.iter().next().unwrap();
        assert_eq!(p.product, "Long vinyl");
        id.clone()
    };
    assert_eq!(own_steady(&s, &id), Some(true));
    h.run_plan();
    // Edit shows it ticked; the keyboard unticks it (focus and Space).
    press(&mut h, text::EDIT);
    assert!(titled(&h, text::EDIT_TITLE));
    assert!(ticked(&h, text::FORM_STEADY));
    in_window(&h, Role::CheckBox, text::FORM_STEADY).focus();
    h.run_plan();
    h.key_press(egui::Key::Space);
    h.run_plan();
    assert!(!ticked(&h, text::FORM_STEADY));
    press(&mut h, text::FORM_SAVE);
    assert_eq!(own_steady(&s, &id), Some(false));
    h.run_plan();
    // An untouched switch writes nothing.
    new_form(&mut h, "Plain vinyl", "Adhesive vinyl (permanent)");
    press(&mut h, text::FORM_SAVE);
    let g = s.lock().unwrap();
    let plain = g
        .materials
        .data
        .own
        .products
        .values()
        .find(|p| p.product == "Plain vinyl")
        .unwrap();
    assert_eq!(
        plain.facts,
        flatcraft_materials::model::FactsOverride::default()
    );
}

#[test]
fn the_steady_feed_switch_says_why_it_is_dimmed() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let cameo4 = add_named_machine(&s, "silhouette-cameo-4", "Cameo 4");
    let cricut = export_machine(&s, "cricut-design-space-svg");
    let own = s
        .lock()
        .unwrap()
        .new_material(engine_materials::NewMaterial {
            name: "My vinyl".into(),
            type_id: "adhesive-vinyl-permanent".into(),
            facts: flatcraft_materials::model::FactsOverride {
                track_enhancing: Some(true),
                ..Default::default()
            },
            ..Default::default()
        })
        .unwrap();
    let mut h = tall(&dir, &s);
    open(&mut h);
    quick_cards(&mut h);
    let gone = add_named_machine(&s, "a-preset-that-is-gone", "Old plotter");
    for (machine, why) in [
        (cameo4, engine_materials::STEADY_NOT_CAMEO12),
        (cricut, engine_materials::STEADY_NO_CAPABILITY),
    ] {
        st_mut(&mut h).machine = Some(machine);
        h.run_plan();
        new_form(&mut h, "Dimmed vinyl", "Adhesive vinyl (permanent)");
        assert!(tick_disabled(&h, text::FORM_STEADY), "{why}");
        assert!(card_says(&mut h, Role::CheckBox, text::FORM_STEADY, why));
        press(&mut h, text::FORM_CANCEL);
        // A dimmed switch still shows the material's own value.
        pick(&mut h, &own);
        press(&mut h, text::EDIT);
        assert!(tick_disabled(&h, text::FORM_STEADY));
        assert!(ticked(&h, text::FORM_STEADY));
        press(&mut h, text::FORM_CANCEL);
    }
    // A machine whose preset is gone cannot be asked for it either.
    st_mut(&mut h).machine = Some(gone);
    h.run_plan();
    // ...and it is no export machine: the units switch stays live.
    assert!(!disabled_button(&h, text::GRAMS));
    new_form(&mut h, "Dimmed vinyl", "Adhesive vinyl (permanent)");
    assert!(tick_disabled(&h, text::FORM_STEADY));
    assert!(card_says(
        &mut h,
        Role::CheckBox,
        text::FORM_STEADY,
        engine_materials::STEADY_NO_CAPABILITY
    ));
}

// ------------------------------------------------- the workspace (0.4.0)

/// A design with two steps, both in copy paper; the ids of the steps.
fn two_steps(s: &SharedSession) -> (u32, u32) {
    import_square(s);
    set_material(s, "copy-paper");
    let first = active_step(s).id.0;
    run_cmd(s, "steps.add", json!({}));
    let second = {
        let g = s.lock().unwrap();
        g.doc().document.job.steps.last().unwrap().id.0
    };
    assert_ne!(first, second);
    show_step(s, second);
    run_cmd(
        s,
        "job.set_material",
        json!({ "id": "copy-paper", "step": second }),
    );
    show_step(s, first);
    (first, second)
}

fn show_step(s: &SharedSession, id: u32) {
    run_cmd(s, "steps.show", json!({ "id": id, "active": true }));
}

/// The material and the values set by hand of every step of the design at
/// `doc`.
fn steps(s: &SharedSession, doc: usize) -> Vec<(String, Option<u8>)> {
    let g = s.lock().unwrap();
    let steps = &g.docs[doc].document.job.steps;
    let of = |st: &flatcraft_core::document::Step| (st.material_id.clone(), st.force);
    steps.iter().map(of).collect()
}

/// A second design in a tab of its own, made the active one.
fn another_design(s: &SharedSession) {
    run_cmd(s, "document.new", json!({}));
    import_square(s);
    set_material(s, "copy-paper");
}

/// The mouse button goes down, or up, where the pointer is.
fn mouse(h: &mut AppHarness, at: egui::Pos2, pressed: bool) {
    h.event(egui::Event::PointerButton {
        pos: at,
        button: egui::PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    });
    h.step();
}

/// The row of `name`, double-clicked.
fn double_click(h: &mut AppHarness, name: &str) {
    // A frame of the test is a quarter of a second.
    let ctx = h.ctx.clone();
    ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    for _ in 0..12 {
        h.step();
    }
    let at = in_window(h, Role::ListItem, name).rect().center();
    common::double_click_at(h, at);
    h.run_plan();
}

/// From Home a person only looks around, also while a design is open; a
/// click on a design's tab says which one they mean.
#[test]
fn materials_from_home_only_looks_around() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    save_setting(&s, "copy-paper", 10);
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Home);
    go(&mut h, Workspace::Materials);
    assert_eq!(app(&h).ui.place, Workspace::Home);
    pick(&mut h, "vellum");
    let before = undo_len(&s);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    double_click(&mut h, "Vellum, any brand");
    assert_eq!(job_material(&s), "copy-paper");
    assert_eq!(undo_len(&s), before, "nothing changed");
    pick(&mut h, "copy-paper");
    quick_cards(&mut h);
    for name in [
        text::USE_THIS,
        text::LOWER,
        text::USE_IN_JOB,
        text::SAVE_SETTING,
    ] {
        assert!(disabled_button(&h, name), "{name}");
        assert!(
            card_says(&mut h, Role::Button, name, text::NO_DOCUMENT),
            "{name}"
        );
    }

    // Two designs: a click on the other tab picks it.
    another_design(&s);
    let ids: Vec<u64> = s.lock().unwrap().docs.iter().map(|d| d.id()).collect();
    h.run_plan();
    assert_eq!(
        app(&h).ui.place,
        Workspace::Home,
        "an agent's design is no pick"
    );
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Switch(ids[0])]);
    h.run_plan();
    assert!(is_open(&h), "still in Materials");
    assert!(!disabled_button(&h, text::HIGHER));
    double_click(&mut h, "Vellum, any brand");
    assert_eq!(steps(&s, 0), [("vellum".to_string(), None)]);
    assert_eq!(steps(&s, 1), [("copy-paper".to_string(), None)]);

    // The tab of the design that is the active one already picks it too.
    go(&mut h, Workspace::Home);
    go(&mut h, Workspace::Materials);
    assert_eq!(app(&h).ui.place, Workspace::Home);
    let tab = h
        .root()
        .children_recursive()
        .find(|n| {
            let a = n.accesskit_node();
            let named = a.label().is_some_and(|l| l.starts_with("Untitled 1"));
            named && a.role() == Role::Button
        })
        .expect("the tab of the first design")
        .rect();
    common::click_at(&mut h, tab.center());
    h.run_plan();
    assert_ne!(app(&h).ui.place, Workspace::Home);
    pick(&mut h, "copy-paper");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(steps(&s, 0), [("copy-paper".to_string(), None)]);
}

/// Jobs, the Journal and Machines on the way change nothing: Materials
/// works on the design the person was in before.
#[test]
fn materials_from_jobs_works_on_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    for way in [Workspace::Jobs, Workspace::Journal, Workspace::Machines] {
        go(&mut h, Workspace::Prepare);
        go(&mut h, way);
        go(&mut h, Workspace::Materials);
        assert_eq!(app(&h).ui.place, Workspace::Prepare, "{way:?}");
        pick(&mut h, "copy-paper");
        assert!(!disabled_button(&h, text::HIGHER), "{way:?}");
        double_click(&mut h, "Vellum, any brand");
        assert_eq!(job_material(&s), "vellum", "{way:?}");
        set_material(&s, "copy-paper");
    }
}

/// The active step, the design or the machine changes between the frame
/// the person saw and the click: the click writes nowhere, and the next
/// one writes to what shows then.
#[test]
fn a_click_never_writes_to_the_step_of_before() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (first, second) = two_steps(&s);
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    let paper = || ("copy-paper".to_string(), None);
    // The step changes: a button of the details, and Enter.
    pick(&mut h, "copy-paper");
    let higher = in_window(&h, Role::Button, text::HIGHER).rect().center();
    h.hover_at(higher);
    h.run_plan();
    show_step(&s, second);
    mouse(&mut h, higher, true);
    mouse(&mut h, higher, false);
    assert_eq!(steps(&s, 0), [paper(), paper()], "Higher");
    mouse(&mut h, higher, true);
    mouse(&mut h, higher, false);
    assert!(steps(&s, 0)[1].1.is_some(), "the next click counts");
    assert_eq!(steps(&s, 0)[0], paper());
    run_cmd(&s, "edit.undo", json!({}));
    pick(&mut h, "vellum");
    show_step(&s, first);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(steps(&s, 0), [paper(), paper()], "Enter");
    show_step(&s, second);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(steps(&s, 0), [paper(), paper()], "Enter");
    // The next one goes to the step that shows now.
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(steps(&s, 0), [paper(), ("vellum".to_string(), None)]);

    // It changes while the mouse button is down.
    let at = in_window(&h, Role::ListItem, "Copy paper, any brand")
        .rect()
        .center();
    common::click_at(&mut h, at);
    h.run_plan();
    let button = in_window(&h, Role::Button, text::USE_IN_JOB)
        .rect()
        .center();
    h.hover_at(button);
    h.run_plan();
    mouse(&mut h, button, true);
    another_design(&s);
    set_material(&s, "vellum");
    h.run_plan();
    mouse(&mut h, button, false);
    h.run_plan();
    assert_eq!(steps(&s, 0), [paper(), ("vellum".to_string(), None)]);
    assert_eq!(
        steps(&s, 1),
        [("vellum".to_string(), None)],
        "the other design"
    );

    // The design was closed: the click does not land in the next one.
    let ids: Vec<u64> = s.lock().unwrap().docs.iter().map(|d| d.id()).collect();
    pick(&mut h, "copy-paper");
    s.lock()
        .unwrap()
        .execute(
            "document.close",
            json!({ "doc_id": ids[1], "discard_changes": true }),
            Origin::User,
        )
        .unwrap();
    show_step(&s, second);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(steps(&s, 0), [paper(), ("vellum".to_string(), None)]);
}

/// Types `what` into the notes of the picked material and leaves the keys
/// there.
fn type_notes(h: &mut AppHarness, what: &str) {
    in_window(h, Role::MultilineTextInput, text::NOTES_FIELD).scroll_to_me();
    h.run_plan();
    in_window(h, Role::MultilineTextInput, text::NOTES_FIELD).click();
    h.run_plan();
    in_window(h, Role::MultilineTextInput, text::NOTES_FIELD).type_text(what);
    h.run_plan();
}

fn stored_notes(s: &SharedSession, material: &str) -> Option<String> {
    let g = s.lock().unwrap();
    g.materials.data.own.notes.get(material).cloned()
}

/// Notes half typed are saved whichever way the person leaves: a
/// workspace, the way back, or quitting.
#[test]
fn leaving_materials_saves_the_notes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    type_notes(&mut h, "Sticks to the mat.");
    assert_eq!(stored_notes(&s, "copy-paper"), None, "not while typing");
    go(&mut h, Workspace::Jobs);
    assert_eq!(
        stored_notes(&s, "copy-paper").as_deref(),
        Some("Sticks to the mat.")
    );
    // With the panel folded over them, too.
    go(&mut h, Workspace::Materials);
    pick(&mut h, "vellum");
    type_notes(&mut h, "Curls.");
    fold_details(&mut h, true);
    go(&mut h, Workspace::Layout);
    assert_eq!(stored_notes(&s, "vellum").as_deref(), Some("Curls."));
    // Quitting.
    fold_details(&mut h, false);
    go(&mut h, Workspace::Materials);
    type_notes(&mut h, " Use a new blade.");
    let id = egui::ViewportId::ROOT;
    let viewport = h.input_mut().viewports.entry(id).or_default();
    viewport.events.push(egui::ViewportEvent::Close);
    h.step();
    let vellum = stored_notes(&s, "vellum").unwrap();
    assert!(vellum.contains("Use a new blade."), "{vellum}");
}

/// Notes that cannot be written are not lost: the reason shows, the field
/// has them again, and the next way out saves them.
#[test]
fn notes_that_cannot_be_saved_stay_in_the_field() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    // A file where the folder of the own materials goes.
    let own = dir.path().join("materials");
    let away = dir.path().join("materials-away");
    let had = own.exists();
    if had {
        std::fs::rename(&own, &away).unwrap();
    }
    std::fs::write(&own, "in the way").unwrap();
    type_notes(&mut h, "Sticks to the mat.");
    // Another material: the notes of the first one are saved, or kept.
    in_window(&h, Role::ListItem, "Copy paper, any brand").click();
    h.run_plan();
    pick(&mut h, "vellum");
    h.run_plan();
    assert_eq!(stored_notes(&s, "copy-paper"), None);
    let errors = app(&h).ui.toasts.len();
    assert!(errors >= 1, "the reason shows");
    pick(&mut h, "copy-paper");
    let field = in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD);
    assert_eq!(field.value().as_deref(), Some("Sticks to the mat."));
    for _ in 0..5 {
        h.run_plan();
    }
    assert_eq!(app(&h).ui.toasts.len(), errors, "said once");
    std::fs::remove_file(&own).unwrap();
    if had {
        std::fs::rename(&away, &own).unwrap();
    }
    go(&mut h, Workspace::Jobs);
    assert_eq!(
        stored_notes(&s, "copy-paper").as_deref(),
        Some("Sticks to the mat.")
    );
}

/// A form that was open when the workspace changed is gone: no dialog that
/// nobody sees keeps the keys, here or when the person comes back.
#[test]
fn no_form_stays_behind_when_materials_is_left() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    for form in [text::NEW_MATERIAL, text::ADD_RESULT] {
        open(&mut h);
        pick(&mut h, "copy-paper");
        press(&mut h, form);
        assert!(
            st(&h).form_open() && flatcraft::ui::modal_open(app(&h)),
            "{form}"
        );
        // Not by the person: a job or an agent changes the workspace.
        app_mut(&mut h).ui.workspace = Workspace::Jobs;
        h.run_plan();
        assert!(!flatcraft::ui::modal_open(app(&h)), "{form}");
        open(&mut h);
        assert!(!st(&h).form_open(), "{form}");
    }
}

/// The search, the filters, the pick, the view and the units stay while
/// FlatCraft runs, and the picked row is in view again.
#[test]
fn materials_keeps_its_place() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 640.0], 8, |a| a);
    open(&mut h);
    search(&mut h, "vinyl");
    let kind = "adhesive-vinyl-permanent".to_string();
    st_mut(&mut h).type_filter = Some(kind.clone());
    st_mut(&mut h).units = flatcraft::ui::materials_window::list::Units::GramsMmS;
    pick(&mut h, "orafol-oracal-651-eu");
    press(&mut h, text::GRAPH);
    let ids = st(&h).shown_ids();
    go(&mut h, Workspace::Machines);
    go(&mut h, Workspace::Materials);
    assert_eq!(st(&h).query, "vinyl");
    assert_eq!(st(&h).type_filter, Some(kind));
    assert_eq!(st(&h).selected.as_deref(), Some("orafol-oracal-651-eu"));
    assert_eq!(st(&h).view, mw::View::Graph);
    let units = flatcraft::ui::materials_window::list::Units::GramsMmS;
    assert_eq!(st(&h).units, units);
    assert_eq!(st(&h).shown_ids(), ids);

    // A pick made out of sight (a lower window, say) is in view on arrival.
    st_mut(&mut h).view = mw::View::List;
    st_mut(&mut h).query.clear();
    st_mut(&mut h).type_filter = None;
    pick(&mut h, "copy-paper");
    go(&mut h, Workspace::Jobs);
    let last = engine_ids(&s, RowQuery::default()).last().unwrap().clone();
    st_mut(&mut h).selected = Some(last);
    go(&mut h, Workspace::Materials);
    let rows = list_rows(&h);
    let list = st(&h).rect.unwrap();
    let picked = rows.iter().find(|r| r.0 == "Window cling, any brand");
    let picked = picked.unwrap_or_else(|| panic!("the pick is out of sight: {rows:?}"));
    assert!(picked.1 >= list.top() && picked.2 <= list.bottom() - metrics::ROW);
}

/// Materials takes a snapshot of its own and plans nothing for it; an idle
/// frame builds no row and no list again.
#[test]
fn nothing_is_planned_for_materials() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    let builds = (st(&h).builds(), st(&h).room_builds(), st(&h).list_builds());
    for _ in 0..5 {
        h.step();
    }
    assert!(app(&h).ui.cut.plan.is_none(), "no plan");
    let now = (st(&h).builds(), st(&h).room_builds(), st(&h).list_builds());
    assert_eq!(now, builds, "an idle frame builds nothing");
    assert!(!app(&h).ui.cut.canvas_rect.is_positive());
}

/// Enter that ends the typing in the search field is the field's, and an
/// open list of the bar keeps the arrows; Escape closes it and leaves
/// Materials as it is.
#[test]
fn the_list_keys_wait_for_a_field_or_an_open_list() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "vellum");
    search(&mut h, "vellum");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(job_material(&s), "copy-paper", "the field's Enter");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(job_material(&s), "vellum", "now it is the list's");
    st_mut(&mut h).query.clear();
    pick(&mut h, "copy-paper");
    in_window(&h, Role::Button, "Find").click();
    h.run_plan();
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(st(&h).selected.as_deref(), Some("copy-paper"));
    h.key_press(egui::Key::Escape);
    h.run_plan();
    assert!(is_open(&h), "Escape leaves nothing");
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_ne!(
        st(&h).selected.as_deref(),
        Some("copy-paper"),
        "the keys are back"
    );
}

/// The controls on the bar itself: name, role and rect.
fn on_bar(h: &AppHarness) -> Vec<(String, Role, egui::Rect)> {
    let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
    [Role::Button, Role::ComboBox, Role::TextInput]
        .into_iter()
        .flat_map(|role| h.query_all_by_role(role))
        .filter(|n| {
            let r = n.rect();
            r.left() > tile.right() && r.top() >= tile.top() && r.top() < tile.bottom()
        })
        .map(|n| {
            let a = n.accesskit_node();
            (a.label().unwrap_or_default(), a.role(), n.rect())
        })
        .collect()
}

fn bar_rect(h: &AppHarness, name: &str) -> Option<egui::Rect> {
    let mut all = on_bar(h).into_iter();
    all.find(|(n, ..)| n == name).map(|(_, _, r)| r)
}

/// A footer of the bar, not a tile: as tall as a footer.
fn is_footer(h: &AppHarness, name: &str) -> bool {
    bar_rect(h, name).is_some_and(|r| r.height() <= metrics::GROUP_FOOTER + 0.5)
}

/// Nothing runs past the edge or over another control at any width, View
/// and Find never become tiles, and what a folded group leaves out is in
/// its list.
#[test]
fn the_materials_bar_fits_at_every_width() {
    use flatcraft::ui::materials_window::bar::GROUPS;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().machines.list[0].name =
        "The Cameo in the workshop behind the big window".into();
    let mut h = tall(&dir, &s);
    open(&mut h);
    let short = "Cameo 2";
    for width in (900..=1700).step_by(50) {
        h.set_size(egui::vec2(width as f32, 900.0));
        h.run_plan();
        let tile = h.get_by_role_and_label(Role::Button, "Workspace").rect();
        let panel = egui::Rect::from_min_max(
            tile.right_top(),
            egui::pos2(width as f32 - metrics::SPACE_8, tile.bottom()),
        );
        let all = on_bar(&h);
        for (i, (name, _, r)) in all.iter().enumerate() {
            assert!(panel.expand(0.5).contains_rect(*r), "{width}: {name} {r:?}");
            for (other, _, o) in &all[i + 1..] {
                let apart = !r.shrink(0.5).intersects(o.shrink(0.5));
                assert!(apart, "{width}: {name} {r:?} over {other} {o:?}");
            }
        }
        for name in ["View", "Find"] {
            assert!(is_footer(&h, name), "{width}: {name}");
        }
        for name in [
            text::LIST,
            text::GRAPH,
            text::SEARCH,
            text::TYPE,
            text::BRAND,
            text::SHOWN,
        ] {
            assert!(bar_rect(&h, name).is_some(), "{width}: {name}");
        }
    }
    // The smallest window: Yours is its tile, and every control is in the
    // list of its group.
    h.set_size(egui::vec2(flatcraft::ui::MIN_WINDOW[0], 900.0));
    h.run_plan();
    assert!(!is_footer(&h, "Yours"));
    let held: [&[(Role, &str)]; 4] = [
        &[(Role::Button, text::LIST), (Role::Button, text::GRAPH)],
        &[
            (Role::ComboBox, text::MACHINE),
            (Role::Button, short),
            (Role::Button, text::GRAMS),
        ],
        &[
            (Role::TextInput, text::SEARCH),
            (Role::ComboBox, text::SHOWN),
            (Role::ComboBox, text::TYPE),
            (Role::ComboBox, text::BRAND),
        ],
        &[
            (Role::Button, text::NEW_MATERIAL),
            (Role::Button, text::COPY),
        ],
    ];
    for (g, controls) in GROUPS.iter().zip(held) {
        let bottom = bar_rect(&h, g.title()).unwrap().bottom();
        in_window(&h, Role::Button, g.title()).click();
        h.run_plan();
        for (role, name) in controls {
            let below = h
                .query_all_by_role_and_label(*role, name)
                .any(|n| n.rect().top() >= bottom - 0.5);
            assert!(below, "{}: {name} is not in its list", g.title());
        }
        h.key_press(egui::Key::Escape);
        h.run_plan();
    }
    // A list stays open while a combo in it is used.
    in_window(&h, Role::Button, "Find").click();
    h.run_plan();
    let combo = h
        .query_all_by_role_and_label(Role::ComboBox, text::BRAND)
        .map(|n| n.rect().center())
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .expect("the one in the list");
    common::click_at(&mut h, combo);
    let choice = h
        .query_all_by_role_and_label(Role::Button, "ORAFOL")
        .last()
        .expect("the brand")
        .rect()
        .center();
    common::click_at(&mut h, choice);
    assert_eq!(st(&h).brand_filter.as_deref(), Some("ORAFOL"));
    let brands = h.query_all_by_role_and_label(Role::ComboBox, text::BRAND);
    assert_eq!(brands.count(), 2, "on the bar and in the list");
}

/// The bar's order of folding: Yours, View, Values for, Find.
#[test]
fn the_materials_bar_folds_yours_first() {
    use flatcraft::ui::collapse::{self, Level};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [1700.0, 900.0], 8, |a| a);
    open(&mut h);
    let level = |h: &AppHarness| collapse::level(&h.ctx, mw::bar::bar_id()).expect("drawn");
    assert_eq!(level(&h), Level::Full);
    let wide = |h: &AppHarness, n: &str| bar_rect(h, n).expect(n).width().round();
    // The field over Type, Shown over Brand.
    let find =
        |h: &AppHarness| [text::SEARCH, text::TYPE, text::SHOWN, text::BRAND].map(|n| wide(h, n));
    assert_eq!(find(&h), [240.0, 240.0, 168.0, 168.0]);
    assert_eq!(wide(&h, text::MACHINE), 184.0);
    // Narrower than any window gets, to see every step.
    let mut seen = std::collections::BTreeSet::new();
    for width in (420..=1000).rev().step_by(10) {
        h.set_size(egui::vec2(width as f32, 900.0));
        h.run_plan();
        let Level::Folded(n) = level(&h) else {
            continue;
        };
        seen.insert(n);
        let big = |name: &str| bar_rect(&h, name).map(|r| r.width() > metrics::BIG_MIN_WIDTH);
        assert_eq!(big(text::COPY).is_some(), n < 2, "{width}: {n}");
        assert_eq!(is_footer(&h, "Yours"), n < 2, "{width}: {n}");
        assert_eq!(big(text::GRAPH), Some(n < 3), "{width}: {n}");
        let machine = bar_rect(&h, text::MACHINE).map(|r| r.width().round());
        let want = [Some(184.0), Some(112.0), None][usize::from(n >= 4) + usize::from(n >= 5)];
        assert_eq!(machine, want, "{width}: {n}");
        let want = if n >= 6 {
            [136.0, 136.0, 112.0, 112.0]
        } else {
            [240.0, 240.0, 168.0, 168.0]
        };
        assert_eq!(find(&h), want, "{width}: {n}");
    }
    assert_eq!(seen.into_iter().collect::<Vec<_>>(), [1, 2, 3, 4, 5, 6]);
}

/// The buttons of Yours: a copy of the picked material, dimmed without a
/// pick and on one that is the person's already.
#[test]
fn the_bar_makes_a_copy_of_the_picked_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [1700.0, 900.0], 8, |a| a);
    open(&mut h);
    quick_cards(&mut h);
    let copy = |h: &AppHarness| {
        let mut all = h.query_all_by_role_and_label(Role::Button, text::COPY);
        let n = all.next().unwrap();
        (n.accesskit_node().is_disabled(), n.rect().center())
    };
    let card = |h: &mut AppHarness, what: &str| {
        let at = copy(h).1;
        h.hover_at(at);
        h.run_plan();
        h.run_plan();
        let found = shows(h, what);
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
        found
    };
    st_mut(&mut h).selected = None;
    h.run_plan();
    assert!(copy(&h).0 && card(&mut h, text::PICK_ONE));
    pick(&mut h, "copy-paper");
    assert!(!copy(&h).0);
    let at = copy(&h).1;
    common::click_at(&mut h, at);
    h.run_plan();
    assert!(titled(&h, text::EDIT_TITLE), "its form");
    press(&mut h, text::FORM_CANCEL);
    assert_ne!(st(&h).selected.as_deref(), Some("copy-paper"), "the copy");
    assert!(copy(&h).0 && card(&mut h, engine_materials::ALREADY_YOURS));
}

/// The rail names the picked material.
#[test]
fn the_rail_names_the_picked_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    st_mut(&mut h).selected = None;
    fold_details(&mut h, true);
    let rail = "Open the material details. No material picked";
    h.get_by_role_and_label(Role::Button, rail);
    let says = |h: &AppHarness, what: &str| common::painted_texts(h).iter().any(|t| t == what);
    assert!(says(&h, "No material picked"));
    pick(&mut h, "vellum");
    let name = detail(&h).material.display_name();
    assert!(says(&h, &name));
    assert_eq!(
        rails::collapse_name(SidePanel::MaterialDetails),
        "Collapse the material details"
    );
}

// ------------------------------------------------- what it works on (0.4.0)

/// Whether a text the window painted reads `what`, whole.
fn says(h: &AppHarness, what: &str) -> bool {
    common::painted_texts(h).iter().any(|t| t == what)
}

fn notices(h: &AppHarness) -> Vec<String> {
    app(h).ui.toasts.iter().map(|t| t.text.clone()).collect()
}

/// Clicks the Undo of the notice; the app bar's is the one above it.
fn undo_in_the_notice(h: &mut AppHarness) {
    let at = h
        .query_all_by_role_and_label(Role::Button, "Undo")
        .map(|n| n.rect().center())
        .max_by(|a, b| a.y.total_cmp(&b.y))
        .unwrap();
    common::click_at(h, at);
    h.run_plan();
}

/// The line at the top names the design, and the step where there are
/// several; its card has all of a line that is cut short.
#[test]
fn the_line_names_the_step_and_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    assert!(
        says(&h, "Puts materials on: Untitled 1"),
        "one step, untitled"
    );
    // It stands above the list, one row high.
    let line = h.get_by_label("Puts materials on: Untitled 1").rect();
    let heads = in_window(&h, Role::Button, text::COL_BRAND).rect();
    assert!(line.bottom() <= heads.top(), "{line:?} {heads:?}");

    // Several steps: the name of the active one, as Prepare shows it.
    let on = |what: &str| format!("Puts materials on: {what}");
    let ids = |s: &SharedSession| -> Vec<u32> {
        let g = s.lock().unwrap();
        g.doc().document.job.steps.iter().map(|x| x.id.0).collect()
    };
    run_cmd(&s, "steps.add", json!({}));
    let [first, second] = ids(&s)[..] else {
        panic!("two steps")
    };
    show_step(&s, second);
    h.run_plan();
    assert!(says(&h, &on("Step 2 of Untitled 1")));
    // Moved to the front it keeps its name.
    run_cmd(&s, "steps.move", json!({ "id": second, "index": 0 }));
    h.run_plan();
    assert!(says(&h, &on("Step 2 of Untitled 1")), "moved");
    // Renamed.
    run_cmd(&s, "steps.set", json!({ "id": second, "name": "Kiss cut" }));
    h.run_plan();
    assert!(says(&h, &on("Kiss cut of Untitled 1")), "renamed");
    // Two of one name: the place in the job tells them apart.
    run_cmd(&s, "steps.add", json!({}));
    let new = ids(&s).into_iter().find(|id| ![first, second].contains(id));
    let third = new.expect("a third step");
    run_cmd(&s, "steps.move", json!({ "id": third, "index": 2 }));
    run_cmd(&s, "steps.set", json!({ "id": third, "name": "Kiss cut" }));
    show_step(&s, second);
    h.run_plan();
    assert!(
        says(&h, &on("Kiss cut (1 of 3) of Untitled 1")),
        "the first"
    );
    show_step(&s, third);
    h.run_plan();
    assert!(says(&h, &on("Kiss cut (3 of 3) of Untitled 1")), "the last");
    // The notice says it the same way.
    pick(&mut h, "vellum");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    let said = "Vellum is on Kiss cut (3 of 3) of Untitled 1 now. Locked and loaded.";
    assert_eq!(notices(&h), [said]);
    app_mut(&mut h).ui.toasts.clear();
    // Deleted: one of the name is left, then one step.
    run_cmd(&s, "steps.remove", json!({ "id": third }));
    show_step(&s, second);
    h.run_plan();
    assert!(
        says(&h, &on("Kiss cut of Untitled 1")),
        "one of the name left"
    );
    run_cmd(&s, "steps.remove", json!({ "id": first }));
    h.run_plan();
    assert!(says(&h, &on("Untitled 1")), "one step left");

    // A saved design has its file's name; a long one is cut, and whole in
    // the card.
    let long = "Felt coasters for the long table in the garden house ".repeat(4);
    common::cards::long_name(&h.ctx, long.trim());
    let path = dir.path().join(format!("{}.flatcraft", long.trim()));
    run_cmd(&s, "project.save", json!({ "path": path }));
    for view in [mw::View::List, mw::View::Graph] {
        st_mut(&mut h).view = view;
        h.set_size(egui::vec2(900.0, 900.0));
        h.run_plan();
        let whole = on(long.trim());
        let cut_short = common::painted(&h).iter().any(|shape| match shape {
            egui::Shape::Text(t) => t.galley.text() == whole && t.galley.elided,
            _ => false,
        });
        assert!(cut_short, "{view:?}: ends in \"...\"");
        let line = h.get_by_label(&whole).rect();
        let room = st(&h).rect.unwrap();
        assert!(room.contains_rect(line), "{line:?} in {room:?}");
        quick_cards(&mut h);
        h.hover_at(line.center());
        h.run_plan();
        h.run_plan();
        assert!(shows(&h, text::TARGET_HINT), "its card");
        assert_eq!(
            text::TARGET_HINT,
            "The step a material goes on when you press Use this material.\nTo pick another one, go to Prepare or Layout, or click the tab of another design."
        );
        assert_eq!(
            h.query_all_by_label(&whole).count(),
            2,
            "the line and the card"
        );
        h.hover_at(egui::pos2(1.0, 1.0));
        h.run_plan();
    }

    // From Home there is no step.
    go(&mut h, Workspace::Home);
    open(&mut h);
    assert!(says(
        &h,
        "Just looking around. Open a project to put a material on it."
    ));
    assert!(
        !common::painted_texts(&h)
            .iter()
            .any(|t| t.starts_with("Puts materials on"))
    );
}

/// An agent shows another step: the line names it in the next frame, and a
/// click then writes to that one.
#[test]
fn the_line_and_the_click_agree_after_an_agents_change() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let (_, second) = two_steps(&s);
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "vellum");
    let button = in_window(&h, Role::Button, text::USE_IN_JOB)
        .rect()
        .center();
    h.hover_at(button);
    h.run_plan();
    assert!(says(&h, "Puts materials on: Step 1 of Untitled 1"));
    show_step(&s, second);
    h.step();
    assert!(says(&h, "Puts materials on: Step 2 of Untitled 1"));
    mouse(&mut h, button, true);
    mouse(&mut h, button, false);
    let of = |id: &str| (id.to_string(), None);
    assert_eq!(steps(&s, 0), [of("copy-paper"), of("vellum")]);
    assert_eq!(
        notices(&h),
        ["Vellum is on Step 2 of Untitled 1 now. Locked and loaded."]
    );
}

/// "Use this material" leaves the person in Materials: the notice names
/// the step and has the Undo, as long as nothing else changed.
#[test]
fn use_this_material_stays_and_can_be_undone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "vellum");
    let before = undo_len(&s);
    assert_eq!(text::USE_IN_JOB, "Use this material");
    press(&mut h, text::USE_IN_JOB);
    assert!(is_open(&h), "still in Materials");
    assert_eq!(job_material(&s), "vellum");
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    assert_eq!(
        notices(&h),
        ["Vellum is on Untitled 1 now. Locked and loaded."]
    );
    let action = app(&h).ui.toasts[0].action.clone().expect("an Undo");
    assert_eq!(action.card(), flatcraft::ui::toasts::UNDO_USED_CARD);
    undo_in_the_notice(&mut h);
    assert_eq!(job_material(&s), "copy-paper", "the one before");
    assert_eq!(undo_len(&s), before);
    assert!(is_open(&h));

    // It goes once something else changed.
    app_mut(&mut h).ui.toasts.clear();
    press(&mut h, text::USE_IN_JOB);
    assert!(app(&h).ui.toasts[0].action.is_some());
    import_square(&s);
    h.run_plan();
    assert!(
        app(&h).ui.toasts[0].action.is_none(),
        "nothing to take back"
    );

    // Enter on the material the step has already: nothing changes, and no
    // Undo offers to take back something else.
    app_mut(&mut h).ui.toasts.clear();
    let steps = undo_len(&s);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(undo_len(&s), steps);
    assert_eq!(notices(&h), [text::USE_IN_JOB_ALREADY]);
    assert!(app(&h).ui.toasts[0].action.is_none());
}

/// Values set by hand that go with the old material are named by the one
/// notice there is, and its Undo brings all of it back.
#[test]
fn using_a_material_over_values_set_by_hand_says_so_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    run_cmd(&s, "job.set_overrides", json!({ "force": 20 }));
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "vellum");
    press(&mut h, text::USE_IN_JOB);
    assert_eq!(steps(&s, 0), [("vellum".to_string(), None)]);
    let said = flatcraft::ui::materials::material_toast(&["force"], "Vellum");
    assert_eq!(notices(&h), [said], "one notice");
    undo_in_the_notice(&mut h);
    assert_eq!(steps(&s, 0), [("copy-paper".to_string(), Some(20))]);
}

/// The button beside the line leads back to Prepare, Layout or Home, also
/// when the person looked at Jobs in between.
#[test]
fn back_leads_where_the_person_came_from() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    quick_cards(&mut h);
    let design = "Goes back to your design. What you changed here stays.";
    let home = "Goes back to Home. What you changed here stays.";
    for (from, name, card) in [
        (Workspace::Prepare, "Back to Prepare", design),
        (Workspace::Layout, "Back to Layout", design),
        (Workspace::Home, "Back to Home", home),
    ] {
        for through_jobs in [false, true] {
            go(&mut h, from);
            if through_jobs {
                go(&mut h, Workspace::Jobs);
            }
            open(&mut h);
            assert!(card_says(&mut h, Role::Button, name, card), "{name}");
            press(&mut h, name);
            assert_eq!(app(&h).ui.workspace, from, "{name}, {through_jobs}");
        }
    }
}

/// A ladder in the design leads to where it can be seen: back.
#[test]
fn a_ladder_leads_back_to_the_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    for (n, place) in [Workspace::Prepare, Workspace::Layout]
        .into_iter()
        .enumerate()
    {
        go(&mut h, place);
        open(&mut h);
        pick(&mut h, "vellum");
        press(&mut h, text::LADDER);
        assert_eq!(steps(&s, 0).len(), n + 2, "the ladder's step");
        assert_eq!(s.lock().unwrap().docs.len(), 1, "in the design");
        assert_eq!(app(&h).ui.workspace, place);
    }
}

/// A plotter with one force only takes no ladder: the reason shows, and the
/// person stays where they were.
#[test]
fn a_refused_ladder_stays_in_materials() {
    let dir = tempfile::tempdir().unwrap();
    let plotters = dir.path().join("profiles/plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("one.toml"),
        "id = \"one\"\nname = \"One force\"\ninherits = \"file-output-gpgl-cameo2\"\nforce_range = [5, 5]\n",
    )
    .unwrap();
    let s = session(&dir);
    import_square(&s);
    run_cmd(&s, "job.set_plotter", json!({ "id": "one" }));
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "vellum");
    app_mut(&mut h).ui.toasts.clear();
    assert!(!disabled_button(&h, text::LADDER));
    press(&mut h, text::LADDER);
    assert!(is_open(&h), "still in Materials");
    assert_eq!(steps(&s, 0).len(), 1);
    assert_eq!(notices(&h).len(), 1, "why: {:?}", notices(&h));
}

// ------------------------------------------------- what a click counts for

/// What a click in Materials can change: the steps, how many designs there
/// are and how many records (a setting is one).
type State = (Vec<(String, Option<u8>)>, usize, usize);

fn state(s: &SharedSession) -> State {
    let steps = steps(s, 0);
    let g = s.lock().unwrap();
    (steps, g.docs.len(), g.cut_log().records().len())
}

/// Presses the button `name`, with `meanwhile` just before the press or, with
/// `down`, while the mouse button is down. Returns what stood after
/// `meanwhile` and what stands after the click.
fn click_with(
    h: &mut AppHarness,
    s: &SharedSession,
    name: &str,
    down: bool,
    meanwhile: impl Fn(),
) -> (State, State) {
    in_window(h, Role::Button, name).scroll_to_me();
    h.run_plan();
    let n = in_window(h, Role::Button, name);
    assert!(!n.accesskit_node().is_disabled(), "{name} can be pressed");
    let at = n.rect().center();
    h.hover_at(at);
    h.run_plan();
    if !down {
        meanwhile();
    }
    mouse(h, at, true);
    if down {
        meanwhile();
        h.step();
    }
    let before = state(s);
    mouse(h, at, false);
    (before, state(s))
}

/// Every button that reads or writes the job counts for the job the person
/// saw: a force an agent sets just before the press, or while the button is
/// down, never becomes the person's own setting, and nothing else is
/// written. The next click counts.
#[test]
fn a_value_an_agent_set_meanwhile_is_never_taken() {
    for (name, material) in [
        (text::SAVE_SETTING, "copy-paper"),
        (text::HIGHER, "copy-paper"),
        (text::USE_THIS, "copy-paper"),
        (text::USE_IN_JOB, "vellum"),
        (text::LADDER, "copy-paper"),
        (text::NARROW, "copy-paper"),
    ] {
        for down in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            import_square(&s);
            set_material(&s, "copy-paper");
            rated_wide_ladder(&s);
            // The ladder's own steps go: the design has one again.
            while steps(&s, 0).len() > 1 {
                let last = s
                    .lock()
                    .unwrap()
                    .doc()
                    .document
                    .job
                    .steps
                    .last()
                    .unwrap()
                    .id
                    .0;
                run_cmd(
                    &s,
                    "steps.remove",
                    json!({ "id": last, "objects": "delete" }),
                );
            }
            run_cmd(&s, "job.set_overrides", json!({ "force": 20 }));
            let mut h = tall(&dir, &s);
            go(&mut h, Workspace::Prepare);
            open(&mut h);
            pick(&mut h, material);
            let agent = || {
                run_cmd(&s, "job.set_overrides", json!({ "force": 30 }));
            };
            let (before, after) = click_with(&mut h, &s, name, down, agent);
            assert_eq!(after, before, "{name}, down: {down}");
            h.run_plan();
            let (before, after) = click_with(&mut h, &s, name, down, || ());
            assert_ne!(after, before, "{name}: the next click counts");
        }
    }
}

/// The machine of the job counts too: with another one the numbers mean
/// something else. Also for a person who came from Home.
#[test]
fn a_machine_an_agent_picked_meanwhile_is_never_taken() {
    for from in [Workspace::Prepare, Workspace::Home] {
        let dir = tempfile::tempdir().unwrap();
        // The same model as File Output's, so every value stays: only the
        // machine changes.
        let plotters = dir.path().join("profiles/plotters");
        std::fs::create_dir_all(&plotters).unwrap();
        std::fs::write(
            plotters.join("desk.toml"),
            "id = \"desk\"\nname = \"Desk\"\ninherits = \"silhouette-cameo-2\"\n",
        )
        .unwrap();
        let s = session(&dir);
        import_square(&s);
        set_material(&s, "copy-paper");
        add_named_machine(&s, "desk", "Desk Cameo");
        let mut h = tall(&dir, &s);
        go(&mut h, from);
        open(&mut h);
        pick(&mut h, "vellum");
        let agent = || {
            run_cmd(&s, "job.set_plotter", json!({ "id": "desk" }));
        };
        let name = if from == Workspace::Home {
            text::LADDER
        } else {
            text::USE_IN_JOB
        };
        let (before, after) = click_with(&mut h, &s, name, false, agent);
        assert_eq!(after, before, "from {from:?}");
    }
}

/// The numbers on the buttons count: a result that lands before the press
/// moves the suggestion, and the click that was meant for the old number
/// sets nothing.
#[test]
fn a_suggestion_that_moved_meanwhile_is_never_taken() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let higher = |h: &AppHarness| {
        let d = detail(h);
        lower_standard_higher(d.pools[0].1.as_ref().unwrap(), [1, 33])[2]
    };
    let old = higher(&h);
    let lands = || {
        for force in [20, 22, 24] {
            add_paper(&s, force, Through::Yes);
            add_paper(&s, force - 6, Through::No);
        }
    };
    let (before, after) = click_with(&mut h, &s, text::HIGHER, false, lands);
    assert_ne!(higher(&h), old, "it moved");
    assert_eq!(after, before);
}

/// Leaving the notes field with the click on a button is no change of what
/// the button reads: the notes are saved, and the click counts.
#[test]
fn a_click_out_of_the_notes_counts() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let at = in_window(&h, Role::Button, text::SAVE_SETTING)
        .rect()
        .center();
    type_notes(&mut h, "Curls.");
    let records = state(&s).2;
    h.hover_at(at);
    h.run_plan();
    mouse(&mut h, at, true);
    mouse(&mut h, at, false);
    h.run_plan();
    assert_eq!(stored_notes(&s, "copy-paper").as_deref(), Some("Curls."));
    assert_eq!(state(&s).2, records + 1, "the setting");
}

// ------------------------------------------------- notes that cannot be written

/// Puts a file where the folder of the own materials goes, so nothing there
/// can be written; dropped, all is as it was.
struct Blocked {
    own: std::path::PathBuf,
    away: std::path::PathBuf,
    had: bool,
}

impl Blocked {
    fn new(dir: &tempfile::TempDir) -> Self {
        let own = dir.path().join("materials");
        let away = dir.path().join("materials-away");
        let had = own.exists();
        if had {
            std::fs::rename(&own, &away).unwrap();
        }
        std::fs::write(&own, "in the way").unwrap();
        Self { own, away, had }
    }
}

impl Drop for Blocked {
    fn drop(&mut self) {
        std::fs::remove_file(&self.own).unwrap();
        if self.had {
            std::fs::rename(&self.away, &self.own).unwrap();
        }
    }
}

/// Puts folders where the file of the own product `id` and the notes go, so
/// neither can be deleted or written on any system; dropped, all is as it was.
/// (Windows takes a file under [`Blocked`] for one that is not there.)
struct Stuck(Vec<(std::path::PathBuf, Option<Vec<u8>>)>);

impl Stuck {
    fn new(dir: &tempfile::TempDir, id: &str) -> Self {
        let own = dir.path().join("materials/own");
        let files = [
            own.join("products").join(format!("{id}.toml")),
            own.join("notes.toml"),
        ];
        let stuck = files.map(|file| {
            let had = std::fs::read(&file).ok();
            if had.is_some() {
                std::fs::remove_file(&file).unwrap();
            }
            std::fs::create_dir_all(file.join("in the way")).unwrap();
            (file, had)
        });
        assert!(stuck[0].1.is_some(), "the product has a file");
        Self(stuck.into())
    }
}

impl Drop for Stuck {
    fn drop(&mut self) {
        for (file, had) in &self.0 {
            std::fs::remove_dir_all(file).unwrap();
            if let Some(bytes) = had {
                std::fs::write(file, bytes).unwrap();
            }
        }
    }
}

/// The person closes the window; returns whether it stays.
fn close_the_window(h: &mut AppHarness) -> bool {
    let got = common::capture(h, |h| {
        let id = egui::ViewportId::ROOT;
        let viewport = h.input_mut().viewports.entry(id).or_default();
        viewport.events.push(egui::ViewportEvent::Close);
        h.step();
        let viewport = h.input_mut().viewports.entry(id).or_default();
        viewport.events.clear();
        h.run_plan();
    });
    got.viewport.contains(&egui::ViewportCommand::CancelClose)
}

/// Notes that cannot be saved hold the window once, with the reason; the
/// second close goes through. Notes that can be saved hold nothing.
#[test]
fn notes_that_cannot_be_saved_hold_the_window_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    type_notes(&mut h, "Curls.");
    let blocked = Blocked::new(&dir);
    assert!(close_the_window(&mut h), "the first close");
    assert_eq!(notices(&h).len(), 1, "why: {:?}", notices(&h));
    let field = in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD);
    assert_eq!(field.value().as_deref(), Some("Curls."), "still there");
    assert!(!close_the_window(&mut h), "the second close");
    assert_eq!(notices(&h).len(), 1, "said once: {:?}", notices(&h));
    drop(blocked);
    assert!(!close_the_window(&mut h));
    assert_eq!(stored_notes(&s, "copy-paper").as_deref(), Some("Curls."));
    // Another time it holds again.
    type_notes(&mut h, " Use a new blade.");
    let _blocked = Blocked::new(&dir);
    assert!(close_the_window(&mut h), "another time");
}

/// The system may end FlatCraft without asking the window: the notes are
/// saved all the same.
#[test]
fn the_notes_are_saved_on_exit() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    type_notes(&mut h, "Curls.");
    eframe::App::on_exit(app_mut(&mut h), None);
    assert_eq!(stored_notes(&s, "copy-paper").as_deref(), Some("Curls."));
}

/// Notes go with a material that was deleted, and stay when it could not be.
#[test]
fn notes_go_only_with_a_material_that_is_gone() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let own = own_vinyl(&s, "My vinyl", "");
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, &own);
    type_notes(&mut h, "Curls.");
    let blocked = Stuck::new(&dir, &own);
    press(&mut h, text::DELETE);
    in_window(&h, Role::Button, text::DELETE_CONFIRM).click();
    h.run_plan();
    assert!(st(&h).form_open(), "refused");
    in_window(&h, Role::Button, text::KEEP).click();
    h.run_plan();
    let field = in_window(&h, Role::MultilineTextInput, text::NOTES_FIELD);
    assert_eq!(field.value().as_deref(), Some("Curls."), "kept");
    drop(blocked);
    app_mut(&mut h).ui.toasts.clear();
    press(&mut h, text::DELETE);
    // Typed and refused before, saved with the click that left the field or
    // not: they are gone with the material.
    in_window(&h, Role::Button, text::DELETE_CONFIRM).click();
    h.run_plan();
    assert!(!st(&h).form_open());
    go(&mut h, Workspace::Jobs);
    assert_eq!(stored_notes(&s, &own), None);
    assert_eq!(notices(&h), Vec::<String>::new(), "no word about them");
}

// ------------------------------------------------- which design is meant

/// "+" after Home opens a design the person means, as a click on a tab does;
/// a tab that is not there any more says nothing about a design.
#[test]
fn only_a_design_that_opened_is_picked() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Home);
    open(&mut h);
    let ctx = h.ctx.clone();
    app_mut(&mut h).apply(&ctx, vec![Action::Switch(987_654)]);
    h.run_plan();
    assert_eq!(app(&h).ui.place, Workspace::Home, "no such design");
    app_mut(&mut h).apply(&ctx, vec![Action::NewDocument]);
    h.run_plan();
    assert!(is_open(&h));
    assert_eq!(app(&h).ui.place, Workspace::Layout, "a new design");
    pick(&mut h, "vellum");
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(steps(&s, 1), [("vellum".to_string(), None)]);
}

/// The preset of the design's plotter is gone: nothing can go on the step.
/// The line still names the design, and what is dimmed says that a machine
/// is missing, not a project.
#[test]
fn a_design_without_its_plotter_asks_for_a_machine() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    s.lock().unwrap().doc_mut().document.job.plotter_id = "gone".into();
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "vellum");
    quick_cards(&mut h);
    assert!(says(&h, "Puts materials on: Untitled 1"));
    // No machine, no numbers: the details say why, and not that nothing is
    // picked.
    let missing = "The plotter preset of this design is missing. Pick a machine in the toolbar to see the numbers.";
    h.get_by_label(missing);
    assert!(h.query_by_label(text::PICK_ONE).is_none());
    st_mut(&mut h).machine = Some(file_output(&s));
    h.run_plan();
    let why = flatcraft::ui::cut::NO_PLOTTER;
    for name in [
        text::USE_IN_JOB,
        text::SAVE_SETTING,
        text::LADDER,
        text::NARROW,
    ] {
        assert!(disabled_button(&h, name), "{name}");
        assert!(card_says(&mut h, Role::Button, name, why), "{name}");
    }
    let row = "Vellum, any brand";
    let hint = "Pick a machine first, in the Prepare bar: then a double-click or Enter";
    assert!(card_says(&mut h, Role::ListItem, row, hint));
    let before = state(&s);
    h.key_press(egui::Key::Enter);
    h.run_plan();
    assert_eq!(state(&s), before);
}

/// A dialog over Materials has the keys: the arrows move no pick behind it.
#[test]
fn a_dialog_keeps_the_keys_from_the_list() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    app_mut(&mut h).ui.about.open = true;
    h.run_plan();
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_eq!(st(&h).selected.as_deref(), Some("copy-paper"));
    app_mut(&mut h).ui.about.open = false;
    h.run_plan();
    h.key_press(egui::Key::ArrowDown);
    h.run_plan();
    assert_ne!(st(&h).selected.as_deref(), Some("copy-paper"));
}

/// A new material shows in the filters and in the line at the foot.
#[test]
fn the_filters_follow_new_data() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open(&mut h);
    h.get_by_label("14 types \u{b7} 6 products \u{b7} 0 reports \u{b7} 0 of your cuts");
    own_vinyl(&s, "Night sky", "Moonfoil");
    h.run_plan();
    h.get_by_label("14 types \u{b7} 7 products \u{b7} 0 reports \u{b7} 0 of your cuts");
    in_window(&h, Role::ComboBox, text::BRAND).click();
    h.run_plan();
    // The cell of the row reads the same; the choice is a button.
    in_window(&h, Role::Button, "Moonfoil").click();
    h.run_plan();
    assert_eq!(st(&h).brand_filter.as_deref(), Some("Moonfoil"));
}

/// The bar measures itself again when the name of the units changes: after a
/// machine with a longer one it unfolds again at the same width.
#[test]
fn the_materials_bar_unfolds_after_a_longer_name() {
    use flatcraft::ui::collapse::{self, Level};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let short = file_output(&s);
    let long = export_machine(&s, "cricut-design-space-svg");
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    open(&mut h);
    let level = |h: &AppHarness| collapse::level(&h.ctx, mw::bar::bar_id()).expect("drawn");
    let to = |h: &mut AppHarness, m: &MachineId| {
        st_mut(h).machine = Some(m.clone());
        h.run_plan();
        level(h)
    };
    // The width at which only the short name fits.
    let found = (880..1300).rev().step_by(5).any(|w| {
        h.set_size(egui::vec2(w as f32, 900.0));
        h.run_plan();
        let full = to(&mut h, &short) == Level::Full;
        full && to(&mut h, &long) != Level::Full
    });
    assert!(found, "a width where the longer name folds the bar");
    assert_eq!(to(&mut h, &short), Level::Full, "it unfolds again");
}

// ------------------------------------------------- a cut, by its id (0.4.0)

const CHANGED: &str = "Something changed just now, so nothing was done. Look again, then click.";

/// The cuts of copy paper as they stand: own or a report, force and whether
/// it is left out.
fn cuts(s: &SharedSession) -> std::collections::BTreeSet<(bool, u8, bool)> {
    let m = file_output(s);
    let g = s.lock().unwrap();
    let d = engine_materials::detail(&g, "copy-paper", Some(&m)).unwrap();
    d.cuts
        .iter()
        .map(|c| (c.own, c.raw.force, c.hidden))
        .collect()
}

/// The record of the added result with `force`.
fn record(s: &SharedSession, force: u8) -> String {
    let g = s.lock().unwrap();
    let log = g.cut_log();
    let mut all = log.records().iter();
    let r = all.find(|r| r.record.cut[0].force == force);
    r.expect("the result").local.id.clone()
}

/// The whole name of the button `label` of the cut with `force`; a report's
/// when `own` is off.
fn cut_button(h: &AppHarness, label: &str, force: u8, own: bool) -> String {
    let who = if own { "Your" } else { "Report" };
    h.query_all_by_role(Role::Button)
        .filter_map(|n| n.accesskit_node().label())
        .find(|l| {
            l.starts_with(&format!("{label}: {who}")) && l.ends_with(&format!("force {force}."))
        })
        .unwrap_or_else(|| panic!("no {label} at force {force}"))
}

/// Copy paper with three reports and the added results 11 to 14, 11 and 12
/// left out, and Materials on it with every cut in view.
fn paper_with_cuts(dir: &tempfile::TempDir) -> (SharedSession, AppHarness) {
    let s = session(dir);
    common::materials::with_reports(&s);
    import_square(&s);
    set_material(&s, "copy-paper");
    for force in [11, 12, 13, 14] {
        add_paper(&s, force, Through::Yes);
    }
    for force in [11, 12] {
        let record_id = record(&s, force);
        let point = HiddenPoint::Own { record_id, cut: 0 };
        s.lock().unwrap().set_hidden(point, true).unwrap();
    }
    let mut h = harness_sized(dir, s.clone(), [1400.0, 2000.0], 8, |a| a);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let d = detail(&h);
    unfold(&mut h, &text::cuts_title(d.cuts.len()));
    unfold(&mut h, &text::hidden(d.hidden));
    (s, h)
}

/// The buttons of a cut act on the cut that showed at the press, by its id:
/// a result that comes or goes above it moves another one under the
/// pointer, and that one is never touched. When the cut itself is gone,
/// nothing is done and a notice says so.
#[test]
fn a_cuts_button_acts_on_the_cut_the_person_saw() {
    // The button, whose cut, its force, and what becomes of it.
    type Case = (&'static str, bool, u8, Option<bool>);
    let cases: [Case; 4] = [
        (text::DELETE_RESULT, true, 14, None),
        (text::LEAVE_OUT, true, 14, Some(true)),
        (text::PUT_BACK, true, 12, Some(false)),
        (text::HIDE_POINT, false, 12, Some(true)),
    ];
    for (label, own, force, then) in cases {
        for down in [false, true] {
            for comes in [true, false] {
                let dir = tempfile::tempdir().unwrap();
                let (s, mut h) = paper_with_cuts(&dir);
                let name = cut_button(&h, label, force, own);
                let was = cuts(&s);
                let what = format!("{label}, down: {down}, comes: {comes}");
                click_with(&mut h, &s, &name, down, || {
                    if comes {
                        add_paper(&s, 20, Through::Yes);
                    } else {
                        let id = record(&s, 13);
                        s.lock().unwrap().remove_result(&id).unwrap();
                    }
                });
                let mut want = was.clone();
                if comes {
                    want.insert((true, 20, false));
                } else {
                    want.remove(&(true, 13, false));
                }
                let hidden = label == text::PUT_BACK;
                assert!(want.remove(&(own, force, hidden)), "{what}");
                want.extend(then.map(|hidden| (own, force, hidden)));
                assert_eq!(cuts(&s), want, "{what}");
                assert_eq!(notices(&h), Vec::<String>::new(), "{what}");
            }
        }
    }
    // The cut itself went.
    for (label, force) in [
        (text::DELETE_RESULT, 13),
        (text::LEAVE_OUT, 13),
        (text::PUT_BACK, 11),
    ] {
        for down in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let (s, mut h) = paper_with_cuts(&dir);
            let name = cut_button(&h, label, force, true);
            let mut want = cuts(&s);
            want.retain(|c| !(c.0 && c.1 == force));
            click_with(&mut h, &s, &name, down, || {
                let id = record(&s, force);
                s.lock().unwrap().remove_result(&id).unwrap();
            });
            assert_eq!(cuts(&s), want, "{label}, down: {down}: the others stay");
            assert_eq!(notices(&h), [CHANGED], "{label}, down: {down}");
        }
    }
}

/// "Save as my setting" on a ladder square saves that square, also when
/// another result came above it.
#[test]
fn a_ladder_squares_setting_is_of_the_square_the_person_saw() {
    for down in [false, true] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        set_material(&s, "copy-paper");
        rated_wide_ladder(&s);
        let mut h = harness_sized(&dir, s.clone(), [1400.0, 2000.0], 8, |a| a);
        go(&mut h, Workspace::Prepare);
        open(&mut h);
        pick(&mut h, "copy-paper");
        let n = detail(&h).cuts.len();
        unfold(&mut h, &text::cuts_title(n));
        let name = cut_button(&h, text::SAVE_SETTING, 9, true);
        click_with(&mut h, &s, &name, down, || add_paper(&s, 20, Through::Yes));
        h.run_plan();
        let SettingState::Active(set) = detail(&h).setting else {
            panic!("a setting, down: {down}")
        };
        assert_eq!(set.force, 9, "down: {down}");
    }
}

/// Two copies are linked to one product and one is unlinked elsewhere: the
/// click ends the link the person saw, never the other.
#[test]
fn unlink_acts_on_the_copy_the_person_saw() {
    for down in [false, true] {
        for gone in [false, true] {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let shipped = "orafol-oracal-651-eu";
            let own: Vec<String> = ["A copy", "B copy", "C copy"]
                .map(|n| own_vinyl(&s, n, "ORAFOL"))
                .into();
            for id in &own {
                s.lock().unwrap().link(id, shipped).unwrap();
            }
            let mut h = tall(&dir, &s);
            open(&mut h);
            pick(&mut h, shipped);
            // The pressed one, or the one above it, goes.
            let other = if gone { &own[1] } else { &own[0] };
            let name = text::unlink_name("B copy");
            click_with(&mut h, &s, &name, down, || {
                s.lock().unwrap().unlink(other).unwrap();
            });
            let g = s.lock().unwrap();
            let left: Vec<&String> = g.materials.data.own.links.keys().collect();
            let want = if gone {
                vec![&own[0], &own[2]]
            } else {
                vec![&own[2]]
            };
            assert_eq!(left, want, "down: {down}, gone: {gone}");
            drop(g);
            let said = if gone {
                vec![CHANGED.to_string()]
            } else {
                vec![]
            };
            assert_eq!(notices(&h), said, "down: {down}, gone: {gone}");
        }
    }
}

/// A click that does not count says so, in one notice however often.
#[test]
fn a_click_that_does_not_count_says_so_once() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    let mut h = tall(&dir, &s);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let force = |f: u8| run_cmd(&s, "job.set_overrides", json!({ "force": f }));
    force(10);
    h.run_plan();
    for (f, down) in [(20, false), (30, true)] {
        click_with(&mut h, &s, text::SAVE_SETTING, down, || {
            force(f);
        });
        assert_eq!(notices(&h), [CHANGED], "force {f}");
    }
    // The button went dim under the pointer: it says so, too.
    app_mut(&mut h).ui.toasts.clear();
    click_with(&mut h, &s, text::SAVE_SETTING, true, || {
        set_material(&s, "vellum")
    });
    assert_eq!(notices(&h), [CHANGED], "dimmed meanwhile");
    // A click that counts says only its own.
    app_mut(&mut h).ui.toasts.clear();
    set_material(&s, "copy-paper");
    h.run_plan();
    press(&mut h, text::SAVE_SETTING);
    assert_ne!(notices(&h), [CHANGED]);
}

/// Without details the panel says the true reason: the material is not on
/// this computer, or a plotter preset is missing.
#[test]
fn missing_details_say_the_true_reason() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    quick_cards(&mut h);
    let ctx = h.ctx.clone();
    let select = Some("own-from-elsewhere".to_string());
    app_mut(&mut h).apply(&ctx, vec![Action::OpenMaterials { select }]);
    h.run_plan();
    let unknown = "This material is not on this computer. Pick another one in the list.";
    h.get_by_label(unknown);
    assert!(card_says(&mut h, Role::Button, text::COPY, unknown));
    fold_details(&mut h, true);
    let rail = "Open the material details. Unknown material";
    h.get_by_role_and_label(Role::Button, rail);
    fold_details(&mut h, false);
    // A machine whose preset is gone is no design without one.
    let gone = add_named_machine(&s, "gone", "Old Cameo");
    st_mut(&mut h).machine = Some(gone);
    pick(&mut h, "vellum");
    h.get_by_label("The plotter preset of this machine is missing. Pick another machine in the toolbar to see the numbers.");
}

/// A quit from the system asks first while notes wait that could not be
/// written; once the person read why, it goes through.
#[test]
fn a_system_quit_waits_for_notes_that_cannot_be_saved() {
    use flatcraft::os_quit::{OsQuit, Reply};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let q: &'static OsQuit = Box::leak(Box::new(OsQuit::new()));
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a.with_os_quit(q));
    open(&mut h);
    pick(&mut h, "copy-paper");
    h.run_plan();
    assert_eq!(q.decide(), Reply::Now);
    type_notes(&mut h, "Curls.");
    let blocked = Blocked::new(&dir);
    pick(&mut h, "vellum");
    h.run_plan();
    assert_eq!(q.decide(), Reply::Cancel, "they wait");
    // It asks the window, which stays with the reason; then it may end.
    app_mut(&mut h).ui.toasts.clear();
    h.run_plan();
    assert!(close_the_window(&mut h), "held once");
    h.run_plan();
    assert_eq!(q.decide(), Reply::Now, "the reason was read");
    drop(blocked);
}

/// Notes that are still being typed when the system quits are written
/// first; only when that fails does the window ask.
#[test]
fn a_system_quit_writes_typed_notes_first() {
    use flatcraft::os_quit::{OsQuit, Reply};
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let q: &'static OsQuit = Box::leak(Box::new(OsQuit::new()));
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 1200.0], 8, |a| a.with_os_quit(q));
    open(&mut h);
    pick(&mut h, "copy-paper");
    h.run_plan();
    type_notes(&mut h, "Curls.");
    let blocked = Blocked::new(&dir);
    assert_eq!(q.decide(), Reply::Cancel, "they cannot be written");
    assert!(close_the_window(&mut h), "the window stays");
    h.run_plan();
    assert_eq!(app(&h).ui.toasts.len(), 1, "and says why");
    drop(blocked);
    // The person goes on typing: that is written, and the system may quit.
    type_notes(&mut h, "Slowly.");
    assert_eq!(q.decide(), Reply::Now);
    let stored = stored_notes(&s, "copy-paper").unwrap_or_default();
    assert!(
        stored.contains("Slowly.") && stored.contains("Curls."),
        "{stored}"
    );
}

/// Two clicks at `at` as fast as a hand can: with `one_frame` all of them in
/// one frame, else a click in each of two frames.
fn very_fast_double_click(h: &mut AppHarness, at: egui::Pos2, one_frame: bool) {
    h.hover_at(at);
    h.run_plan();
    for _ in 0..12 {
        h.step();
    }
    for click in 0..2 {
        for pressed in [true, false] {
            h.input_mut().events.push(egui::Event::PointerButton {
                pos: at,
                button: egui::PointerButton::Primary,
                pressed,
                modifiers: egui::Modifiers::NONE,
            });
        }
        if click == 1 || !one_frame {
            h.step();
        }
    }
    h.run_plan();
}

/// A double-click deletes one result, or leaves out one cut: the row that
/// moves up under the pointer is not touched. It says nothing, since the
/// first click counted.
#[test]
fn a_double_click_acts_on_one_cut() {
    for (label, then) in [(text::DELETE_RESULT, None), (text::LEAVE_OUT, Some(true))] {
        for speed in ["slow", "two frames", "one frame"] {
            let dir = tempfile::tempdir().unwrap();
            let (s, mut h) = paper_with_cuts(&dir);
            let ctx = h.ctx.clone();
            ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
            let mut want = cuts(&s);
            want.remove(&(true, 13, false));
            want.extend(then.map(|hidden| (true, 13, hidden)));
            let name = cut_button(&h, label, 13, true);
            let at = in_window(&h, Role::Button, &name).rect().center();
            if speed == "slow" {
                for _ in 0..12 {
                    h.step();
                }
                common::double_click_at(&mut h, at);
                h.run_plan();
            } else {
                very_fast_double_click(&mut h, at, speed == "one frame");
            }
            assert_eq!(cuts(&s), want, "{label}, {speed}");
            assert_eq!(notices(&h), Vec::<String>::new(), "{label}, {speed}");
        }
    }
}

/// "Use this" gives way to "In use" and Lower moves up under the pointer: a
/// double-click still sets what Use this says.
#[test]
fn a_double_click_on_use_this_sets_no_other_force() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    set_material(&s, "copy-paper");
    run_cmd(&s, "job.set_overrides", json!({ "force": 30 }));
    let mut h = tall(&dir, &s);
    let ctx = h.ctx.clone();
    ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
    go(&mut h, Workspace::Prepare);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let suggested = detail(&h).pools[0].1.as_ref().unwrap().force;
    // Its right end, where Lower stands next.
    let at = in_window(&h, Role::Button, text::USE_THIS)
        .rect()
        .right_center()
        - egui::vec2(3.0, 0.0);
    h.hover_at(at);
    h.run_plan();
    for _ in 0..12 {
        h.step();
    }
    common::double_click_at(&mut h, at);
    h.run_plan();
    assert_eq!(active_step(&s).force, Some(suggested));
}

/// egui counts a click a little outside of a button, too: it does what the
/// button says.
#[test]
fn a_click_on_the_edge_of_a_cuts_button_counts() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = paper_with_cuts(&dir);
    let name = cut_button(&h, text::DELETE_RESULT, 14, true);
    // Beside it nothing else takes clicks.
    let at = in_window(&h, Role::Button, &name).rect().right_center() + egui::vec2(3.0, 0.0);
    let mut want = cuts(&s);
    want.remove(&(true, 14, false));
    h.hover_at(at);
    h.run_plan();
    mouse(&mut h, at, true);
    mouse(&mut h, at, false);
    h.run_plan();
    assert_eq!(cuts(&s), want);
}

/// "Nothing was done" goes with the next click that does something.
#[test]
fn a_click_that_counts_takes_the_old_notice_away() {
    let dir = tempfile::tempdir().unwrap();
    let (s, mut h) = paper_with_cuts(&dir);
    let name = cut_button(&h, text::DELETE_RESULT, 14, true);
    click_with(&mut h, &s, &name, false, || {
        let id = record(&s, 14);
        s.lock().unwrap().remove_result(&id).unwrap();
    });
    assert_eq!(notices(&h), [CHANGED]);
    h.run_plan();
    let name = cut_button(&h, text::DELETE_RESULT, 13, true);
    press(&mut h, &name);
    assert_eq!(notices(&h), Vec::<String>::new());
}

/// With an unsaved design the window asks its question after it was held for
/// the notes: the reason still stands there once.
#[test]
fn the_reason_shows_once_with_an_unsaved_design() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    type_notes(&mut h, "Curls.");
    let _blocked = Blocked::new(&dir);
    for close in 1..=3 {
        assert!(close_the_window(&mut h), "close {close} asks");
        h.run_plan();
        assert_eq!(notices(&h).len(), 1, "close {close}: {:?}", notices(&h));
    }
    assert!(app(&h).ui.unsaved.is_some());
}

/// The first click of a double-click leads to Materials, the second one
/// falls on a row there: it picks no other material and puts none on the
/// step. True for every way in that is a button on a design's screen.
#[test]
fn a_double_click_on_a_way_in_hits_nothing_there() {
    use flatcraft::ui::cut_bar::{BarGroup, EDIT_MATERIAL, footer_name};
    use flatcraft::ui::rails::SidePanel;
    let guide = flatcraft::ui::cut::guide_link(flatcraft_engine::patterns::GuideSetting::Force);
    for way in [text::BROWSE, EDIT_MATERIAL, text::OPEN_IN, guide.as_str()] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        if way == guide {
            let params = json!({ "preset": "everything", "width_mm": 280 });
            run_cmd(&s, "tools.test_patterns", params);
        } else {
            import_square(&s);
        }
        set_material(&s, "copy-paper");
        select_none(&s);
        // The details are a rail at 1000 pt, so the list is as wide as the
        // panels of the other screens.
        let on_the_bar = [text::BROWSE, EDIT_MATERIAL].contains(&way);
        let w = if on_the_bar { 1400.0 } else { 1000.0 };
        let mut h = harness_sized(&dir, s.clone(), [w, 900.0], 8, |a| a);
        for panel in [SidePanel::Settings, SidePanel::Cut] {
            app_mut(&mut h)
                .ui
                .prepare
                .panels
                .set_collapsed(panel, false);
        }
        let place = if way == text::OPEN_IN {
            Workspace::Layout
        } else {
            Workspace::Prepare
        };
        go(&mut h, place);
        h.run_plan();
        if way == text::BROWSE {
            h.get_by_label("Material").click();
        } else if way == EDIT_MATERIAL {
            in_window(&h, Role::Button, &footer_name(BarGroup::Material)).click();
        }
        h.run_plan();
        let find = |h: &AppHarness| {
            let mut all = h.query_all_by_label(way);
            all.next().unwrap_or_else(|| panic!("no {way}")).rect()
        };
        h.query_all_by_label(way).next().unwrap().scroll_to_me();
        h.run_plan();
        let at = find(&h).center();
        let ctx = h.ctx.clone();
        ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
        h.hover_at(at);
        for _ in 0..12 {
            h.step();
        }
        let before = undo_len(&s);
        common::double_click_at(&mut h, at);
        h.run_plan();
        assert!(is_open(&h), "{way}");
        let row = h
            .query_all_by_role(Role::ListItem)
            .find(|n| n.rect().contains(at));
        assert!(
            row.is_some(),
            "{way}: the second click falls on a row, {at:?}"
        );
        assert_eq!(st(&h).selected.as_deref(), Some("copy-paper"), "{way}");
        assert_eq!(job_material(&s), "copy-paper", "{way}");
        assert_eq!(undo_len(&s), before, "{way}");
        assert_eq!(notices(&h), Vec::<String>::new(), "{way}");
        // A click after it is one like any other.
        for _ in 0..12 {
            h.step();
        }
        common::click_at(&mut h, at);
        h.run_plan();
        assert_ne!(st(&h).selected.as_deref(), Some("copy-paper"), "{way}");
    }
}

/// Nor does that second click change the view: it sorts nothing, switches
/// neither to the graph nor the units, pins nothing and folds no panel.
#[test]
fn a_double_click_on_a_way_in_changes_no_view() {
    use flatcraft::ui::rails::{SidePanel, collapse_name};
    let fold = collapse_name(SidePanel::MaterialDetails);
    let heads = [
        ("Brand", Role::Button),
        ("Graph", Role::Button),
        (text::GRAMS, Role::Button),
        (text::PIN, Role::Button),
        (fold.as_str(), Role::Button),
    ];
    for (name, role) in heads {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        set_material(&s, "copy-paper");
        let mut h = tall(&dir, &s);
        let ctx = h.ctx.clone();
        ctx.options_mut(|o| o.input_options.max_double_click_delay = 2.0);
        go(&mut h, Workspace::Prepare);
        open(&mut h);
        pick(&mut h, "copy-paper");
        let at = in_window(&h, role, name).rect().center();
        let looks = |h: &AppHarness| {
            let folded = app(h)
                .ui
                .prepare
                .panels
                .collapsed(SidePanel::MaterialDetails);
            let st = st(h);
            let pick = st.selected.clone();
            (st.view, st.units, st.sort, st.pinned.clone(), folded, pick)
        };
        let before = looks(&h);
        for second in [true, false] {
            go(&mut h, Workspace::Home);
            for _ in 0..12 {
                h.step();
            }
            if second {
                // The first click, which leads here.
                mouse(&mut h, at, true);
                mouse(&mut h, at, false);
            }
            app_mut(&mut h).ui.workspace = Workspace::Materials;
            h.step();
            mouse(&mut h, at, true);
            mouse(&mut h, at, false);
            h.run_plan();
            assert!(is_open(&h));
            assert_eq!(looks(&h) == before, second, "{name}: {:?}", looks(&h));
        }
    }
}

/// The free room of a wide list goes to the Type column first, so the names
/// of the built-in types show whole.
#[test]
fn a_wide_list_shows_the_type_names_whole() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = harness_sized(&dir, s.clone(), [1400.0, 900.0], 8, |a| a);
    open(&mut h);
    let names: std::collections::BTreeSet<String> = {
        let g = s.lock().unwrap();
        g.materials
            .data
            .types()
            .iter()
            .map(|t| t.name.clone())
            .collect()
    };
    let cut: Vec<String> = common::painted(&h)
        .iter()
        .filter_map(|s| match s {
            egui::Shape::Text(t) if t.galley.elided => Some(t.galley.text().to_string()),
            _ => None,
        })
        .filter(|t| names.contains(t))
        .collect();
    assert!(cut.is_empty(), "{cut:?}");
}

/// The values of a blade without cuts of its own say whose they are, here
/// as on the Job card.
#[test]
fn a_suggestion_from_another_blade_has_its_note() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let m = file_output(&s);
    save_setting(&s, "copy-paper", 14);
    let mut h = tall(&dir, &s);
    open(&mut h);
    pick(&mut h, "copy-paper");
    let note = flatcraft_engine::materials::OTHER_BLADE_GUESS;
    assert!(!shows(&h, note), "from the blade's own cut");
    {
        let mut g = s.lock().unwrap();
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "60".into(),
        };
        let sixty = g.add_tool(&m, new, None).unwrap();
        g.put_tool_in(&m, &sixty).unwrap();
    }
    h.run_plan();
    assert!(shows(&h, note));
    let hint = flatcraft::ui::inspector::job::QUIET_NOTE_HINT;
    assert!(card_says(&mut h, Role::Label, note, hint));
    assert!(hint.contains("a blade without cuts of its own"), "{hint}");
}

/// The numbers shown are those of the blade in the machine: they do not go
/// on a step that cuts with another one.
#[test]
fn use_this_never_puts_the_force_of_another_blade_on_a_step() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let m = file_output(&s);
    let sixty = {
        let mut g = s.lock().unwrap();
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "60° blade".into(),
        };
        g.add_tool(&m, new, None).unwrap()
    };
    let run = |id: &str, params: serde_json::Value| {
        let mut g = s.lock().unwrap();
        g.execute(id, params, Origin::User).unwrap();
    };
    run(
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    run("job.set_material", json!({ "id": "copy-paper" }));
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    open(&mut h);
    pick(&mut h, "copy-paper");
    assert!(
        !disabled_button(&h, text::HIGHER),
        "the blade in the machine"
    );
    run("steps.set", json!({ "id": 1, "tool_id": sixty }));
    h.run_plan();
    assert!(disabled_button(&h, text::HIGHER));
    assert!(disabled_button(&h, text::LOWER));
    quick_cards(&mut h);
    let why = text::other_blade("Ratchet blade", "60° blade");
    assert!(card_says(&mut h, Role::Button, text::HIGHER, &why));
    run("steps.set", json!({ "id": 1, "tool_id": null }));
    h.run_plan();
    assert!(!disabled_button(&h, text::HIGHER));
}

/// Values typed for one blade are no setting of another: "Save as my
/// setting" rests, in the window and on the Job card, and says what to do.
#[test]
fn values_of_another_blade_are_not_saved_as_my_setting() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let m = file_output(&s);
    let sixty = {
        let mut g = s.lock().unwrap();
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "60° blade".into(),
        };
        g.add_tool(&m, new, None).unwrap()
    };
    run_cmd(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    set_material(&s, "copy-paper");
    run_cmd(&s, "job.set_overrides", json!({ "force": 12 }));
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    quick_cards(&mut h);
    press(&mut h, "Advanced");
    assert!(!disabled_button(&h, text::SAVE_SETTING), "Job card");
    run_cmd(&s, "steps.set", json!({ "id": 1, "tool_id": sixty }));
    h.run_plan();
    let why =
        flatcraft_engine::materials::save_other_blade_why("the Ratchet blade", "the 60° blade");
    assert!(disabled_button(&h, text::SAVE_SETTING), "Job card");
    assert!(card_says(&mut h, Role::Button, text::SAVE_SETTING, &why));
    open(&mut h);
    pick(&mut h, "copy-paper");
    assert!(disabled_button(&h, text::SAVE_SETTING), "Materials");
    assert!(card_says(&mut h, Role::Button, text::SAVE_SETTING, &why));
    // Typed with the blade: they are its values.
    run_cmd(&s, "job.set_overrides", json!({ "force": 14 }));
    h.run_plan();
    assert!(!disabled_button(&h, text::SAVE_SETTING), "Materials");
}

/// Values that name no blade are no setting either while the machine has
/// several: the person says which blade they are for.
#[test]
fn values_of_no_blade_are_saved_once_the_person_says_the_blade() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let m = file_output(&s);
    run_cmd(
        &s,
        "job.set_plotter",
        json!({ "id": "file-output-gpgl-cameo2" }),
    );
    set_material(&s, "copy-paper");
    run_cmd(&s, "job.set_overrides", json!({ "force": 12 }));
    {
        let mut g = s.lock().unwrap();
        let new = flatcraft_engine::machine_tools::NewTool::Blade {
            numbered_cap: false,
            angle_deg: 60.0,
            offset_mm: 0.4,
            name: "60° blade".into(),
        };
        g.add_tool(&m, new, None).unwrap();
    }
    let mut h = tall(&dir, &s);
    select_none(&s);
    to_layout(&mut h);
    h.run_plan();
    quick_cards(&mut h);
    press(&mut h, "Advanced");
    let why = flatcraft_engine::materials::save_unknown_blade_why("Ratchet blade");
    assert!(disabled_button(&h, text::SAVE_SETTING));
    assert!(card_says(&mut h, Role::Button, text::SAVE_SETTING, &why));
    let button = "These are for the Ratchet blade";
    assert!(card_says(
        &mut h,
        Role::Button,
        button,
        "FlatCraft then knows which blade this speed and force are for and can keep them as your setting."
    ));
    let undo = s.lock().unwrap().doc().undo.undo_len();
    press(&mut h, button);
    assert_eq!(s.lock().unwrap().doc().undo.undo_len(), undo + 1);
    let step = active_step(&s);
    assert_eq!((step.force, step.values_for.is_some()), (Some(12), true));
    assert!(!disabled_button(&h, text::SAVE_SETTING));
    assert!(h.query_by_label(button).is_none());
}

/// A cell that is cut short shows in full in a card with what a click does:
/// egui's own hover text has only the text, and hides the card of the row.
#[test]
fn a_cut_short_cell_shows_in_full_in_a_card() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let brand = "The Remarkable Vinyl Company";
    let kind = "Holographic card of the workshop next door, extra thick and shiny on both sides";
    let type_id = new_kind(&s, kind);
    let own = engine_materials::NewMaterial {
        name: "Sheet".into(),
        brand: Some(brand.into()),
        type_id,
        ..Default::default()
    };
    s.lock().unwrap().new_material(own).unwrap();
    let mut h = tall(&dir, &s);
    open(&mut h);
    quick_cards(&mut h);
    for cell in [brand, kind] {
        assert!(
            card_says(&mut h, Role::Label, cell, text::ROW_HINT_HOME),
            "{cell}"
        );
        in_window(&h, Role::Label, cell).hover();
        h.run_plan();
        h.run_plan();
        let shown = h.query_all_by_label(cell).count();
        assert!(shown > 1, "the cell and its card: {cell}");
    }
}
