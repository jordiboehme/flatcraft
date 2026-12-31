//! The samples on Home's Start page: two rows of cards that scroll
//! sideways, the choice on a card, and the files behind them.

use crate::common;

use common::*;
use egui::accesskit::Role;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::card_row::{
    BACK, BACK_CARD, BACK_WHY, CARD_MIN, NEXT, NEXT_CARD, NEXT_WHY, arrow_name,
};
use flatcraft::ui::home::Thumb;
use flatcraft::ui::samples::{self, ROWS, Row};
use flatcraft::ui::{Workspace, metrics};
use flatcraft_engine::prefs::Theme;
use flatcraft_mcp::SharedSession;

const CUT: usize = 0;
const PEN: usize = 1;

/// Home in a window of `width`, tall enough for both rows.
fn home(dir: &tempfile::TempDir, s: &SharedSession, width: f32) -> AppHarness {
    harness_sized(dir, s.clone(), [width, 1200.0], 60, |a| a)
}

fn button(h: &AppHarness, name: &str) -> egui::Rect {
    h.get_by_role_and_label(Role::Button, name).rect()
}

fn focused(h: &AppHarness, name: &str) -> bool {
    h.get_by_role_and_label(Role::Button, name)
        .accesskit_node()
        .is_focused()
}

/// Every text painted last frame, and where.
fn placed_texts(h: &AppHarness) -> Vec<(String, egui::Rect)> {
    let texts = painted(h).into_iter().filter_map(|s| match s {
        egui::Shape::Text(t) => Some((t.galley.text().to_string(), t.visual_bounding_rect())),
        _ => None,
    });
    texts.collect()
}

/// The part of the window the cards of a row show in: as wide as the
/// cards under "New".
fn seen(h: &AppHarness, row: &Row) -> egui::Rect {
    let card = button(h, row.samples[0].title);
    let left = button(h, "New project").left();
    let right = button(h, "Test patterns").right();
    egui::Rect::from_x_y_ranges(left..=right, card.y_range())
}

/// Where each card of a row starts, across.
fn lefts(h: &AppHarness, row: &Row) -> Vec<f32> {
    let left = |x: &samples::Sample| button(h, x.title).left();
    row.samples.iter().map(left).collect()
}

fn arrow_on(h: &AppHarness, arrow: &str, row: &Row) -> bool {
    !h.get_by_role_and_label(Role::Button, &arrow_name(arrow, row.title))
        .accesskit_node()
        .is_disabled()
}

fn press(h: &mut AppHarness, arrow: &str, row: &Row) {
    let at = button(h, &arrow_name(arrow, row.title)).center();
    click_at(h, at);
}

fn hover(h: &mut AppHarness, at: egui::Pos2) {
    h.hover_at(egui::pos2(1.0, 1.0));
    h.run_plan();
    h.hover_at(at);
    for _ in 0..6 {
        h.run_plan();
    }
}

fn wheel(h: &mut AppHarness, at: egui::Pos2, delta: egui::Vec2, modifiers: egui::Modifiers) {
    h.hover_at(at);
    h.event_modifiers(
        egui::Event::MouseWheel {
            unit: egui::MouseWheelUnit::Point,
            delta,
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Trackpad,
            modifiers,
        },
        modifiers,
    );
    h.run_plan();
}

/// The bundled file the open project came from.
fn opened(h: &mut AppHarness, s: &SharedSession) -> &'static str {
    wait_for_source_check(h);
    assert_eq!(app(h).ui.workspace, Workspace::Layout, "nothing opened");
    let doc = s.lock().unwrap().doc().document.clone();
    let same = |f: &&samples::File| {
        let file = flatcraft_core::project::Archive::from_bytes(f.bytes).unwrap();
        file.project["notes"].as_str().unwrap_or("") == doc.notes
            && file.project["objects"].as_array().unwrap().len() == doc.objects.len()
    };
    let found: Vec<_> = samples::all().flat_map(|x| x.files).filter(same).collect();
    assert_eq!(found.len(), 1);
    found[0].id
}

fn back_home(h: &mut AppHarness) {
    app_mut(h).ui.workspace = Workspace::Home;
    wait_for_source_check(h);
}

