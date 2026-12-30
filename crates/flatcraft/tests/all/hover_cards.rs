//! Hover cards start with a short text and grow to the full one while the
//! pointer rests (`groups::card`), and the setting for it.

use crate::common;
use common::{AppHarness, RunPlan, app, harness, import_square, session, to_layout};

use egui::accesskit::{Role, Toggled};
use egui::{Pos2, Rect, Response, Sense, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::groups::{self, full, kept, parts, with_note};
use flatcraft::ui::settings_window::HOVER_CARDS;
use flatcraft::ui::tools::Setting;
use flatcraft::ui::{MIN_WINDOW, cut_bar, fonts, metrics, theme};
use flatcraft_engine::prefs::{HoverCards, Preferences};

const TITLE: &str = "Warp drive";
const SHORT: &str = "Takes the ship to the next star in one jump.";
const REST: &str = "Turn it off near a planet. Scotty needs a few minutes to warm it up, so press it before the others find you. The lights go dim for a moment.";
const WHY: &str = "The crystals are cracked. Buy new ones first.";
/// The time of one frame.
const DT: f32 = 0.1;

fn text() -> String {
    format!("{SHORT}\n{REST}")
}

type Draw = Box<dyn Fn(&mut egui::Ui)>;

/// A window with one widget and what shows its card.
struct Bench {
    at: Rect,
    enabled: bool,
    card: Box<dyn Fn(&Response)>,
    id: Option<egui::Id>,
    /// More to draw, with cards of its own.
    row: Option<Draw>,
}

type BenchHarness = Harness<'static, Bench>;

fn bench(at: Rect, enabled: bool, card: impl Fn(&Response) + 'static) -> BenchHarness {
    let mut h = Harness::builder()
        .with_size(MIN_WINDOW)
        .with_step_dt(DT)
        .with_context_setup(fonts::install)
        .build_ui_state(
            |ui, b: &mut Bench| {
                let r = ui
                    .add_enabled_ui(b.enabled, |ui| {
                        ui.interact(b.at, ui.scope_id().with("it"), Sense::click())
                    })
                    .inner;
                (b.card)(&r);
                b.id = Some(r.id);
                if let Some(row) = &b.row {
                    row(ui);
                }
            },
            Bench {
                at,
                enabled,
                card: Box::new(card),
                id: None,
                row: None,
            },
        );
    let t = theme::Tokens::for_theme(flatcraft_engine::prefs::Theme::Dark, None);
    theme::apply(&h.ctx, &t, false);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    h.step();
    h
}

fn middle() -> Rect {
    Rect::from_center_size(pos2(450.0, 200.0), vec2(120.0, 30.0))
}

/// The usual card, under its widget.
fn usual() -> BenchHarness {
    bench(middle(), true, |r| {
        groups::card(r, TITLE, &text(), None, false)
    })
}

fn steps(h: &mut BenchHarness, seconds: f32) {
    for _ in 0..(seconds / DT).round() as usize {
        h.step();
    }
}

/// Moves the pointer there and gives the card the frame it is measured in.
fn hover(h: &mut BenchHarness, at: Pos2) {
    h.hover_at(at);
    steps(h, 2.0 * DT);
}

/// Where the card is, while it is open.
fn card(h: &BenchHarness) -> Option<Rect> {
    let id = egui::Tooltip::tooltip_id(h.state().id?, 0);
    let layer = egui::LayerId::new(egui::Order::Tooltip, id);
    h.ctx
        .memory(|m| {
            m.areas()
                .visible_last_frame(&layer)
                .then(|| m.area_rect(id))
        })
        .flatten()
}

/// Every text on the screen.
fn drawn(h: &BenchHarness) -> Vec<(String, Pos2)> {
    fn add(s: &egui::Shape, out: &mut Vec<(String, Pos2)>) {
        match s {
            egui::Shape::Vec(v) => v.iter().for_each(|s| add(s, out)),
            egui::Shape::Text(t) => out.push((t.galley.text().to_string(), t.pos)),
            _ => {}
        }
    }
    let mut out = Vec::new();
    // output: what the last frame painted is the state to read
    h.output()
        .shapes
        .iter()
        .for_each(|c| add(&c.shape, &mut out));
    out
}

fn texts(h: &BenchHarness) -> Vec<String> {
    drawn(h).into_iter().map(|(t, _)| t).collect()
}

fn whole() -> String {
    format!("{SHORT} {REST}")
}

/// When the window wants its next frame.
fn next_frame(h: &BenchHarness) -> std::time::Duration {
    // output: the repaint delay is set again by every frame
    h.output().viewport_output[&egui::ViewportId::ROOT].repaint_delay
}

#[test]
fn a_text_has_two_parts() {
    assert_eq!(parts("One.\nTwo.\nThree."), ("One.", Some("Two.\nThree.")));
    assert_eq!(parts("One. Two."), ("One. Two.", None));
    assert_eq!(full("One.\nTwo."), "One. Two.");
    assert_eq!(full("One."), "One.");
}

/// Text put together at run time: its line breaks do not end the short part.
#[test]
fn line_breaks_of_facts_are_no_parts() {
    let facts = kept("Machine: Garage\nSize: 20 x 30 mm");
    assert_eq!(parts(&facts).1, None);
    assert_eq!(full(&facts), "Machine: Garage\nSize: 20 x 30 mm");
    assert_eq!(parts(&kept("One.\r\nTwo.")).1, None);
    // Before a text, they leave its parts alone.
    let led = kept("20 Dec\nWorked\n\n") + "One.\nTwo.";
    assert_eq!(parts(&led).1, Some("Two."));
    assert_eq!(full(&led), "20 Dec\nWorked\n\nOne. Two.");
    // A note shows with the short part.
    let noted = with_note("One.\nTwo.", "\n\nGarage is\ntoo narrow.");
    let (short, rest) = parts(&noted);
    assert_eq!(full(short), "One.\n\nGarage is\ntoo narrow.");
    assert!(rest.is_some_and(|r| r.ends_with("Two.")));
    assert_eq!(full(&noted), "One.\n\nGarage is\ntoo narrow.\n\nTwo.");
    let twice = with_note(&noted, "\n\nLast.");
    assert_eq!(
        full(&twice),
        "One.\n\nGarage is\ntoo narrow.\n\nLast.\n\nTwo."
    );
    assert_eq!(full(&with_note("One.", "\n\nNote.")), "One.\n\nNote.");
}

#[test]
fn a_card_starts_short_and_grows() {
    let mut h = usual();
    hover(&mut h, middle().center());
    steps(&mut h, 1.5);
    assert_eq!(texts(&h), [TITLE, SHORT]);
    let before = drawn(&h);
    let small = card(&h).unwrap();
    steps(&mut h, 0.6);
    assert_eq!(texts(&h), [TITLE, &whole()]);
    let large = card(&h).unwrap();
    // Only its lower edge moves.
    assert!(large.height() > small.height() + 20.0, "{small} {large}");
    assert_eq!(large.min, small.min);
    assert_eq!(large.width(), small.width());
    for (a, b) in before.iter().zip(drawn(&h)) {
        assert_eq!(a.1, b.1, "{}", a.0);
    }
}

#[test]
fn small_moves_keep_the_time_and_leaving_starts_it_again() {
    let mut h = usual();
    let at = middle().center();
    hover(&mut h, at);
    for i in 0..15 {
        h.hover_at(at + vec2((i % 4) as f32 * 3.0, 0.0));
        h.step();
    }
    assert_eq!(texts(&h), [TITLE, SHORT]);
    for i in 0..7 {
        h.hover_at(at - vec2((i % 4) as f32 * 3.0, 0.0));
        h.step();
    }
    assert_eq!(texts(&h), [TITLE, &whole()]);
    h.hover_at(pos2(5.0, 5.0));
    steps(&mut h, 0.2);
    assert!(texts(&h).is_empty());
    hover(&mut h, at);
    steps(&mut h, 1.5);
    assert_eq!(texts(&h), [TITLE, SHORT]);
    steps(&mut h, 0.6);
    assert_eq!(texts(&h), [TITLE, &whole()]);
}

/// One frame at the end of the time, and none before it.
#[test]
fn the_window_repaints_once_when_the_time_is_over() {
    let mut h = usual();
    hover(&mut h, middle().center());
    steps(&mut h, 0.5);
    for _ in 0..5 {
        h.step();
        let left = next_frame(&h).as_secs_f64();
        assert!(
            (0.5..=metrics::CARD_GROWS_AFTER_S).contains(&left),
            "{left}"
        );
    }
    steps(&mut h, 2.0);
    assert_eq!(texts(&h), [TITLE, &whole()]);
    assert_eq!(next_frame(&h), std::time::Duration::MAX);
}

#[test]
fn a_dimmed_thing_says_why_in_both_states() {
    let mut h = bench(middle(), false, |r| {
        groups::card(r, TITLE, &text(), Some(WHY), false)
    });
    hover(&mut h, middle().center());
    assert_eq!(texts(&h), [TITLE, WHY, SHORT]);
    steps(&mut h, 2.2);
    assert_eq!(texts(&h), [TITLE, WHY, &whole()]);
}

#[test]
fn a_text_without_a_rest_never_changes() {
    let mut h = bench(middle(), true, |r| {
        groups::card(r, TITLE, SHORT, None, false)
    });
    hover(&mut h, middle().center());
    h.step();
    let at = card(&h).unwrap();
    assert_eq!(next_frame(&h), std::time::Duration::MAX);
    steps(&mut h, 3.0);
    assert_eq!(texts(&h), [TITLE, SHORT]);
    assert_eq!(card(&h), Some(at));
}

#[test]
fn always_full_shows_all_at_once() {
    let mut h = usual();
    groups::set_always_full(&h.ctx, true);
    hover(&mut h, middle().center());
    assert_eq!(texts(&h), [TITLE, &whole()]);
}

#[test]
fn a_screen_reader_gets_the_full_text_at_once() {
    let mut h = usual();
    hover(&mut h, middle().center());
    assert_eq!(texts(&h), [TITLE, SHORT]);
    h.get_by_label(&whole());
}

/// A thing at every edge of the smallest window: its card is in the window
/// and off the thing, and stays where it is when it grows.
#[test]
fn a_card_at_an_edge_grows_in_the_window_and_off_its_thing() {
    let window = Rect::from_min_size(Pos2::ZERO, MIN_WINDOW.into());
    let size = vec2(90.0, 28.0);
    for x in [0.0, 0.5, 1.0] {
        for y in [0.0, 0.5, 0.8, 1.0] {
            let at = Rect::from_min_size(
                pos2(
                    x * (window.width() - size.x),
                    y * (window.height() - size.y),
                ),
                size,
            );
            for beside in [false, true] {
                for why in [None, Some(WHY)] {
                    let what = format!("{x} {y} beside {beside} {why:?}");
                    let mut h = bench(at, why.is_none(), move |r| {
                        groups::card(r, TITLE, &text(), why, beside)
                    });
                    hover(&mut h, at.center());
                    let small = card(&h).expect(&what);
                    steps(&mut h, 2.2);
                    let large = card(&h).expect(&what);
                    // One that begins above its thing is full from the start.
                    if large.top() < at.top() {
                        assert_eq!(large, small, "{what}");
                    } else {
                        assert!(large.height() > small.height(), "{what}");
                        assert_eq!(large.min, small.min, "{what}");
                    }
                    for r in [small, large] {
                        assert!(window.contains_rect(r), "{what}: {r}");
                        assert!(!r.intersects(at), "{what}: {r}");
                    }
                }
            }
        }
    }
}

/// Above its thing a short card would leave a gap or move its text when it
/// grows, so it has the full text at once.
#[test]
fn a_card_above_its_thing_shows_all_at_once() {
    let at = Rect::from_min_size(pos2(300.0, 570.0), vec2(90.0, 28.0));
    for why in [None, Some(WHY)] {
        let mut h = bench(at, why.is_none(), move |r| {
            groups::card(r, TITLE, &text(), why, false)
        });
        hover(&mut h, at.center());
        h.step();
        let all: Vec<String> = [Some(TITLE), why, Some(whole().as_str())]
            .into_iter()
            .flatten()
            .map(String::from)
            .collect();
        assert_eq!(texts(&h), all);
        let r = card(&h).unwrap();
        assert!(
            (at.top() - r.bottom() - metrics::SPACE_4).abs() < 1.5,
            "{r}"
        );
        // Nothing is to come.
        assert_eq!(next_frame(&h), std::time::Duration::MAX);
        let before = drawn(&h);
        steps(&mut h, 2.5);
        assert_eq!(drawn(&h), before);
        assert_eq!(card(&h), Some(r));
    }
}

/// The same above the pointer, on the canvas.
#[test]
fn a_card_above_the_pointer_shows_all_at_once() {
    let at = Rect::from_min_size(pos2(50.0, 50.0), vec2(800.0, 500.0));
    let mut h = bench(at, true, |r| {
        groups::card_at_pointer(r, TITLE, &text(), None, true)
    });
    hover(&mut h, pos2(400.0, 400.0));
    assert!(card(&h).unwrap().bottom() < 400.0);
    assert_eq!(texts(&h), [TITLE, &whole()]);
}

/// The card of a list row stands beside it, so the next row stays free.
#[test]
fn the_row_below_stays_free() {
    let row = Rect::from_min_size(pos2(200.0, 100.0), vec2(200.0, 28.0));
    let below = row.translate(vec2(0.0, 28.0));
    let mut h = bench(row, true, |r| groups::card(r, TITLE, &text(), None, true));
    hover(&mut h, row.center());
    for _ in 0..2 {
        assert!(!card(&h).unwrap().intersects(below));
        steps(&mut h, 2.2);
    }
}

/// On the canvas one widget has many cards: another handle is another
/// thing, and the card stays off the pointer.
#[test]
fn another_handle_starts_the_time_again() {
    let at = Rect::from_min_size(pos2(50.0, 50.0), vec2(800.0, 500.0));
    let mut h = bench(at, true, |r| {
        let Some(p) = r.hover_pos() else { return };
        let title = if p.x < 400.0 { "Left" } else { "Right" };
        groups::card_at_pointer(r, title, &text(), None, p.y < 200.0);
    });
    hover(&mut h, pos2(390.0, 300.0));
    steps(&mut h, 1.5);
    h.hover_at(pos2(410.0, 300.0));
    steps(&mut h, 1.0);
    assert_eq!(texts(&h), ["Right", SHORT]);
    steps(&mut h, 1.2);
    assert_eq!(texts(&h), ["Right", &whole()]);
    for p in [pos2(410.0, 540.0), pos2(845.0, 60.0), pos2(60.0, 300.0)] {
        hover(&mut h, p);
        for _ in 0..2 {
            let r = card(&h).unwrap();
            assert!(!r.contains(p), "{p}: {r}");
            assert!(h.ctx.content_rect().contains_rect(r), "{p}: {r}");
            steps(&mut h, 2.2);
        }
    }
}

/// It lies on its tile, so it does not grow over it: full from the start.
#[test]
fn a_card_in_a_tile_is_full_and_stays_in_its_width() {
    let tile = Rect::from_min_size(pos2(100.0, 100.0), vec2(240.0, 294.0));
    let mut h = bench(tile, true, |r| groups::card_inside(r, TITLE, &text()));
    hover(&mut h, tile.center());
    assert_eq!(texts(&h), [TITLE, &whole()]);
    let r = card(&h).unwrap();
    assert_eq!(r.min, tile.min + vec2(8.0, 8.0));
    assert!(r.right() <= tile.right() - 7.0, "{r}");
    h.step();
    assert_eq!(next_frame(&h), std::time::Duration::MAX);
    steps(&mut h, 2.2);
    assert_eq!(card(&h), Some(r));
}

/// egui takes a pointer a little outside a button for one on it. The card is
/// open there, so its time runs, too.
#[test]
fn the_time_runs_at_the_rim_of_a_thing() {
    let at = middle();
    for p in [
        at.left_center() - vec2(3.0, 0.0),
        at.right_center() + vec2(3.0, 0.0),
        at.center_top() - vec2(0.0, 3.0),
        at.center_bottom() + vec2(0.0, 3.0),
    ] {
        let mut h = usual();
        hover(&mut h, p);
        assert_eq!(texts(&h), [TITLE, SHORT], "{p}");
        steps(&mut h, 2.2);
        assert_eq!(texts(&h), [TITLE, &whole()], "{p}");
    }
}

/// The card of the plot in Materials keeps more room to the pointer, so the
/// points around it stay in sight.
#[test]
fn the_card_of_a_plot_stands_off_the_pointer() {
    let at = Rect::from_min_size(pos2(50.0, 50.0), vec2(800.0, 500.0));
    for t in [text(), SHORT.to_string()] {
        let mut h = bench(at, true, move |r| groups::card_on_plot(r, TITLE, &t));
        hover(&mut h, pos2(400.0, 200.0));
        assert_eq!(card(&h).unwrap().top(), 200.0 + metrics::SPACE_12);
    }
}

/// A button in the card (put a value back) does not move away from the
/// pointer that is on its way to it.
#[test]
fn a_button_in_a_card_holds_still_under_the_pointer() {
    let mut h = bench(middle(), true, |r| {
        groups::card_with(r, TITLE, &text(), |ui| {
            let _ = ui.button("Back to 5");
        })
    });
    hover(&mut h, middle().center());
    steps(&mut h, 0.3);
    let b = h.get_by_label("Back to 5").rect();
    h.hover_at(b.center());
    steps(&mut h, 3.0);
    assert_eq!(h.get_by_label("Back to 5").rect(), b);
    assert!(texts(&h).contains(&SHORT.to_string()));
    // Back on the thing the time starts again.
    h.hover_at(middle().center());
    steps(&mut h, 1.5);
    assert!(texts(&h).contains(&SHORT.to_string()));
    steps(&mut h, 0.7);
    assert!(texts(&h).contains(&whole()));
    assert!(
        card(&h)
            .unwrap()
            .contains(h.get_by_label("Back to 5").rect().max)
    );
}

// ---------------------------------------------------------------- the app

#[test]
fn the_two_examples_have_two_parts() {
    for t in [cut_bar::START_CARD, Setting::Keep.card()] {
        let (short, rest) = parts(t);
        assert!(short.split_whitespace().count() <= 25, "{short}");
        assert!(rest.is_some_and(|r| !r.contains('\n')), "{t}");
        assert!(full(t).split_whitespace().count() <= 60, "{t}");
    }
}

/// The short texts lose no warning and leave no word unexplained.
#[test]
fn the_two_examples_keep_what_matters() {
    let start = full(cut_bar::START_CARD);
    assert!(
        start.contains("Set the origin again before the next job."),
        "{start}"
    );
    let keep = full(Setting::Keep.card());
    assert!(
        keep.contains("The waste is what you pull off and throw away."),
        "{keep}"
    );
}

/// A name or a path from a disk may hold a line break. It ends no short part.
#[test]
fn a_line_break_in_a_name_ends_no_short_part() {
    use flatcraft::ui::{cut, home, save_offer};
    let odd = "Death\nStar.svg";
    let path = std::path::Path::new("plans").join(odd);
    for t in [
        cut::cut_selected_card(&[odd.to_string()]),
        save_offer::saves_into(&path),
        home::locate_card(odd, &path),
        flatcraft::ui::report::colour_card(&(odd.to_string(), None, 1)),
        flatcraft::ui::devices::add_card(odd),
        flatcraft::ui::manage_machines::row_card("Plotters", odd, None),
    ] {
        assert_eq!(parts(&t).1, None, "{t}");
        assert!(full(&t).contains(odd), "{t}");
    }
}

/// An empty note changes nothing, and the mark of a machine nobody has
/// tested yet is a note like the others.
#[test]
fn an_empty_note_adds_nothing() {
    assert_eq!(with_note(&text(), ""), text());
    assert_eq!(with_note(SHORT, ""), SHORT);
    let marked = flatcraft::ui::manage_machines::row_card("Plotters", "Cameo 2", Some("Odd\none."));
    assert_eq!(parts(&marked).1, None, "{marked}");
    assert!(full(&marked).ends_with("Untested: Odd\none."), "{marked}");
}

/// The state of a row shows with the short part of its card.
#[test]
fn a_changed_row_says_so_at_once() {
    use flatcraft::ui::inspector::blocks::{SourceValue, row_dimmed};
    let says = |changed| {
        let mut h = bench(middle(), true, move |_| {});
        h.state_mut().row = Some(Box::new(move |ui: &mut egui::Ui| {
            let source = SourceValue {
                label: "The machine".into(),
                value: "5".into(),
                changed,
                reset: flatcraft::ui::Action::Quit,
            };
            row_dimmed(ui, TITLE, &text(), None, Some(source), |ui| ui.label("7"));
        }));
        h.step();
        let at = h.get_by_label("7").rect().left_center() - vec2(60.0, 0.0);
        hover(&mut h, at);
        texts(&h).join("|")
    };
    let changed = says(true);
    assert!(
        changed.contains("Changed: The machine says 5."),
        "{changed}"
    );
    assert!(changed.contains(SHORT), "{changed}");
    assert!(!changed.contains("Scotty"), "{changed}");
    let same = says(false);
    assert!(
        same.contains("Unchanged: The machine says 5 too."),
        "{same}"
    );
    assert!(!same.contains("Scotty"), "{same}");
}

/// What the texts say of the time is what the cards do.
#[test]
fn the_texts_name_the_real_time() {
    use flatcraft::ui::settings_window::{HOVER_CARDS_CARD, SHORT_FIRST_SAYS};
    assert_eq!(metrics::CARD_GROWS_AFTER_S, 2.0, "change the texts, too");
    assert!(HOVER_CARDS_CARD.contains("the rest two seconds later"));
    assert!(SHORT_FIRST_SAYS.contains("for two more seconds"));
}

fn load(toml: &str) -> Preferences {
    let dir = tempfile::tempdir().unwrap();
    std::fs::write(dir.path().join("preferences.toml"), toml).unwrap();
    Preferences::load(dir.path())
}

#[test]
fn old_preferences_start_short() {
    let v010 = "theme = \"Dark\"\npanel_objects = \"collapsed\"\npanel_settings = \"open\"\npanel_cut = \"open\"\nribbon_pins = [\"zoom.fit\"]\n";
    let v050 = "theme = \"Light\"\nkeyboard_start = true\nribbon_pins = [\"text\", \"handwriting\"]\nribbon_pins_version = 1\nroll_start_gap_mm = 3.0\noffer_save = false\nhidden_tips = [\"job.test_cut\"]\n\n[jobs_list]\ndays = 20\n\n[snap]\non = false\n";
    for old in [v010, v050] {
        let p = load(old);
        assert_eq!(p.hover_cards, HoverCards::ShortFirst);
        // A value this version does not know resets nothing else.
        for odd in ["\"sideways\"", "3", "[1]"] {
            assert_eq!(load(&format!("hover_cards = {odd}\n{old}")), p, "{odd}");
        }
    }
    assert_eq!(Preferences::default().hover_cards, HoverCards::ShortFirst);
    let dir = tempfile::tempdir().unwrap();
    let p = Preferences {
        hover_cards: HoverCards::AlwaysFull,
        ..Preferences::default()
    };
    p.save(dir.path()).unwrap();
    assert_eq!(Preferences::load(dir.path()), p);
}

fn painted(h: &AppHarness, text: &str) -> bool {
    common::painted_texts(h).iter().any(|t| t == text)
}

/// The setting in the window, and what it does to a card at once.
#[test]
fn the_setting_changes_the_cards() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    import_square(&s);
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    h.ctx
        .global_style_mut(|st| st.interaction.tooltip_delay = 0.0);
    let (short, _) = parts(Setting::Keep.card());
    let all = full(Setting::Keep.card());
    let show = |h: &mut AppHarness| {
        let at = h.get_by_role_and_label(Role::ComboBox, "Keep").rect();
        h.hover_at(at.center());
        h.run_plan();
    };
    show(&mut h);
    assert!(painted(&h, short) && !painted(&h, &all));
    h.event(egui::Event::PointerGone);
    h.run_plan();
    for (choice, stored) in [
        ("Always full", HoverCards::AlwaysFull),
        ("Short first", HoverCards::ShortFirst),
    ] {
        for (role, name) in [
            (Role::Button, "Settings".to_string()),
            (Role::RadioButton, format!("{HOVER_CARDS}: {choice}")),
        ] {
            h.get_by_role_and_label(role, &name).click();
            h.run_plan();
        }
        let name = format!("{HOVER_CARDS}: {choice}");
        let on = h.get_by_role_and_label(Role::RadioButton, &name);
        assert_eq!(on.accesskit_node().data().toggled(), Some(Toggled::True));
        h.get_by_role_and_label(Role::Button, "OK").click();
        h.run_plan();
        assert!(!app(&h).ui.show_settings);
        assert_eq!(Preferences::load(dir.path()).hover_cards, stored);
        show(&mut h);
        let is_full = stored == HoverCards::AlwaysFull;
        assert_eq!(painted(&h, &all), is_full, "{choice}");
        assert_eq!(painted(&h, short), !is_full, "{choice}");
        h.event(egui::Event::PointerGone);
        h.run_plan();
    }
}

#[test]
fn search_finds_the_setting() {
    for q in ["hover", "tooltip", "hint card", "help hover"] {
        let hits = flatcraft::ui::settings_window::search(q);
        assert!(hits.iter().any(|r| r.id == "hover_cards"), "{q}");
    }
}
