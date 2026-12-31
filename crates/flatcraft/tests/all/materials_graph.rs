//! The graph of Materials: its plot transform, the marks and
//! their looks, the hover texts, the pin and the search, the empty graph,
//! no dragging of points, and the points' context menu, driven through
//! egui_kittest.

use crate::common;
use common::RunPlan;

use common::*;
use egui::accesskit::Role;
use egui::{Rect, pos2, vec2};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::materials_window::graph::{
    self, Drawn, Fill, Glyph, Look, Mark, MarkStyle, PlotView, Trust, hover_text, mark_style,
};
use flatcraft::ui::materials_window::{self as mw, text};
use flatcraft::ui::menu_model::Cmd;
use flatcraft::ui::metrics;
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{AddedResult, CutPoint, CutValues, Through};
use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::observe::ObsSource;
use flatcraft_materials::record::{CutResult, RecordCut, RecordOrigin};
use flatcraft_mcp::SharedSession;

fn tall(dir: &tempfile::TempDir, s: &SharedSession) -> AppHarness {
    harness_sized(dir, s.clone(), [1400.0, 1200.0], 8, |a| a)
}

fn st(h: &AppHarness) -> &mw::MaterialsWindowState {
    &app(h).ui.materials
}

fn st_mut(h: &mut AppHarness) -> &mut mw::MaterialsWindowState {
    &mut app_mut(h).ui.materials
}

/// Goes to Materials the way Window > Materials does, on `select`, and
/// switches to the graph.
fn open_graph(h: &mut AppHarness, select: Option<&str>) {
    let doc = app(h).session.lock().unwrap().doc().id();
    let a = Cmd::Materials.action(doc, &[]).unwrap();
    let ctx = h.ctx.clone();
    app_mut(h).apply(&ctx, vec![a]);
    h.run_plan();
    st_mut(h).selected = select.map(str::to_string);
    h.get_by_role_and_label(Role::Button, text::GRAPH).click();
    h.run_plan();
    h.run_plan();
    assert_eq!(st(h).view, mw::View::Graph);
}

fn file_output(s: &SharedSession) -> MachineId {
    s.lock().unwrap().machines.list[0].id.clone()
}