// ---------------------------------------------------------------- the lists

#[test]
fn the_rows_show_what_was_decided() {
    let cards = |row: &Row| -> Vec<(&str, &str)> {
        row.samples.iter().map(|x| (x.title, x.sentence)).collect()
    };
    assert_eq!(ROWS.map(|r| r.title), ["To cut", "To draw with a pen"]);
    assert_eq!(
        cards(&ROWS[CUT]),
        [
            (
                "Make something",
                "Ringed planets, a rocket and a stencil headline - FlatCraft's best tricks on one mat. Ignition!"
            ),
            (
                "Space stickers",
                "24 stickers from out there. One of the UFOs has your missing sock."
            ),
            (
                "Eat, sleep, make, repeat",
                "The maker's day for a tote bag or a T-shirt. FlatCraft mirrors the cut for you."
            ),
            (
                "Tape labels",
                "Labels for tapes and cases. Rewinding with a pencil is still up to you."
            ),
            (
                "Disk labels",
                "Fresh labels for old floppy disks. I promise not to format anything."
            ),
            (
                "Workshop warning signs",
                "Hot, sharp, loud or still printing: tell people before they touch it. For a home workshop, not in place of certified signs."
            ),
            (
                "Kitchen jar labels",
                "Nine labels with pictures. Change the names to what is in your jars."
            ),
            (
                "Labels for parts boxes",
                "Every screw knows its place. Hold an M3 against the label to be sure."
            ),
            (
                "Folded paper star",
                "Sixteen leaves, some glue and a string. It looks like a lot more work than it is."
            ),
            (
                "Maker quotes",
                "Maker wisdom to stick on your toolbox, laptop or shirt. For iron-on, FlatCraft mirrors the cut for you."
            ),
        ]
    );
    assert_eq!(
        cards(&ROWS[PEN]),
        [
            (
                "The Isle of Kerf",
                "A treasure map drawn with a pen and labelled by hand. Change the names and it is your island."
            ),
            (
                "The Solar System",
                "Eight planets, one star and a lot of nothing in between, drawn like a plate from an old science book."
            ),
            (
                "Screws, Nuts and Holes",
                "Lay your screw on it and read which drill and key it needs."
            ),
            (
                "Wood Screws and Wall Plugs",
                "Which hole, which bit and which plug, before the wall finds out."
            ),
            (
                "3D Printing",
                "Holes, gaps, walls and temperatures, so the first print fits."
            ),
            (
                "The Cutting Plotter",
                "How the knife works and what a good test cut looks like."
            ),
            (
                "Stitches, Needles and Thread",
                "Eleven stitches in true size, and the needle that fits your cloth."
            ),
            (
                "Electronics for Now and Then",
                "Light up an LED, not the workshop."
            ),
        ]
    );
    for x in ROWS[PEN].samples {
        let choice: Vec<_> = x.files.iter().map(|f| f.choice).collect();
        assert_eq!(choice, ["A4", "A4 landscape", "Large"], "{}", x.title);
        assert!(x.files[0].id.ends_with("-a4"), "{}", x.title);
        assert!(x.files[1].id.ends_with("-a4-landscape"), "{}", x.title);
    }
    for x in ROWS[CUT].samples {
        let choice: Vec<_> = x.files.iter().map(|f| f.choice).collect();
        match x.title {
            "Tape labels" => assert_eq!(choice, ["Vinyl", "Paper and pen"]),
            _ => assert_eq!(choice, [""], "{}", x.title),
        }
    }
}

/// The hover cards name the size the design really has.
#[test]
fn the_hover_cards_say_the_true_size() {
    let mut wrong = Vec::new();
    for x in samples::all() {
        for f in x.files {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let mut st = s.lock().unwrap();
            flatcraft_engine::commands::project::open_bytes(&mut st, f.bytes, f.id).unwrap();
            let state = st
                .execute(
                    "document.state",
                    serde_json::json!({}),
                    flatcraft_engine::session::Origin::User,
                )
                .unwrap();
            let edge = |k: &str, pick: fn(f64, f64) -> f64| {
                let all = state["objects"].as_array().unwrap().iter();
                all.map(|o| o["bounds_mm"][k].as_f64().unwrap())
                    .reduce(pick)
                    .unwrap()
            };
            let (w, h) = (
                edge("x1", f64::max) - edge("x0", f64::min),
                edge("y1", f64::max) - edge("y0", f64::min),
            );
            let told = f.size.split_once(" mm").and_then(|t| t.0.split_once(" x "));
            // A pen drawing has the size its notes say: the paper it takes,
            // with the edge that is left free around the lines.
            let pen = f.choice == "Large" || f.choice.starts_with("A4");
            let edge = if pen { 16.5 } else { 1.0 };
            let near = |a: &str, b: f64| {
                a.parse::<f64>()
                    .is_ok_and(|a| a - b <= edge && b - a <= 1.0)
            };
            if pen {
                let notes = &st.doc().document.notes;
                assert!(
                    notes.contains(&format!("The drawing is {}.", f.size)),
                    "{}",
                    f.id
                );
            }
            if !told.is_some_and(|(a, b)| near(a, w) && near(b, h)) {
                wrong.push(format!("{}: {} is {w:.1} x {h:.1}", f.id, f.size));
            }
            for text in [x.choice_hint(f), x.hint()] {
                for part in ["Size: ", " mm", "\nSheet: ", "\nYou need: "] {
                    let part = &flatcraft::ui::groups::kept(part);
                    assert!(text.contains(part), "{}: no {part} in {text}", f.id);
                }
            }
            assert!(x.choice_hint(f).contains(f.size));
        }
    }
    assert!(wrong.is_empty(), "{wrong:#?}");
}

// ---------------------------------------------------------------- the rows

#[test]
fn the_arrows_move_the_row_and_are_dimmed_at_its_ends() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for width in [900.0, 1400.0] {
        let mut h = home(&dir, &s, width);
        for (row, other) in [(&ROWS[CUT], &ROWS[PEN]), (&ROWS[PEN], &ROWS[CUT])] {
            let rest = lefts(&h, other);
            let area = seen(&h, row);
            assert!(!arrow_on(&h, BACK, row) && arrow_on(&h, NEXT, row));
            let mut clicks = 0;
            while arrow_on(&h, NEXT, row) {
                let before = lefts(&h, row);
                press(&mut h, NEXT, row);
                let after = lefts(&h, row);
                assert!(after[0] < before[0] - 1.0, "{width}: the row did not move");
                assert!(arrow_on(&h, BACK, row));
                // What was cut off at the edge is now whole.
                let cut_off = (0..before.len())
                    .find(|&i| before[i] + CARD_MIN > area.right())
                    .unwrap();
                assert!(
                    after[cut_off] >= area.left() - 1.0,
                    "{width}: {cut_off} was skipped"
                );
                clicks += 1;
                assert!(clicks < 12);
            }
            let last = button(&h, row.samples.last().unwrap().title);
            assert!(
                (last.right() - area.right()).abs() < 1.0,
                "{width}: the end"
            );
            while arrow_on(&h, BACK, row) {
                press(&mut h, BACK, row);
            }
            assert!((lefts(&h, row)[0] - area.left()).abs() < 1.0);
            assert_eq!(lefts(&h, other), rest, "the other row stays");
        }
    }
}

#[test]
fn a_dimmed_arrow_says_why() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = home(&dir, &session(&dir), 1400.0);
    let row = &ROWS[PEN];
    let shows = |h: &AppHarness, text: &str| h.query_by_label(text).is_some();
    let at = |h: &AppHarness, arrow| button(h, &arrow_name(arrow, row.title)).center();
    let back = at(&h, BACK);
    hover(&mut h, back);
    assert!(shows(&h, BACK_WHY) && shows(&h, BACK_CARD));
    let next = at(&h, NEXT);
    hover(&mut h, next);
    assert!(shows(&h, NEXT_CARD) && !shows(&h, NEXT_WHY));
    while arrow_on(&h, NEXT, row) {
        press(&mut h, NEXT, row);
    }
    hover(&mut h, next);
    assert!(shows(&h, NEXT_WHY));
    // A click on a dimmed arrow opens nothing under it.
    click_at(&mut h, next);
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
}