/// A result of copy paper at `force` that went `through`.
fn add_paper(s: &SharedSession, force: u8, through: Through) {
    let machine = file_output(s);
    s.lock()
        .unwrap()
        .add_result(AddedResult {
            material: "copy-paper".into(),
            machine,
            blade: None,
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

/// A primary click at `p`.
fn click_at(h: &mut AppHarness, p: egui::Pos2) {
    h.event(egui::Event::PointerMoved(p));
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: p,
            button: egui::PointerButton::Primary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_plan();
}

fn search(h: &mut AppHarness, what: &str) {
    h.get_by_role_and_label(Role::TextInput, text::SEARCH)
        .click();
    h.run_plan();
    h.get_by_role_and_label(Role::TextInput, text::SEARCH)
        .type_text(what);
    h.run_plan();
    h.run_plan();
}

/// The cut points the graph drew, of `material`.
fn cuts_of(h: &AppHarness, material: &str) -> Vec<Drawn> {
    st(h)
        .graph_points()
        .iter()
        .filter(|d| d.material == material && d.trust.is_some())
        .cloned()
        .collect()
}

fn look_of(h: &AppHarness, type_id: &str) -> Look {
    st(h)
        .envelope_looks()
        .iter()
        .find(|(id, _)| id == type_id)
        .unwrap_or_else(|| panic!("no envelope of {type_id}"))
        .1
}

/// The type of copy paper.
fn paper_type(s: &SharedSession) -> String {
    s.lock()
        .unwrap()
        .materials
        .data
        .material_ref("copy-paper")
        .unwrap()
        .type_id
}

// ---------------------------------------------------------------- the plot

#[test]
fn to_screen_is_log_in_grams_and_linear_in_speed() {
    let v = PlotView {
        speed: (0.0, 100.0),
        ln_g: (1f64.ln(), 1000f64.ln()),
        rect: Rect::from_min_size(pos2(10.0, 20.0), vec2(400.0, 300.0)),
    };
    // 70 g and 700 g are as far apart as 7 g and 70 g.
    let d1 = v.to_screen(50.0, 7.0).y - v.to_screen(50.0, 70.0).y;
    let d2 = v.to_screen(50.0, 70.0).y - v.to_screen(50.0, 700.0).y;
    assert!(d1 > 0.0, "more force is higher up");
    assert!((d1 - d2).abs() < 1e-3, "{d1} {d2}");
    // Speed is linear: 25, 50 and 75 mm/s are evenly spaced.
    let a = v.to_screen(25.0, 70.0).x;
    let b = v.to_screen(50.0, 70.0).x;
    let c = v.to_screen(75.0, 70.0).x;
    assert!((b - a - (c - b)).abs() < 1e-3);
    assert!((b - v.rect.center().x).abs() < 1e-3);
    // The corners: 0 mm/s and 1 g bottom left, 100 mm/s and 1000 g top right.
    assert!((v.to_screen(0.0, 1.0) - v.rect.left_bottom()).length() < 1e-3);
    assert!((v.to_screen(100.0, 1000.0) - v.rect.right_top()).length() < 1e-3);
    // And back.
    let (mm_s, g) = v.from_screen(v.to_screen(30.0, 70.0));
    assert!((mm_s - 30.0).abs() < 1e-3 && (g - 70.0).abs() < 1e-3);
}

#[test]
fn fit_all_with_one_dot_has_a_real_range() {
    let rect = Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 300.0));
    // One dot: plus or minus 10 mm/s and 0.2 ln grams, the dot in the middle.
    let x = 70f64.ln();
    let v = PlotView::fit_all(&[(50.0, x)], rect);
    assert!((v.speed.0 - 40.0).abs() < 1e-9 && (v.speed.1 - 60.0).abs() < 1e-9);
    assert!((v.ln_g.0 - (x - 0.2)).abs() < 1e-9 && (v.ln_g.1 - (x + 0.2)).abs() < 1e-9);
    assert!((v.to_screen(50.0, 70.0) - rect.center()).length() < 1e-3);
    // All dots at one speed: the speed span is padded, the force span
    // gets 5 % on each side.
    let lo = 50f64.ln();
    let hi = 90f64.ln();
    let v = PlotView::fit_all(&[(30.0, lo), (30.0, hi)], rect);
    assert!((v.speed.0 - 20.0).abs() < 1e-9 && (v.speed.1 - 40.0).abs() < 1e-9);
    let pad = (hi - lo) * 0.05;
    assert!((v.ln_g.0 - (lo - pad)).abs() < 1e-9 && (v.ln_g.1 - (hi + pad)).abs() < 1e-9);
    // Nothing to fit: still a real range.
    let v = PlotView::fit_all(&[], rect);
    assert!(v.speed.1 > v.speed.0 && v.ln_g.1 > v.ln_g.0);
    // Zoom keeps the point under the pointer, pan moves the view.
    let mut v = PlotView::fit_all(&[(30.0, lo), (60.0, hi)], rect);
    let at = pos2(100.0, 100.0);
    let before = v.from_screen(at);
    v.zoom(at, 2.0);
    let after = v.from_screen(at);
    assert!((before.0 - after.0).abs() < 1e-6 && (before.1 - after.1).abs() < 1e-6);
    let span = v.speed.1 - v.speed.0;
    let was = v.to_screen(40.0, 70.0);
    v.pan(vec2(20.0, -10.0));
    let now = v.to_screen(40.0, 70.0);
    assert!(
        (now - was - vec2(20.0, -10.0)).length() < 1e-3,
        "{was:?} {now:?}"
    );
    assert!((v.speed.1 - v.speed.0 - span).abs() < 1e-9);
}

// ---------------------------------------------------------------- marks

#[test]
fn marks_differ_by_shape_and_fill_not_colour() {
    let cuts = [Mark::Worked, Mark::TooShallow, Mark::TooDeep];
    let trusts = [Trust::Own, Trust::ReportSameModel, Trust::Translated];
    let mut seen: Vec<(Glyph, Fill, u32)> = Vec::new();
    for m in cuts {
        for tr in trusts {
            // The style is a shape, a fill and a size: no colour in it.
            let MarkStyle { glyph, fill, size } = mark_style(m, tr);
            let key = (glyph, fill, size.to_bits());
            assert!(!seen.contains(&key), "{m:?} {tr:?} looks like another");
            seen.push(key);
        }
    }
    // Rating by shape.
    assert_eq!(mark_style(Mark::Worked, Trust::Own).glyph, Glyph::Circle);
    assert_eq!(
        mark_style(Mark::TooShallow, Trust::Own).glyph,
        Glyph::TriangleUp
    );
    assert_eq!(
        mark_style(Mark::TooDeep, Trust::Own).glyph,
        Glyph::TriangleDown
    );
    // Trust by fill: own solid, a report of the same model outlined, a
    // translated one dashed and smaller.
    assert_eq!(mark_style(Mark::Worked, Trust::Own).fill, Fill::Solid);
    assert_eq!(
        mark_style(Mark::Worked, Trust::ReportSameModel).fill,
        Fill::Outline
    );
    let tr = mark_style(Mark::Worked, Trust::Translated);
    assert_eq!(tr.fill, Fill::Dashed);
    assert_eq!(tr.size, metrics::GRAPH_MARK_SMALL);
    assert_eq!(
        mark_style(Mark::Worked, Trust::Own).size,
        metrics::ICON_SMALL
    );
    const { assert!(metrics::GRAPH_MARK_SMALL < metrics::ICON_SMALL) };
    assert_eq!(
        metrics::GRAPH_MARK_SMALL % metrics::GRID,
        0.0,
        "on the grid"
    );
    // The start value is a diamond outline, whoever's it is.
    for tr in trusts {
        let s = mark_style(Mark::Start, tr);
        assert_eq!((s.glyph, s.fill), (Glyph::Diamond, Fill::Outline));
    }
}

#[test]
fn your_setting_has_its_own_mark() {
    // A filled square, a ring with a dot for Start here; neither looks
    // like a cut or the start value.
    let set = mark_style(Mark::YourSetting, Trust::Own);
    assert_eq!((set.glyph, set.fill), (Glyph::Square, Fill::Solid));
    let here = mark_style(Mark::StartHere, Trust::Own);
    assert_eq!(here.glyph, Glyph::RingDot);
    let others = [Mark::Worked, Mark::TooShallow, Mark::TooDeep, Mark::Start];
    for m in others {
        for tr in [Trust::Own, Trust::ReportSameModel, Trust::Translated] {
            assert_ne!(mark_style(m, tr).glyph, set.glyph);
            assert_ne!(mark_style(m, tr).glyph, here.glyph);
        }
    }

    // On the graph: the setting is a mark of its own with its label.
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let m = file_output(&s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            "copy-paper",
            &m,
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
    open_graph(&mut h, Some("copy-paper"));
    let label = "Your setting: speed 5, force 10";
    assert!(
        h.query_all_by_label_contains(label).next().is_some(),
        "{label}"
    );
    let set: Vec<&Drawn> = st(&h)
        .graph_points()
        .iter()
        .filter(|d| d.mark == Mark::YourSetting)
        .collect();
    assert_eq!(set.len(), 1);
    assert_eq!(set[0].material, "copy-paper");
    assert!(st(&h).graph_view().unwrap().rect.contains(set[0].at));
    // Start here too, with its count and word.
    let here = st(&h)
        .graph_points()
        .iter()
        .find(|d| d.mark == Mark::StartHere)
        .expect("Start here")
        .label
        .clone();
    assert!(here.starts_with("Start here: speed "), "{here}");
    assert!(h.query_all_by_label_contains(&here).next().is_some());
}

// ---------------------------------------------------------------- hover

fn own_cut() -> CutPoint {
    CutPoint {
        source: ObsSource::Own {
            record_id: "r1".into(),
            cut_index: 0,
            machine_id: "m1".into(),
        },
        own: true,
        month: "2026-12".into(),
        // Mid-morning UTC: the 3rd in every time zone from -10 to +13.
        at: Some("2026-12-03T10:00:00Z".into()),
        machine_name: Some("My Cameo 2".into()),
        machine_model: "Cameo 2".into(),
        raw: RecordCut {
            speed: 5,
            force: 10,
            passes: 1,
            result: CutResult::Worked,
            through: String::new(),
            backing: String::new(),
        },
        blade_depth: Some(1),
        intent: CutIntent::Kiss,
        grams: Some(70.2),
        mm_s: Some(49.8),
        translated: false,
        extrapolated: false,
        in_pool: true,
        hidden: false,
        origin: RecordOrigin::Send,
    }
}

/// The card of a cut as a person reads it.
fn said(c: &CutPoint, short: &str) -> String {
    flatcraft::ui::groups::full(&hover_text(c, short))
}

#[test]
fn hover_text_of_an_own_cut() {
    let t = said(&own_cut(), "Cameo 2");
    assert!(t.contains("Cameo 2: speed 5, force 10"), "{t}");
    assert_eq!(
        t,
        "Your cut of 3 Dec 2026 on My Cameo 2: worked. Cameo 2: speed 5, force 10 (about 50 mm/s, 70 g). Blade 1, 1 pass, kiss cut."
    );
}

#[test]
fn hover_text_of_a_translated_report() {
    let mut c = own_cut();
    c.source = ObsSource::Report {
        file_id: "f1".into(),
        cut_index: 0,
        type_only: false,
    };
    c.own = false;
    c.at = None;
    c.machine_name = None;
    c.raw.force = 14;
    c.raw.result = CutResult::TooDeep;
    c.grams = Some(98.0);
    c.mm_s = None;
    // A report of the window's model reads in its numbers.
    assert_eq!(
        said(&c, "Cameo 2"),
        "Report, Cameo 2: too deep. Cameo 2: speed 5, force 14 (about 98 g)."
    );
    // A report of another model: its own numbers, and how it came over.
    c.machine_model = "Cameo 4".into();
    c.translated = true;
    assert_eq!(
        said(&c, "Cameo 2"),
        "Report, Cameo 4: too deep. Cameo 4: speed 5, force 14 (about 98 g). Translated through measured anchors."
    );
    c.extrapolated = true;
    assert!(
        said(&c, "Cameo 2").ends_with(" Translated outside the measured range."),
        "{}",
        said(&c, "Cameo 2")
    );
}

// ---------------------------------------------------------------- the window

#[test]
fn pin_keeps_one_material_shown_while_searching() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for f in [8, 10] {
        add_paper(&s, f, Through::Yes);
    }
    let paper = paper_type(&s);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    assert_eq!(cuts_of(&h, "copy-paper").len(), 2);
    // Without the pin: another material picked and a search for it, and
    // the paper's cuts are gone.
    st_mut(&mut h).selected = Some("adhesive-vinyl-permanent".into());
    search(&mut h, "vinyl");
    assert!(cuts_of(&h, "copy-paper").is_empty());
    assert_eq!(look_of(&h, &paper), Look::Dim);
    // Pinned: they stay, and its envelope shows in the accent.
    st_mut(&mut h).query.clear();
    st_mut(&mut h).selected = Some("copy-paper".into());
    h.run_plan();
    h.get_by_role_and_label(Role::Button, text::PIN).click();
    h.run_plan();
    assert_eq!(st(&h).pinned.as_deref(), Some("copy-paper"));
    st_mut(&mut h).selected = Some("adhesive-vinyl-permanent".into());
    search(&mut h, "vinyl");
    assert_eq!(cuts_of(&h, "copy-paper").len(), 2);
    assert_eq!(look_of(&h, &paper), Look::Accent);
    // Unpinned (the pin of the paper's panel): gone again.
    st_mut(&mut h).pinned = None;
    h.run_plan();
    assert!(cuts_of(&h, "copy-paper").is_empty());
}

#[test]
fn search_dims_the_other_envelopes() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let paper = paper_type(&s);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, None);
    let looks = st(&h).envelope_looks().to_vec();
    assert!(looks.len() > 3, "one envelope per type: {looks:?}");
    assert!(looks.iter().all(|(_, l)| *l == Look::Ink), "{looks:?}");
    search(&mut h, "vinyl");
    let shown: std::collections::BTreeSet<String> = st(&h)
        .shown_ids()
        .into_iter()
        .map(|id| {
            s.lock()
                .unwrap()
                .materials
                .data
                .material_ref(&id)
                .unwrap()
                .type_id
        })
        .collect();
    assert!(!shown.is_empty());
    for (id, look) in st(&h).envelope_looks() {
        let want = if shown.contains(id) {
            Look::Ink
        } else {
            Look::Dim
        };
        assert_eq!(*look, want, "{id}");
    }
    assert_eq!(look_of(&h, &paper), Look::Dim);
}