/// A row of its own, with fewer cards than Home has.
#[test]
fn a_row_whose_cards_all_fit_has_no_arrows() {
    for (n, arrows) in [(3, 0), (4, 2)] {
        let mut h = egui_kittest::Harness::builder()
            .with_size([1000.0, 400.0])
            .with_context_setup(flatcraft::ui::fonts::install)
            .build_ui(move |ui| {
                let t = flatcraft::ui::theme::Tokens::light();
                flatcraft::ui::card_row::show(ui, &t, "Few", n, 200.0, 100.0, |ui, i, size| {
                    let (_, r) = ui.allocate_exact_size(size, egui::Sense::click());
                    let name = format!("Card {i}");
                    r.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, &name));
                    None
                });
            });
        // Nothing here waits for other work: a few frames settle the row.
        for _ in 0..4 {
            h.step();
        }
        let found = [BACK, NEXT]
            .iter()
            .filter(|a| h.query_by_label(&arrow_name(a, "Few")).is_some())
            .count();
        assert_eq!(found, arrows, "{n} cards");
        let last = h.get_by_label(&format!("Card {}", n - 1)).rect();
        assert_eq!(last.right() <= 1000.0, arrows == 0, "{n} cards");
    }
}

/// The second click comes while the row still moves for the first one: it
/// goes on from where that one leads, so the row ends with a card at its
/// left edge, as after two slow clicks.
#[test]
fn quick_clicks_on_an_arrow_move_the_row_by_whole_pages() {
    const WIDTH: f32 = 900.0;
    let lands = |clicks: &[&str], wait: usize| {
        let mut h = egui_kittest::Harness::builder()
            .with_size([WIDTH, 400.0])
            .with_step_dt(1.0 / 60.0)
            .with_context_setup(flatcraft::ui::fonts::install)
            .build_ui(move |ui| {
                let t = flatcraft::ui::theme::Tokens::light();
                flatcraft::ui::card_row::show(ui, &t, "Many", 12, 200.0, 100.0, |ui, i, size| {
                    let (_, r) = ui.allocate_exact_size(size, egui::Sense::click());
                    let name = format!("Card {i}");
                    r.widget_info(|| egui::WidgetInfo::labeled(Role::Button, true, &name));
                    None
                });
            });
        let steps = |h: &mut egui_kittest::Harness<'_>, n: usize| (0..n).for_each(|_| h.step());
        steps(&mut h, 4);
        let left = |h: &egui_kittest::Harness<'_>| h.get_by_label("Card 0").rect().left();
        let start = left(&h);
        for arrow in clicks {
            let at = h.get_by_label(&arrow_name(arrow, "Many")).rect().center();
            h.drag_at(at);
            h.step();
            h.drop_at(at);
            steps(&mut h, wait);
        }
        steps(&mut h, 60);
        start - left(&h)
    };
    for clicks in [
        &[NEXT, NEXT][..],
        &[NEXT, NEXT, NEXT],
        &[NEXT, BACK],
        &[NEXT, NEXT, BACK],
    ] {
        let slow = lands(clicks, 60);
        for wait in [1, 2, 5, 9] {
            let quick = lands(clicks, wait);
            assert!(
                (quick - slow).abs() < 0.5,
                "{clicks:?}, {wait} frames: {quick} and not {slow}"
            );
        }
    }
}

#[test]
fn the_row_and_the_page_follow_the_keyboard_focus() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A low window: the second row starts under its edge.
    let mut h = harness_sized(&dir, s, [900.0, 620.0], 60, |a| a);
    let mut names: Vec<String> = Vec::new();
    for row in &ROWS {
        for x in row.samples {
            names.push(x.title.into());
            if x.files.len() > 1 {
                names.extend(x.files.iter().map(|f| x.choice_title(f)));
            }
        }
    }
    let mut next = 0;
    for _ in 0..names.len() + 60 {
        h.key_press(egui::Key::Tab);
        h.run_plan();
        let Some(name) = names.get(next) else { break };
        if !focused(&h, name) {
            continue;
        }
        let r = button(&h, name);
        let left = button(&h, "New project").left();
        let right = button(&h, "Test patterns").right();
        assert!(
            r.left() >= left - 1.0 && r.right() <= right + 1.0,
            "{name} at {r:?} is out of the row, {left} to {right}"
        );
        assert!(
            r.top() > 130.0 && r.bottom() <= 620.0,
            "{name} at {r:?} is out of the page"
        );
        next += 1;
    }
    assert_eq!(next, names.len(), "Tab reached {:?}", &names[..next]);
}