#[test]
fn an_empty_graph_says_so() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    assert!(
        h.query_all_by_label_contains(text::NO_CUTS)
            .next()
            .is_some()
    );
    // Envelopes and start marks only.
    assert!(!st(&h).envelope_looks().is_empty());
    let points = st(&h).graph_points();
    assert!(points.iter().all(|d| d.trust.is_none()), "{points:?}");
    assert!(points.iter().any(|d| d.mark == Mark::StartHere));
    // With a cut, the line goes.
    add_paper(&s, 10, Through::Yes);
    h.run_plan();
    h.run_plan();
    assert!(
        h.query_all_by_label_contains(text::NO_CUTS)
            .next()
            .is_none()
    );
    assert_eq!(cuts_of(&h, "copy-paper").len(), 1);
}

#[test]
fn points_cannot_be_dragged() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_paper(&s, 10, Through::Yes);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    let records = |s: &SharedSession| s.lock().unwrap().cut_log().records().to_vec();
    let before = records(&s);
    let dot = cuts_of(&h, "copy-paper")[0].clone();
    let view = st(&h).graph_view().unwrap();
    // A drag that starts on the dot pans the view.
    let to = dot.at + vec2(60.0, -30.0);
    h.hover_at(dot.at);
    h.run_plan();
    h.drag_at(dot.at);
    h.run_plan();
    h.hover_at(dot.at + vec2(30.0, -15.0));
    h.run_plan();
    h.hover_at(to);
    h.run_plan();
    h.drop_at(to);
    h.run_plan();
    let after = st(&h).graph_view().unwrap();
    assert_ne!(after.speed, view.speed, "the view moved");
    // The dot moved with the view, its values did not.
    let moved = cuts_of(&h, "copy-paper")[0].clone();
    assert_eq!(moved.plot, dot.plot);
    assert!((moved.at - to).length() < 2.0, "{:?} {to:?}", moved.at);
    assert_eq!(records(&s), before, "the cut log is unchanged");
    // Fit all brings it back.
    h.get_by_role_and_label(Role::Button, text::FIT_ALL).click();
    h.run_plan();
    let fit = st(&h).graph_view().unwrap();
    assert_eq!((fit.speed, fit.ln_g), (view.speed, view.ln_g));
}

#[test]
fn leave_out_of_the_fit_from_the_context_menu() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_paper(&s, 10, Through::Yes);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    let dot = cuts_of(&h, "copy-paper")[0].clone();
    h.event(egui::Event::PointerMoved(dot.at));
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: dot.at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_plan();
    h.run_plan();
    let menu = h.get_by_role(Role::Menu);
    // An added result can also be deleted.
    assert!(menu.query_by_label(text::DELETE_RESULT).is_some());
    assert!(menu.query_by_label(text::HIDE_POINT).is_none());
    menu.get_by_label(text::LEAVE_OUT).click();
    h.run_plan();
    h.run_plan();
    let hidden = st(&h).detail().unwrap().cuts.iter().all(|c| c.hidden);
    assert!(hidden, "the cut is out of the fit");
    // It stays on the graph, dimmed, to put back.
    let d = cuts_of(&h, "copy-paper");
    assert_eq!(d.len(), 1);
    assert!(d[0].dim);
}

#[test]
fn clicking_an_envelope_or_a_dot_selects_its_material() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_paper(&s, 10, Through::Yes);
    let paper = paper_type(&s);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    // A dot of the pinned material selects it.
    h.get_by_role_and_label(Role::Button, text::PIN).click();
    h.run_plan();
    st_mut(&mut h).selected = None;
    h.run_plan();
    let dot = cuts_of(&h, "copy-paper")[0].clone();
    click_at(&mut h, dot.at);
    assert_eq!(st(&h).selected.as_deref(), Some("copy-paper"));
    // A click inside an envelope, away from the marks, selects its type.
    let vinyl = "adhesive-vinyl-permanent";
    assert_ne!(paper, vinyl);
    let at = graph::envelope_spot(st(&h), vinyl).expect("a free spot");
    click_at(&mut h, at);
    assert_eq!(st(&h).selected.as_deref(), Some(vinyl));
}