#[test]
fn the_wheel_scrolls_the_page_and_sideways_the_row() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = harness_sized(&dir, session(&dir), [1400.0, 700.0], 60, |a| a);
    let row = &ROWS[CUT];
    let at = button(&h, row.samples[1].title).center_top() + egui::vec2(0.0, 40.0);
    let none = egui::Modifiers::NONE;
    let place = |h: &AppHarness| button(h, row.samples[0].title).min;
    let start = place(&h);
    wheel(&mut h, at, egui::vec2(0.0, -60.0), none);
    let down = place(&h);
    assert_eq!(down.x, start.x, "the wheel leaves the row alone");
    assert!((start.y - down.y - 60.0).abs() < 2.0, "the page moved");
    wheel(&mut h, at, egui::vec2(-90.0, 0.0), none);
    let side = place(&h);
    assert_eq!(side.y, down.y, "sideways leaves the page alone");
    assert!((down.x - side.x - 90.0).abs() < 2.0, "the row moved");
    // Shift turns the wheel of a mouse sideways.
    wheel(&mut h, at, egui::vec2(0.0, -50.0), egui::Modifiers::SHIFT);
    let shift = place(&h);
    assert_eq!(shift.y, down.y);
    assert!((side.x - shift.x - 50.0).abs() < 2.0, "{side:?} {shift:?}");
}

/// The border of the card with the keyboard focus stands out from the page
/// around it in both themes (WCAG 1.4.11: 3 to 1).
#[test]
fn the_border_of_the_focused_card_is_easy_to_see() {
    for theme in [Theme::Light, Theme::Dark] {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        s.lock().unwrap().prefs.theme = theme;
        let mut h = home(&dir, &s, 1400.0);
        h.get_by_role_and_label(Role::Button, "Space stickers")
            .focus();
        h.run_plan();
        let card = button(&h, "Space stickers");
        let border = painted(&h).into_iter().find_map(|s| match s {
            egui::Shape::Rect(r) if r.rect == card => Some(r.stroke.color),
            _ => None,
        });
        let rgb = |c: egui::Color32| [c.r(), c.g(), c.b()];
        let seen = flatcraft_core::colour::contrast_ratio(
            rgb(border.expect("the frame of the card")),
            rgb(app(&h).tokens.bg),
        );
        assert!(seen >= 3.0, "{theme:?}: {seen:.2}");
    }
}

// ---------------------------------------------------------------- opening

#[test]
fn a_card_that_is_cut_off_opens_with_one_click() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = home(&dir, &s, 1400.0);
    for row in &ROWS {
        let area = seen(&h, row);
        let cut_off = row
            .samples
            .iter()
            .find(|x| button(&h, x.title).right() > area.right() + 1.0)
            .unwrap();
        let card = button(&h, cut_off.title);
        assert!(area.right() - card.left() > metrics::SPACE_24, "it shows");
        // Beside the arrow, in the picture.
        let at = egui::pos2(
            area.right() - metrics::SPACE_24,
            card.top() + metrics::SPACE_24,
        );
        click_at(&mut h, at);
        assert_eq!(opened(&mut h, &s), cut_off.files[0].id);
        back_home(&mut h);
    }
}