// ---------------------------------------------------------------- fix round 1

/// Saves speed 5, force 10 as the setting of copy paper.
fn paper_setting(s: &SharedSession) {
    let m = file_output(s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            "copy-paper",
            &m,
            CutValues {
                speed: 5,
                force: 10,
                passes: 1,
                blade_depth: None,
            },
            flatcraft_engine::materials::SaveFrom::Job { force_typed: false },
        )
        .unwrap();
}

fn label_of(h: &AppHarness, mark: Mark) -> String {
    st(h)
        .graph_points()
        .iter()
        .find(|d| d.mark == mark)
        .unwrap_or_else(|| panic!("no {mark:?}"))
        .label
        .clone()
}

#[test]
fn pinned_marks_use_an_opaque_accent() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_paper(&s, 10, Through::Yes);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    let plain = cuts_of(&h, "copy-paper")[0].colour;
    h.get_by_role_and_label(Role::Button, text::PIN).click();
    h.run_plan();
    st_mut(&mut h).selected = Some("adhesive-vinyl-permanent".into());
    h.run_plan();
    h.run_plan();
    let pinned = cuts_of(&h, "copy-paper")[0].colour;
    assert_ne!(pinned, plain, "the pinned material stands out");
    assert_eq!(pinned.a(), 255, "the accent is ink, not a see-through fill");
    assert_eq!(plain.a(), 255);
}

#[test]
fn mark_labels_follow_the_units_switch() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    paper_setting(&s);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    // The machine's numbers, with its word for force.
    assert_eq!(
        label_of(&h, Mark::YourSetting),
        "Your setting: speed 5, force 10"
    );
    assert!(label_of(&h, Mark::StartHere).starts_with("Start here: speed "));
    // Grams and mm/s: the labels say them too.
    h.get_by_role_and_label(Role::Button, text::GRAMS).click();
    h.run_plan();
    h.run_plan();
    for mark in [Mark::YourSetting, Mark::StartHere] {
        let l = label_of(&h, mark);
        assert!(l.contains(": about ") && l.contains(" mm/s, "), "{l}");
        assert!(!l.contains("speed ") && !l.contains("force "), "{l}");
    }
    let set = label_of(&h, Mark::YourSetting);
    assert!(
        h.query_all_by_label_contains(&set).next().is_some(),
        "{set}"
    );
}

#[test]
fn machine_axes_go_away_in_grams_and_mm_s() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    let force = text::axis_machine_force("Cameo 2", "force");
    let speed = text::axis_machine_speed("Cameo 2");
    assert!(h.query_by_label(&force).is_some(), "{force}");
    assert!(h.query_by_label(&speed).is_some(), "{speed}");
    h.get_by_role_and_label(Role::Button, text::GRAMS).click();
    h.run_plan();
    h.run_plan();
    assert!(h.query_by_label(&force).is_none());
    assert!(h.query_by_label(&speed).is_none());
    assert!(h.query_by_label(text::AXIS_FORCE).is_some());
    assert!(h.query_by_label(text::AXIS_SPEED).is_some());
}