#[test]
fn the_choice_on_a_card_opens_with_the_mouse() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = home(&dir, &s, 1400.0);
    let kerf = &ROWS[PEN].samples[0];
    let at = button(&h, kerf.title).center_top() + egui::vec2(0.0, 60.0);
    click_at(&mut h, at);
    assert_eq!(opened(&mut h, &s), "isle-of-kerf-a4", "the picture");
    back_home(&mut h);
    for (title, id) in [
        ("The Isle of Kerf, A4", "isle-of-kerf-a4"),
        (
            "The Isle of Kerf, A4 landscape",
            "isle-of-kerf-a4-landscape",
        ),
        ("The Isle of Kerf, Large", "isle-of-kerf"),
    ] {
        let at = button(&h, title).center();
        click_at(&mut h, at);
        assert_eq!(opened(&mut h, &s), id);
        back_home(&mut h);
    }
    press(&mut h, NEXT, &ROWS[CUT]);
    for (title, id) in [
        ("Tape labels", "tape-labels-vinyl"),
        ("Tape labels, Vinyl", "tape-labels-vinyl"),
        ("Tape labels, Paper and pen", "tape-labels-paper"),
    ] {
        let r = button(&h, title);
        click_at(&mut h, r.center_top() + egui::vec2(0.0, 8.0));
        assert_eq!(opened(&mut h, &s), id);
        back_home(&mut h);
    }
}

#[test]
fn the_choice_on_a_card_opens_with_the_keyboard() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for (title, id) in [
        ("The Solar System", "solar-system-a4"),
        (
            "The Solar System, A4 landscape",
            "solar-system-a4-landscape",
        ),
        ("The Solar System, Large", "solar-system"),
        ("Tape labels", "tape-labels-vinyl"),
        ("Tape labels, Paper and pen", "tape-labels-paper"),
    ] {
        let mut h = home(&dir, &s, 1400.0);
        for _ in 0..80 {
            if focused(&h, title) {
                break;
            }
            h.key_press(egui::Key::Tab);
            h.run_plan();
        }
        assert!(focused(&h, title), "Tab reaches {title}");
        h.key_press(egui::Key::Enter);
        assert_eq!(opened(&mut h, &s), id, "{title}");
    }
}

/// Every card says "Open" at its foot: before the choice, or as a button of
/// its own, which takes no stop of the Tab key beside its card.
#[test]
fn every_card_says_open_at_its_foot() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut h = home(&dir, &s, 1400.0);
    for x in ROWS[CUT].samples {
        let area = seen(&h, &ROWS[CUT]);
        while button(&h, x.title).right() > area.right() + 1.0 {
            press(&mut h, NEXT, &ROWS[CUT]);
        }
        let card = button(&h, x.title);
        let words = placed_texts(&h).into_iter();
        let open = words
            .filter(|(text, at)| text == samples::OPEN && card.contains_rect(*at))
            .map(|(_, at)| at);
        let open: Vec<_> = open.collect();
        assert_eq!(open.len(), 1, "{}", x.title);
        assert!(card.bottom() - open[0].bottom() < metrics::SPACE_24);
        if x.files.len() > 1 {
            let first = button(&h, &x.choice_title(&x.files[0]));
            assert!(open[0].right() < first.left());
            continue;
        }
        let at = button(&h, &samples::open_name(x)).center();
        click_at(&mut h, at);
        assert_eq!(opened(&mut h, &s), x.files[0].id);
        back_home(&mut h);
    }
    let mut h = home(&dir, &s, 1400.0);
    for _ in 0..80 {
        if focused(&h, "Make something") {
            break;
        }
        h.key_press(egui::Key::Tab);
        h.run_plan();
    }
    h.key_press(egui::Key::Tab);
    h.run_plan();
    assert!(focused(&h, "Space stickers"));
}

/// Eight cards have a button "A4": a screen reader says of which.
#[test]
fn every_button_has_a_name_of_its_own() {
    let dir = tempfile::tempdir().unwrap();
    let h = home(&dir, &session(&dir), 1400.0);
    for x in samples::all() {
        button(&h, x.title);
        for f in x.files.iter().filter(|_| x.files.len() > 1) {
            let name = format!("{}, {}", x.title, f.choice);
            button(&h, &name);
            assert!(h.query_by_role_and_label(Role::Button, f.choice).is_none());
        }
    }
    let texts = painted_texts(&h);
    for shown in ["A4", "A4 landscape", "Large"] {
        assert!(texts.iter().any(|t| t == shown), "{shown} is on the card");
    }
}