#[test]
fn a_translated_cut_is_dashed_and_smaller_and_unplaced_cuts_are_counted() {
    use flatcraft::ui::materials_window::list::{Conv, Units};
    use flatcraft_materials::mapping::Mapping;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    add_paper(&s, 10, Through::Yes);
    let m = file_output(&s);
    let g = s.lock().unwrap();
    let mut d = flatcraft_engine::materials::detail(&g, "copy-paper", Some(&m)).unwrap();
    let file = g.materials.data.machine("silhouette-cameo-2").unwrap();
    let force = file.force.as_ref().unwrap();
    let conv = Conv {
        model: file.id.clone(),
        short: file.short_name().to_string(),
        force: Mapping::force(force).ok(),
        speed: file.speed.as_ref().and_then(|a| Mapping::speed(a).ok()),
        word: force.word.clone(),
        range: force.range,
    };
    drop(g);
    let own = d.cuts[0].clone();
    // A cut of another model with its mm/s: on the graph, dashed and smaller.
    let mut other = own.clone();
    other.translated = true;
    other.machine_model = "Cameo 4".into();
    other.mm_s = Some(40.0);
    // Without its mm/s, and one rated something else: not on the graph.
    let mut lost = other.clone();
    lost.mm_s = None;
    let mut else_ = own.clone();
    else_.raw.result = CutResult::Other;
    d.cuts.extend([other, lost, else_]);
    let (drawn, unplaced) = graph::marks(&d, Some(&conv), Units::Machine);
    let cuts: Vec<&Drawn> = drawn.iter().filter(|x| x.trust.is_some()).collect();
    assert_eq!(cuts.len(), 2);
    let tr = cuts
        .iter()
        .find(|x| x.trust == Some(Trust::Translated))
        .unwrap();
    assert_eq!(tr.style.fill, Fill::Dashed);
    assert_eq!(tr.style.size, metrics::GRAPH_MARK_SMALL);
    let mine = cuts.iter().find(|x| x.trust == Some(Trust::Own)).unwrap();
    assert_eq!(
        (mine.style.fill, mine.style.size),
        (Fill::Solid, metrics::ICON_SMALL)
    );
    assert_eq!(unplaced, 2);
    assert_eq!(
        text::unplaced(2),
        "2 cuts are not on the graph. They are in Cuts on the right."
    );
    assert_eq!(
        text::unplaced(1),
        "1 cut is not on the graph. It is in Cuts on the right."
    );
}

#[test]
fn days_read_as_words() {
    assert_eq!(text::day_words("2026-12-03"), "3 Dec 2026");
    assert_eq!(text::day_words("2026-13-03"), "2026-13-03");
    assert_eq!(text::day_words("soon"), "soon");
}

/// What the README says of a fresh install: one shaded area for each of
/// the 14 types and no dots; picking a material shows its starting value
/// and where FlatCraft would start.
#[test]
fn a_fresh_install_shows_an_area_per_type_and_no_dots() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, None);
    h.run_plan();
    assert_eq!(st(&h).envelope_looks().len(), 14);
    assert!(st(&h).graph_points().is_empty(), "no marks without a pick");
    st_mut(&mut h).selected = Some("copy-paper".into());
    h.run_plan();
    h.run_plan();
    let points = st(&h).graph_points();
    assert!(points.iter().all(|d| d.trust.is_none()), "no cut dots");
    assert!(points.iter().any(|d| d.mark == Mark::Start));
    assert!(points.iter().any(|d| d.mark == Mark::StartHere));
}

/// "Start here" on the graph is short and sits on a backing in the
/// window's colour, so it stays readable over the shaded areas and the
/// marks; its values are in its card and its name.
#[test]
fn start_here_is_short_and_has_a_backing() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    paper_setting(&s);
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    let full = label_of(&h, Mark::StartHere);
    assert!(full.starts_with("Start here: speed "), "{full}");
    let mark = st(&h)
        .graph_points()
        .iter()
        .find(|d| d.mark == Mark::StartHere)
        .unwrap()
        .at;
    let shapes = painted(&h);
    // The label next to the mark (the legend says "Start here" too).
    let at = shapes
        .iter()
        .position(|sh| match sh {
            egui::Shape::Text(t) if t.galley.text() == text::START_HERE_TITLE => {
                Rect::from_min_size(t.pos, t.galley.size())
                    .expand(2.0 * metrics::ICON_SMALL)
                    .contains(mark)
            }
            _ => false,
        })
        .expect("Start here is painted short, next to its mark");
    assert!(
        !painted_texts(&h)
            .iter()
            .any(|t| t.starts_with("Start here:")),
        "the values are not painted"
    );
    let egui::Shape::Text(label) = &shapes[at] else {
        unreachable!()
    };
    let text_rect = Rect::from_min_size(label.pos, label.galley.size());
    let panel = app(&h).tokens.panel;
    let backed = shapes[..at].iter().any(|sh| match sh {
        egui::Shape::Rect(r) => r.fill == panel && r.rect.contains_rect(text_rect),
        _ => false,
    });
    assert!(
        backed,
        "a backing in the window's colour under {text_rect:?}"
    );
    // Its card has the values.
    assert!(graph::start_here_hint(&full).contains(&full));
}

/// The menu of a cut stays the menu of that cut when another result goes
/// while it is open.
#[test]
fn an_open_menu_stays_with_its_cut() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for force in [8, 14, 16] {
        add_paper(&s, force, Through::Yes);
    }
    let mut h = tall(&dir, &s);
    open_graph(&mut h, Some("copy-paper"));
    let force = |f: u8| format!("force {f}");
    let at = cuts_of(&h, "copy-paper")
        .into_iter()
        .find(|m| m.label.contains(&force(14)))
        .expect("the mark")
        .at;
    h.hover_at(at);
    h.run_plan();
    for pressed in [true, false] {
        h.event(egui::Event::PointerButton {
            pos: at,
            button: egui::PointerButton::Secondary,
            pressed,
            modifiers: egui::Modifiers::NONE,
        });
    }
    h.run_plan();
    h.get_by_label(text::DELETE_RESULT);
    let first = s.lock().unwrap().cut_log().records()[0].local.id.clone();
    s.lock().unwrap().remove_result(&first).unwrap();
    h.run_plan();
    h.get_by_label(text::DELETE_RESULT).click();
    h.run_plan();
    let g = s.lock().unwrap();
    let mut left: Vec<u8> = (g.cut_log().records().iter())
        .map(|r| r.record.cut[0].force)
        .collect();
    left.sort_unstable();
    assert_eq!(left, [16]);
}