/// Somebody starts FlatCraft for the first time: nothing under Recent, both
/// rows show, and a click opens a sample.
#[test]
fn a_new_user_sees_both_rows() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    assert!(s.lock().unwrap().prefs.recent_projects.is_empty());
    let mut h = home(&dir, &s, 1400.0);
    assert_eq!(app(&h).ui.workspace, Workspace::Home);
    let recent = h.get_by_label("No recent projects yet. Save one and it shows up here.");
    let mut above = recent.rect().bottom();
    for row in &ROWS {
        let title = h.get_by_label(&row.title.to_uppercase()).rect();
        let card = button(&h, row.samples[0].title);
        assert!(above < title.top() && title.bottom() < card.top());
        // "To cut" under the recent projects could mean what waits to be cut.
        let note = h.get_by_label(row.note).rect();
        assert!(note.left() > title.right() && title.y_range().contains(note.center().y));
        assert!(card.bottom() <= 1200.0);
        above = card.bottom();
    }
    let title = h.get_by_label(&ROWS[PEN].title.to_uppercase()).rect();
    hover(&mut h, title.center());
    h.get_by_label(&flatcraft::ui::groups::full(ROWS[PEN].hint));
    let at = button(&h, "Make something").center();
    click_at(&mut h, at);
    assert_eq!(opened(&mut h, &s), "make-something");
    assert_eq!(s.lock().unwrap().docs.len(), 1);
    // The sample is no recent project until it is saved.
    assert!(s.lock().unwrap().prefs.recent_projects.is_empty());
}

// ---------------------------------------------------------------- pictures

/// Scrolling draws no picture again, and each is no larger than its place
/// on a sharp screen.
#[test]
fn the_pictures_are_made_once_and_small() {
    let dir = tempfile::tempdir().unwrap();
    let mut h = home(&dir, &session(&dir), 1400.0);
    let pictures = |h: &AppHarness| -> Vec<(egui::TextureId, [usize; 2])> {
        samples::all()
            .map(
                |x| match &app(h).ui.home.thumbs[&samples::picture_id(x)].1 {
                    Thumb::Ready(tex) => (tex.id(), tex.resolution()),
                    other => panic!("{}: {other:?}", x.title),
                },
            )
            .collect()
    };
    let before = pictures(&h);
    assert_eq!(before.len(), 18);
    for (_, [w, high]) in &before {
        assert_eq!(*w.max(high), samples::PICTURE_PX);
    }
    let textures = h.ctx.tex_manager().read().num_allocated();
    for row in &ROWS {
        while arrow_on(&h, NEXT, row) {
            press(&mut h, NEXT, row);
        }
    }
    assert_eq!(pictures(&h), before);
    // Two more at most: the arrows, dimmed and not.
    assert!(h.ctx.tex_manager().read().num_allocated() <= textures + 2);
}

/// A hover card lies on its own card: not on another one, and not on the
/// buttons of the choice.
#[test]
fn a_hover_card_covers_no_other_card_and_no_choice() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    for width in [900.0, 1000.0, 1400.0] {
        let mut h = home(&dir, &s, width);
        for (r, row) in ROWS.iter().enumerate() {
            for x in row.samples {
                let area = seen(&h, row);
                while button(&h, x.title).right() > area.right() + 1.0 {
                    press(&mut h, NEXT, row);
                }
                let own = button(&h, x.title);
                hover(&mut h, own.center_top() + egui::vec2(0.0, 30.0));
                let tip = h
                    .get_by_label(&flatcraft::ui::groups::full(&x.hint()))
                    .rect();
                assert!(
                    tip.left() >= own.left() && tip.right() <= own.right(),
                    "{width}, {}: {tip:?} is wider than {own:?}",
                    x.title
                );
                if x.files.len() > 1 {
                    let choice = button(&h, &x.choice_title(&x.files[0]));
                    assert!(
                        tip.bottom() <= choice.top(),
                        "{width}, {}: {tip:?} covers the choice at {choice:?}",
                        x.title
                    );
                }
                if r == CUT {
                    let below = button(&h, ROWS[PEN].samples[0].title);
                    assert!(tip.bottom() <= below.top(), "{width}, {}", x.title);
                }
            }
        }
    }
}
