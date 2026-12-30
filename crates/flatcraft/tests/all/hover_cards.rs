//! Hover cards start with a short text and grow to the full one while the
//! pointer rests (`groups::card`), and the setting for it.

use crate::common;
use common::{AppHarness, RunPlan, app, harness, import_square, session, to_layout};

use egui::accesskit::{Role, Toggled};
use egui::{Pos2, Rect, Response, Sense, pos2, vec2};
use egui_kittest::Harness;
use egui_kittest::kittest::{NodeT as _, Queryable as _};
use flatcraft::ui::groups::{self, full, kept, parts, with_note};
use flatcraft::ui::help::{self, Os};
use flatcraft::ui::settings_window::HOVER_CARDS;
use flatcraft::ui::tools::Setting;
use flatcraft::ui::{MIN_WINDOW, cut_bar, fonts, metrics, theme};
use flatcraft_engine::materials::{NO_PANEL_VALUE, panel_card};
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
fn drawn<S>(h: &Harness<'_, S>) -> Vec<(String, Pos2)> {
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

fn texts<S>(h: &Harness<'_, S>) -> Vec<String> {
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
    use flatcraft::ui::inspector::blocks::{JobSummary, job_line_card};
    use flatcraft::ui::{cut, home, rails::Dot, save_offer};
    let odd = "Death\nStar.svg";
    let path = std::path::Path::new("plans").join(odd);
    let job = JobSummary {
        plotter: odd.into(),
        plotter_short: None,
        material: odd.into(),
        mat: "Mat 12x12".into(),
        strategy: "Quality".into(),
        dot: Dot::Ready,
        selection: true,
        open: false,
    };
    for (t, rest) in [
        (cut::cut_selected_card(&[odd.to_string()]), true),
        (job_line_card(&job), true),
        (save_offer::saves_into(&path), false),
        (home::locate_card(odd, &path), false),
        (
            flatcraft::ui::report::colour_card(&(odd.to_string(), None, 1)),
            false,
        ),
        (flatcraft::ui::devices::add_card(odd), true),
        (flatcraft::ui::step_tool::last_in_card(odd), true),
        (flatcraft::ui::step_tool::keep_card(odd), true),
        (
            flatcraft::ui::manage_machines::row_card("Plotter over USB", odd, None),
            false,
        ),
    ] {
        assert_eq!(parts(&t).1.is_some(), rest, "{t}");
        assert!(full(parts(&t).0).contains(odd), "{t}");
    }
}

/// An empty note changes nothing.
#[test]
fn an_empty_note_adds_nothing() {
    assert_eq!(with_note(&text(), ""), text());
    assert_eq!(with_note(SHORT, ""), SHORT);
}

/// A line break in a note is no end of the short part, and it still shows.
#[test]
fn a_line_break_in_a_note_stays() {
    let card = with_note(&text(), " Odd\none.");
    assert!(parts(&card).0.contains("Odd") && parts(&card).0.contains("one."));
    assert!(
        full(&card).contains(&format!("{SHORT} Odd\none.")),
        "{card}"
    );
    assert!(full(&card).ends_with(REST), "{card}");
}

/// The mark of a machine nobody has tested yet shows at once, what it means
/// and what to do is the rest.
#[test]
fn the_mark_of_an_untested_machine_is_a_note() {
    use flatcraft::ui::devices::Untested;
    for mark in [Untested::Answers, Untested::SendOnly] {
        let card = flatcraft::ui::manage_machines::row_card("Plotter over USB", "Odd", Some(mark));
        let (now, rest) = parts(&card);
        assert_eq!(notes(&card), [" Untested."], "{card}");
        assert!(now.contains("change it."), "{card}");
        let rest = rest.unwrap_or_default();
        assert!(
            rest.contains(mark.nobody()) && rest.contains("test cut") != rest.contains("100 mm"),
            "{card}"
        );
    }
}

/// The cards that say what an "Untested" mark means use its own words, and
/// an HPGL cutter's say all of it.
#[test]
fn the_add_card_says_what_the_mark_says() {
    use flatcraft::ui::devices::{self as d, Untested};
    for mark in [Untested::Answers, Untested::SendOnly, Untested::Some] {
        assert!(mark.card().starts_with(mark.nobody()), "{mark:?}");
        let card = d::add_card_with("Odd", Some(mark), "");
        assert!(parts(&card).0.ends_with(mark.nobody()), "{card}");
        assert!(card.contains(mark.test()), "{card}");
        assert_eq!(card.contains(d::PANEL_SETS), mark == Untested::SendOnly);
        assert!(full(&card).contains("You can rename it."), "{card}");
    }
    let ch554 = d::pick_model_card(true);
    assert!(ch554.contains("USB mode is Printer") && ch554.contains("cutter's panel"));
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

/// A text of the engine has no parts: the last whole sentence that ends
/// within the limit ends the short one.
#[test]
fn a_text_of_the_engine_breaks_after_a_sentence() {
    use groups::by_sentence;
    let tail = "word ".repeat(25);
    let tail = tail.trim();
    // As short as it is, it stays as it is.
    for same in ["", "Cut it again. Then look.", "no full stop at all"] {
        assert_eq!(by_sentence(same), same);
    }
    // The last sentence that still fits, not the first.
    assert_eq!(
        by_sentence(&format!("One is short. Two is short too. Three {tail}.")),
        format!("One is short. Two is short too.\nThree {tail}.")
    );
    // A number, a short form and three dots end no sentence.
    assert_eq!(
        by_sentence(&format!("Keep 0.5 mm of room, e.g. Two cuts. Then {tail}.")),
        format!("Keep 0.5 mm of room, e.g. Two cuts.\nThen {tail}.")
    );
    assert_eq!(
        by_sentence(&format!("It is 0.5. Then {tail}.")),
        format!("It is 0.5.\nThen {tail}.")
    );
    let open = format!("Keep 0.5 mm, e.g. HTV, with Rate... in Jobs {tail}.");
    assert_eq!(by_sentence(&open), open);
    // Other ends, and a quotation behind one.
    assert_eq!(
        by_sentence(&format!("Did it cut? \"Yes\" {tail}.")),
        format!("Did it cut?\n\"Yes\" {tail}.")
    );
    // No full stop, or one that comes too late.
    let long = "word ".repeat(30);
    let long = long.trim();
    assert_eq!(by_sentence(long), long);
    let late = format!("{long}. Then stop.");
    assert_eq!(by_sentence(&late), late);
    // Exactly at the limit.
    assert_eq!(
        by_sentence(&format!("{tail}. Then stop.")),
        format!("{tail}.\nThen stop.")
    );
    // A version number and a sentence that starts with a digit.
    assert_eq!(
        by_sentence(&format!("Send it to v0.5.0. Then {tail}.")),
        format!("Send it to v0.5.0.\nThen {tail}.")
    );
    assert_eq!(
        by_sentence(&format!("Cut it. 2 cuts {tail}.")),
        format!("Cut it.\n2 cuts {tail}.")
    );
    // A line break behind a sentence ends it, whatever comes next, and
    // still shows. One in the middle of a sentence does not.
    let list = by_sentence(&format!("Look at this.\n- one {tail}."));
    assert_eq!(parts(&list).0, "Look at this.");
    assert_eq!(full(&list), format!("Look at this.\n- one {tail}."));
    let gap = by_sentence(&format!("Look at this.\n\nThen {tail}."));
    assert_eq!(parts(&gap).0, "Look at this.");
    assert_eq!(full(&gap), format!("Look at this.\n\nThen {tail}."));
    let open = format!("Look at\nthis {tail}.");
    assert_eq!(by_sentence(&open), kept(&open));
    // Its own line breaks end no short part of a short text.
    assert_eq!(
        by_sentence("One line.\nTwo lines."),
        kept("One line.\nTwo lines.")
    );
}

/// The most words of both parts of a card together. The short part has at
/// most [`groups::SHORT_WORDS`].
const BOTH_WORDS: usize = 60;

/// A word is what stands between two spaces.
fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The most words of one note: one short sentence about the state now. The
/// longest one says that the mat is not calibrated yet.
const NOTE_WORDS: usize = 20;

/// The most words of the short part and its notes together: what shows at
/// once.
const NOW_WORDS: usize = groups::SHORT_WORDS + NOTE_WORDS;

/// The most words of a card with the data of a material: its rest has the
/// tips and what the mat and the backing do.
const MATERIAL_WORDS: usize = 160;

/// The start of notes that are longer, as they hold data. The card they are
/// on may have more words at once too.
const LONG_NOTES: &[&str] = &[
    // Why the lines of an object are not cut: it names the object and its
    // outline, and the switch that changes it.
    "Nothing of this is cut.",
];

/// The notes of `text`, one by one.
fn notes(text: &str) -> Vec<&str> {
    text.split('\u{fdd0}')
        .skip(1)
        .map(|n| n.split('\u{fdd1}').next().unwrap_or(n))
        .collect()
}

/// The words of the short part of `text` and of both parts, without the
/// notes: they show at once, and [`NOTE_WORDS`] and [`NOW_WORDS`] count them.
fn counted(text: &str) -> (usize, usize) {
    let text = groups::without_notes(text);
    (words(parts(&text).0), words(&full(&text)))
}

/// What is too long in `text`, with the count and the limit.
fn too_long(text: &str) -> Option<String> {
    let (short, both) = counted(text);
    let limit = groups::SHORT_WORDS;
    if short > limit {
        return Some(format!("short part {short} words, at most {limit}: {text}"));
    }
    let limit = match text.starts_with(parts(flatcraft::ui::materials::PICKER_HINT).0) {
        true => MATERIAL_WORDS,
        false => BOTH_WORDS,
    };
    if both > limit {
        return Some(format!("{both} words, at most {limit}: {text}"));
    }
    let notes = notes(text);
    let named = |n: &&str| LONG_NOTES.iter().any(|l| n.trim_start().starts_with(l));
    if let Some(n) = (notes.iter()).find(|n| words(n) > NOTE_WORDS && !named(n)) {
        let n = words(n);
        return Some(format!("a note of {n} words, at most {NOTE_WORDS}: {text}"));
    }
    if notes.iter().any(named) {
        return None;
    }
    let now = words(parts(text).0);
    (now > NOW_WORDS).then(|| format!("{now} words at once, at most {NOW_WORDS}: {text}"))
}

/// The start of texts of the engine whose first sentence is longer than a
/// short part. Agents read these texts too, so their words stay.
const ENGINE_NO_REST: &[&str] = &[
    "Where the shapes of a merged outline touch",
    "Two 25 mm squares: the left one (the right one",
    "Adds a test pattern with the peel test only (two",
    "Sets the strategy of this document to Outlines last:",
    "Install the font, restart FlatCraft and reload the file,",
];

/// The start of texts of the engine with more words than a card has.
const ENGINE_LONG: &[&str] = &[
    "Both edges of such a thin strip lie inside",
    "Both edges of a part that is left out",
    "Where the shapes of a merged outline touch",
];

/// The start of long texts in the files of [`engine_texts`] that are no
/// cards: they are messages, which show on the screen as they are, or parts
/// of a longer text. The whole text is among the cards of a real report.
const ENGINE_NO_CARDS: &[&str] = &[
    " For an exact check, make a test pattern",
    " The Outlines last strategy cuts every outline",
    "Put the peel test (two {} squares",
    "do the squares peel off the backing cleanly",
];

/// Every text written out in the engine's report and in its help for a bad
/// cut, with `{}` where a value goes in: the hints and what the buttons do
/// show as cards.
fn engine_texts() -> Vec<String> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../flatcraft-engine/src");
    ["report.rs", "troubleshoot.rs"]
        .iter()
        .flat_map(|f| written(&std::fs::read_to_string(root.join(f)).unwrap()))
        .collect()
}

/// The hints and the texts of the buttons of real reports: the help for a
/// bad cut for every symptom on several jobs, a busy design, and every
/// warning of an import.
fn engine_cards() -> Vec<String> {
    use flatcraft_engine::job::JobInput;
    use flatcraft_engine::report::{self, Issue};
    use flatcraft_engine::session::Origin;
    use flatcraft_engine::troubleshoot::{Symptom, checklist};
    use flatcraft_import::{ImportWarning, dxf::LeftOut};
    use serde_json::json;
    let mut out = Vec::new();
    let of_issues = |out: &mut Vec<String>, issues: &[Issue]| {
        for i in issues {
            out.push(i.hint.clone());
            out.extend(i.fixes.iter().map(|f| f.description.clone()));
        }
    };
    let jobs: &[&[(&str, serde_json::Value)]] = &[
        &[],
        &[("job.set_strategy", json!({ "strategy": "outlines_last" }))],
        &[(
            "job.set_material",
            json!({ "id": "heat-transfer-vinyl-flock" }),
        )],
        &[("job.set_plotter", json!({ "id": "jinka-xl-pro-721" }))],
        &[("job.set_plotter", json!({ "id": "file-output-hpgl" }))],
        &[(
            "job.set_overrides",
            json!({ "speed": 9, "force": 30, "passes": 3 }),
        )],
        &[("steps.set", json!({ "id": 1, "tool": "pen" }))],
    ];
    for job in jobs {
        let dir = tempfile::tempdir().unwrap();
        let s = session(&dir);
        import_square(&s);
        let mut s = s.lock().unwrap();
        for (id, params) in *job {
            s.execute(id, params.clone(), Origin::User)
                .unwrap_or_else(|e| panic!("{id}: {e:?}"));
        }
        let input = JobInput::of(&s).unwrap();
        for symptom in Symptom::ALL {
            for it in checklist(&input, symptom, None).items {
                out.push(it.hint);
                out.extend(it.fixes.into_iter().map(|f| f.description));
            }
        }
    }
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut s = s.lock().unwrap();
    for (svg, keep) in [
        // Too small, a thin strip, a frame with a hole, far outside.
        ("<path d='M10 10h.2v.2h-.2z'/>", "pieces"),
        ("<path d='M20 10h30v.1h-30z'/>", "pieces"),
        (
            "<path fill-rule='evenodd' d='M60 10h30v30h-30z M70 20h10v10h-10z'/>",
            "stencil",
        ),
        ("<path d='M900 900h30v30h-30z'/>", "pieces"),
        ("<path d='M65 15h30v30h-30z'/>", "pieces"),
    ] {
        let svg = format!(
            "<svg xmlns='http://www.w3.org/2000/svg' width='1000mm' height='1000mm' viewBox='0 0 1000 1000'>{svg}</svg>"
        );
        let v = s
            .execute(
                "object.import_svg",
                json!({ "svg": svg, "name": "part" }),
                Origin::User,
            )
            .unwrap();
        let ids = json!([v["id"]]);
        s.execute(
            "object.set_keep",
            json!({ "ids": ids, "keep": keep }),
            Origin::User,
        )
        .unwrap_or_else(|e| panic!("keep: {e:?}"));
    }
    let found = report::check(&JobInput::of(&s).unwrap(), None).issues;
    assert!(found.len() > 3, "a busy design: {found:?}");
    of_issues(&mut out, &found);
    let warnings = [
        ImportWarning::ClipOrMaskIgnored { count: 2 },
        ImportWarning::ImagesSkipped { count: 2 },
        ImportWarning::NoPaths,
        ImportWarning::DashesUnusable { count: 2 },
        ImportWarning::TextSkipped,
        ImportWarning::LeftOut {
            what: LeftOut::Text,
            count: 2,
        },
    ];
    let found = report::svg_issues(flatcraft_core::document::ObjectId(1), "part", &warnings);
    assert_eq!(found.len(), warnings.len(), "one for each");
    of_issues(&mut out, &found);
    out
}

/// The texts of the engine that show as cards: a card breaks them after a
/// sentence, and only the ones named above are longer than a card of the
/// app. It looks at every text of the two files that write such texts and at
/// the cards of real reports, where values and other texts are put in.
#[test]
fn the_texts_of_the_engine_have_a_short_part() {
    use flatcraft_engine::{materials, patterns};
    let guide = patterns::GUIDE.iter().map(|g| g.look.to_string());
    let shown = engine_cards();
    assert!(shown.len() > 200, "{}", shown.len());
    let cards: Vec<String> = std::iter::once(materials::NO_NUMBERED_CAP.to_string())
        .chain(guide)
        .chain(shown)
        .collect();
    let (mut no_rest, mut long, mut no_cards) = (Vec::new(), Vec::new(), Vec::new());
    let written = engine_texts().into_iter().map(|t| (t, false));
    for (text, is_card) in written.chain(cards.into_iter().map(|t| (t, true))) {
        let (short, both) = counted(&groups::by_sentence(&text));
        assert_eq!(both, words(&text), "a word is lost: {text}");
        if short <= groups::SHORT_WORDS && both <= BOTH_WORDS {
            continue;
        }
        if ENGINE_NO_CARDS.iter().any(|n| text.starts_with(n)) {
            assert!(!is_card, "it is a card: {text}");
            no_cards.push(text);
            continue;
        }
        if short > groups::SHORT_WORDS {
            no_rest.push(text.clone());
        }
        if both > BOTH_WORDS {
            long.push(text);
        }
    }
    let mut wrong = Vec::new();
    for (what, found, named) in [
        ("no rest", no_rest, ENGINE_NO_REST),
        ("long", long, ENGINE_LONG),
        ("no card", no_cards, ENGINE_NO_CARDS),
    ] {
        for t in &found {
            if !named.iter().any(|n| t.starts_with(n)) {
                wrong.push(format!("{what}: {t}"));
            }
        }
        for n in named {
            if !found.iter().any(|t| t.starts_with(n)) {
                wrong.push(format!("{what}, not needed: {n}"));
            }
        }
    }
    wrong.sort();
    wrong.dedup();
    assert!(wrong.is_empty(), "{}", wrong.join("\n\n"));
}

/// Long texts that are no hover cards: the file and the start of each. They show on the
/// screen as they are, or they are the reason of a dimmed thing.
const NO_CARDS: &[(&str, &str)] = &[
    ("about.rs", "You want to make something that the very next"),
    (
        "blade_question.rs",
        "The tip of a blade trails a little behind",
    ),
    (
        "blade_question.rs",
        "FlatCraft knows no offset for a {angle_deg}° blade on",
    ),
    ("canvas.rs", "One of these objects is turned by an angle"),
    ("canvas.rs", "This object is turned by an angle that is"),
    (
        "canvas.rs",
        "Linked copies here are turned different ways and share",
    ),
    (
        "cut.rs",
        "FlatCraft hit an internal error while it planned this",
    ),
    ("cut.rs", "This machine writes a file for another app, and"),
    (
        "cut.rs",
        "This machine writes a file for other cutting software.",
    ),
    ("cut_bar.rs", "This step draws with a pen: it draws every"),
    (
        "cut_bar.rs",
        "The simulation shows what is kept and what is",
    ),
    (
        "cut_bar.rs",
        "FlatCraft sends no speed to this cutter, so it",
    ),
    ("cutview.rs", "Objects in front of it cover all of it,"),
    ("cutview.rs", "It has nothing to cut around: no filled area"),
    (
        "cutview.rs",
        "All of its filled shapes are thinner than {},",
    ),
    (
        "devices.rs",
        "Your machine {name} is this model already. This plotter",
    ),
    (
        "earlier/mod.rs",
        "Each group is mirrored in place when it is",
    ),
    (
        "export_dialog.rs",
        "These originals are greyed out by their outline, so",
    ),
    (
        "help.rs",
        "Close the panel, cancel the lasso, stop typing a",
    ),
    (
        "import_ask/pages.rs",
        "This page has only pictures and no lines to",
    ),
    (
        "inspector/handwriting.rs",
        "Made for a pen, but its step cuts with a blade. Move it into a step",
    ),
    (
        "inspector/handwriting.rs",
        "Made for a pen, but its step cuts with a blade. Click on the empty mat",
    ),
    (
        "inspector/job.rs",
        "No tips for this material, and no notes yet.",
    ),
    (
        "inspector/job.rs",
        "FlatCraft has no suggestion for this material on this",
    ),
    (
        "inspector/job.rs",
        "This step draws with a pen, at the pen's",
    ),
    (
        "inspector/job.rs",
        "This is the last step: the job ends after",
    ),
    (
        "inspector/object.rs",
        "A text is cut once around its letters, or",
    ),
    (
        "inspector/object.rs",
        "An outline is cut along its line, so there",
    ),
    (
        "jobs/again.rs",
        "This design had no project file when the job",
    ),
    (
        "jobs/again.rs",
        "This job was cut together from your cut list,",
    ),
    ("jobs/again.rs", "The project file of this job is not there"),
    (
        "jobs/again.rs",
        "To get its settings back, open a design in",
    ),
    ("jobs/bar.rs", "The start check of the picked job is still"),
    (
        "jobs/bar.rs",
        "The start check of the picked job is folded.",
    ),
    ("jobs/bar.rs", "The picked job waits for a folder to save"),
    ("jobs/panel.rs", "A job waits for you in this panel, so"),
    (
        "jobs/preview.rs",
        "The machine no longer has the mat this job",
    ),
    (
        "jobs/together.rs",
        "There is no room next to the earlier cuts.",
    ),
    (
        "jobs/together.rs",
        "There is no room next to the earlier cuts",
    ),
    (
        "jobs/tree.rs",
        "The Simulator only plays a job, so there is",
    ),
    (
        "journal/mod.rs",
        "This design had no project file when the job",
    ),
    (
        "journal/mod.rs",
        "This job was cut together from your cut list,",
    ),
    (
        "journal/mod.rs",
        "This job was run again from an earlier one,",
    ),
    ("keep_pick.rs", "A letter like O has a middle. Keep the"),
    ("long.rs", "Wait a moment: FlatCraft is still busy with the"),
    (
        "machines/tools.rs",
        "How steep the tip stands, counted from the material:",
    ),
    (
        "machines/uses.rs",
        "This preset does not fit any plotter FlatCraft knows:",
    ),
    (
        "manage_machines.rs",
        "Plug the plotter in and switch it on, then",
    ),
    (
        "materials_window/text.rs",
        "This machine cuts from its own app, so FlatCraft",
    ),
    (
        "materials_window/text.rs",
        "These numbers are for the {shown}, and this step",
    ),
    (
        "materials_window/text.rs",
        "This square was cut with another blade than the",
    ),
    ("mod.rs", "FlatCraft quits by itself when it is done. If"),
    (
        "outcome.rs",
        "Through in some places and into the backing in",
    ),
    (
        "prepare.rs",
        "You changed shapes inside it. FlatCraft keeps your changes",
    ),
    (
        "profiles_window.rs",
        "An export preset always writes a file for other",
    ),
    (
        "profiles_window.rs",
        "Your plotter steers the blade itself right now, and",
    ),
    (
        "profiles_window.rs",
        "Nobody has found out yet which speed unit this",
    ),
    (
        "profiles_window.rs",
        "The Jinka form has no command for the speed:",
    ),
    (
        "profiles_window.rs",
        "The blade offset is 0, so this preset is",
    ),
    (
        "profiles_window.rs",
        "With this on, an agent can start a USB",
    ),
    (
        "rated_step.rs",
        "This job was cut together from your cut list,",
    ),
    ("recall.rs", "A job of this design waits at its start"),
    ("recall.rs", "A job of this design waits in line, with"),
    ("recall.rs", "A job of this design waits for a folder,"),
    ("recall.rs", "An agent sent a job of this design that"),
    ("recall.rs", "A job with only a part of this design"),
    ("recall.rs", "This job runs as it did then, so other"),
    (
        "recall.rs",
        "The blade differs from your last good cut, and",
    ),
    ("recall.rs", "This job was cut together from your cut list,"),
    ("save_offer.rs", "This job was made from the design as it"),
    (
        "settings_handwriting.rs",
        "The built-in hand is not here. A .fchw file",
    ),
    (
        "settings_window.rs",
        "The new distance between objects is saved, but the",
    ),
    (
        "settings_window.rs",
        "machine plotter file output export cricut silhouette scanncut folder",
    ),
    (
        "settings_window.rs",
        "Auto opens a panel when the window is wide",
    ),
    (
        "settings_window.rs",
        "With --window you watch the agent work. An agent",
    ),
    (
        "switcher.rs",
        "Drop an SVG, PDF, Illustrator or DXF file, a",
    ),
    (
        "sysclip.rs",
        "The clipboard holds {found}. FlatCraft takes shapes (SVG or",
    ),
    (
        "sysclip.rs",
        "The clipboard holds shapes (SVG or PDF) with no",
    ),
    ("sysclip.rs", "The clipboard holds a file link to a file"),
    (
        "sysclip.rs",
        "What you picked is no longer on the clipboard:",
    ),
    (
        "text_edit.rs",
        "The Auto-copy group makes its copies from this text,",
    ),
    ("tools.rs", "You are picking what stays, and a fill would"),
    (
        "tools.rs",
        "Nothing can be planned yet: every object is hidden,",
    ),
];

/// The texts a file writes out, up to its unit tests, as the program reads
/// them.
fn written(src: &str) -> Vec<String> {
    let src = src.split("\n#[cfg(test)]\nmod ").next().unwrap();
    let mut out = Vec::new();
    let mut rest = src;
    while let Some(at) = rest.find(['"', '\'', '/']) {
        let here = &rest[at..];
        if here.starts_with("//") {
            rest = here.split_once('\n').map_or("", |(_, r)| r);
        } else if let Some(r) = here.strip_prefix('\'') {
            // A character, else a lifetime.
            let len = match r.strip_prefix('\\') {
                Some(r) => r[1..].find('\'').map(|n| n + 3),
                None => r.chars().next().map(char::len_utf8),
            };
            rest = match len {
                Some(n) if r[n..].starts_with('\'') => &r[n + 1..],
                _ => r,
            };
        } else if let Some(r) = here.strip_prefix('"') {
            let mut text = String::new();
            let mut chars = r.char_indices();
            let mut end = r.len();
            while let Some((i, c)) = chars.next() {
                match c {
                    '"' => {
                        end = i + 1;
                        break;
                    }
                    '\\' => match chars.next().map(|(_, c)| c) {
                        Some('n') => text.push('\n'),
                        // The text goes on in the next line.
                        Some('\n') => {
                            while chars.as_str().starts_with([' ', '\n']) {
                                chars.next();
                            }
                        }
                        Some(c) => text.push(c),
                        None => {}
                    },
                    c => text.push(c),
                }
            }
            out.push(text);
            rest = &r[end..];
        } else {
            rest = &here[1..];
        }
    }
    out
}

/// Every file of the window with its name under `src/ui`.
fn ui_files() -> Vec<(String, String)> {
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("src/ui");
    let mut dirs = vec![root.clone()];
    let mut out = Vec::new();
    while let Some(dir) = dirs.pop() {
        for f in std::fs::read_dir(dir).unwrap() {
            let f = f.unwrap().path();
            if f.is_dir() {
                dirs.push(f);
            } else if f.extension().is_some_and(|e| e == "rs") {
                let name = f.strip_prefix(&root).unwrap();
                let name = name.to_str().unwrap().replace('\\', "/");
                out.push((name, std::fs::read_to_string(&f).unwrap()));
            }
        }
    }
    out.sort();
    out
}

#[test]
fn the_guard_reads_the_texts_of_a_file() {
    let src = "// \"no\"\nconst A: &str = \"one\\ntwo \\\"x\\\"\";\nfn f<'a>(c: char) { c == '\"'; \"a \\\n    b\" }\n#[cfg(test)]\nmod t { \"no\" }";
    assert_eq!(written(src), ["one\ntwo \"x\"", "a b"]);
    let many = |n: usize| "word ".repeat(n);
    assert_eq!(too_long(&many(25)), None);
    assert!(too_long(&many(26)).unwrap().contains("26 words"));
    assert_eq!(too_long(&format!("{}\n{}", many(25), many(35))), None);
    assert!(too_long(&format!("{}\n{}", many(25), many(36))).is_some());
}

/// Every text written out in the window's files: the short part and the
/// whole keep their limits, or the file or the text is named above.
#[test]
fn no_card_is_too_long() {
    let mut wrong = Vec::new();
    let mut no_cards = std::collections::BTreeSet::new();
    let mut seen = 0;
    for (file, src) in ui_files() {
        for text in written(&src) {
            seen += 1;
            let Some(why) = too_long(&text) else {
                continue;
            };
            let named = |(f, start): &&(&str, &str)| *f == file && text.starts_with(start);
            if let Some(entry) = NO_CARDS.iter().find(named) {
                no_cards.insert(*entry);
            } else if !(text.starts_with('M') && text.ends_with(" Z")) {
                // Not the path of a drawing.
                wrong.push(format!("{file}: {why}"));
            }
        }
    }
    assert!(seen > 3000, "only {seen} texts read");
    assert!(
        wrong.is_empty(),
        "{}\n\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
    for s in NO_CARDS {
        assert!(no_cards.contains(s), "not needed any more: {s:?}");
    }
}

/// The cards of the window in many states, the closed ones included.
fn drawn_cards() -> std::collections::BTreeSet<(String, String)> {
    use flatcraft::ui::inspector::{
        auto_group, basic_shape, job, object, offset, pattern, shape, text,
    };
    use flatcraft::ui::settings_window::Page;
    use flatcraft::ui::{Workspace, cut};
    use flatcraft_engine::prefs::PanelUser;
    use flatcraft_engine::session::Origin;
    use serde_json::{Value, json};

    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let run = |id: &str, params: Value| -> Value {
        let mut s = s.lock().unwrap();
        s.execute(id, params, Origin::User)
            .unwrap_or_else(|e| panic!("{id}: {e:?}"))
    };
    let square = import_square(&s);
    let of = |v: Value| v["id"].as_u64().expect("an id");
    let words = of(run(
        "object.text",
        json!({ "text": "Red Dwarf", "at": { "x": 50.0, "y": 90.0 } }),
    ));
    let star = of(run("object.add_basic_shape", json!({ "kind": "star" })));
    let sheet = of(run("tools.test_patterns", json!({ "tests": ["peel"] })));
    let outline = run("object.offset", json!({ "ids": [star], "distance_mm": 3 }));
    let outline = outline["created"][0].as_u64().unwrap();
    let copy = run("object.copies", json!({ "id": square, "count": 1 }));
    let copy = copy["ids"][0].as_u64().unwrap();
    {
        let mut s = s.lock().unwrap();
        s.prefs.panel_settings = PanelUser::Open;
        s.prefs.panel_objects = PanelUser::Open;
        s.prefs.panel_cut = PanelUser::Open;
        for id in [
            object::CUT,
            object::POSITION,
            object::ARRANGE,
            object::SOURCE,
            object::HINTS,
            offset::OFFSET,
            pattern::TEST_PATTERN,
            basic_shape::SECTION,
            text::SECTION,
            shape::SHAPE,
            auto_group::SECTION,
            auto_group::COPY_SECTION,
            job::MACHINE,
            job::VALUES,
            job::ORDER,
            job::WEEDING,
            job::TIPS,
            job::ADVANCED,
            job::STEP,
            cut::DETAILS,
            cut::GUIDE_SECTION,
        ] {
            s.prefs.panel_sections.insert(id.into(), true);
        }
    }
    let mut h = common::harness_sized(&dir, s.clone(), [1500.0, 1400.0], 8, |a| a);
    let log = groups::log_cards(&h.ctx);
    to_layout(&mut h);
    let show = |h: &mut AppHarness| {
        h.run_plan();
        common::wait_for_workers(h);
        for t in texts(h) {
            assert!(!t.contains(['\u{fdd0}', '\u{fdd1}']), "a mark shows: {t:?}");
        }
    };
    for ids in [
        vec![],
        vec![square],
        vec![copy, square],
        vec![words],
        vec![star],
        vec![outline],
        vec![sheet],
        vec![square, words, star],
    ] {
        run("object.select", json!({ "ids": ids }));
        show(&mut h);
    }
    // The simulation of all of them takes long.
    let ids = [copy, words, star, outline];
    run("object.delete", json!({ "ids": ids }));
    run("object.select", json!({ "ids": [] }));
    run(
        "job.set_overrides",
        json!({ "speed": 4, "force": 12, "passes": 2 }),
    );
    run("job.set_weeding", json!({ "box": true }));
    run("steps.add", json!({ "name": "Pen lines", "tool": "pen" }));
    for workspace in [Workspace::Layout, Workspace::Prepare] {
        common::app_mut(&mut h).ui.workspace = workspace;
        for step in [1, 2] {
            run("steps.show", json!({ "id": step }));
            show(&mut h);
        }
    }
    run("steps.show", json!({ "id": 1 }));
    for machine in ["silhouette-cameo-4", "jinka-xl-pro-721", "file-output-hpgl"] {
        run("job.set_plotter", json!({ "id": machine }));
        for workspace in [Workspace::Layout, Workspace::Prepare] {
            common::app_mut(&mut h).ui.workspace = workspace;
            show(&mut h);
        }
    }
    run("job.set_plotter", json!({ "id": "jinka-xl-pro-721" }));
    run("job.set_media", json!({ "id": "roll" }));
    for workspace in [Workspace::Layout, Workspace::Prepare] {
        common::app_mut(&mut h).ui.workspace = workspace;
        show(&mut h);
    }
    h.get_by_role_and_label(Role::Button, "Settings").click();
    show(&mut h);
    for page in Page::ALL {
        h.get_by_role_and_label(Role::Tab, page.name()).click();
        show(&mut h);
    }
    let settings = h.query_all_by_role_and_label(Role::Button, "Cancel").last();
    settings.expect("Cancel of Settings").click();
    show(&mut h);
    for workspace in [
        Workspace::Home,
        Workspace::Jobs,
        Workspace::Journal,
        Workspace::Materials,
        Workspace::Machines,
    ] {
        common::app_mut(&mut h).ui.workspace = workspace;
        show(&mut h);
    }
    log.lock().unwrap().clone()
}

/// The cards the window puts together out of several texts or with names,
/// for every state a test window cannot reach.
fn cards_with_names() -> Vec<(&'static str, String)> {
    use flatcraft::ui::{Workspace, devices, jobs, materials, objects, samples, switcher};
    use flatcraft::ui::{manage_machines, profiles_window, simulate, step_tool};
    let mut out = vec![
        ("not graded", simulate::NOT_GRADED_CARD.to_string()),
        ("last blade", step_tool::last_in_card("60\u{b0} blade")),
        ("keep for the pen", step_tool::keep_card("Fineliner 0.4")),
        ("group row", objects::group_row_card()),
        ("object row", objects::object_row_card()),
        ("job again", jobs::again::run_card(None, false)),
        ("step again", jobs::again::run_card(None, true)),
        ("which cutter", devices::pick_model_card(false)),
        ("which cutter, CH554", devices::pick_model_card(true)),
        ("not on Linux", devices::not_connected_card(false)),
        ("one waits", switcher::marker_card(Workspace::Machines, 1)),
        ("more wait", switcher::marker_card(Workspace::Machines, 12)),
    ];
    for yes in [false, true] {
        let length = flatcraft_core::numexpr::Kind::Length;
        let offset = profiles_window::offset_card(yes);
        out.push(("offset", flatcraft::ui::calc::with_hint(&offset, length)));
        out.push(("knife", profiles_window::knife_card(yes)));
        out.push(("corners", profiles_window::corner_card(yes, false)));
        out.push(("corners, stored", profiles_window::corner_card(yes, true)));
    }
    for untested in [None, Some(false), Some(true)] {
        let untested = untested.map(devices::Untested::of);
        let name = "Skycut / Monoprice MakerCraft";
        out.push((
            "row",
            manage_machines::row_card("Plotter over USB", name, untested),
        ));
        let card = devices::add_card_with("Silhouette Cameo 4 Pro", untested, "");
        out.push(("add", card));
    }
    let skycut = devices::add_card_with(
        "Skycut / Monoprice MakerCraft",
        Some(devices::Untested::SendOnly),
        devices::SKYCUT_WIDER,
    );
    out.push(("add a Skycut", skycut));
    for backing in [false, true] {
        for values in [false, true] {
            let card = materials::test_cut_text("Oracal 651 Intermediate Vinyl", backing, values);
            out.push(("test cut", card));
        }
    }
    for sample in samples::ROWS.iter().flat_map(|r| r.samples) {
        out.push((sample.title, sample.hint()));
        out.extend(sample.files.iter().map(|f| (f.id, sample.choice_hint(f))));
    }
    out
}

/// The card of a material in the picker, for every built-in material on every
/// built-in plotter: the values and what to watch out for stand in its short
/// part. Its rest is the data of the material and may be longer than a card.
#[test]
fn every_material_card_has_a_short_part() {
    use flatcraft::ui::materials;
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let g = s.lock().unwrap();
    let warning = flatcraft_materials::resolved::clip_line("force", 40, 33);
    let mut seen = 0;
    let (mut longest, mut short) = ((0, String::new()), (0, String::new()));
    let mut wrong = Vec::new();
    for info in g.profiles.plotters().iter() {
        let p = g.profiles.plotter(&info.id).unwrap();
        for mut c in materials::cards(&g, Some(&p), None, &g.cut_log()) {
            // More than this plotter takes: no built-in one is, so here it is.
            if let Some(m) = &mut c.profile {
                m.clip = Some(warning.clone());
            }
            let text = materials::entry_text(&c);
            let (few, all) = counted(&text);
            seen += 1;
            short = short.max((few, format!("{} on {}: {text}", c.name, p.name)));
            longest = longest.max((all, format!("{} on {}: {text}", c.name, p.name)));
            let at_once = parts(&text).0;
            let hidden =
                !at_once.contains(&warning) || !at_once.contains(materials::NEVER_CUT_TEXT);
            let twice = text.matches(&warning).count() != 1;
            // As the picker shows it while it is the picked one.
            let picked = materials::picked_text(&c);
            let now = parts(&picked).0;
            let mirrored = text.contains(materials::MIRROR_TEXT);
            let hidden = hidden
                || !now.contains(&warning)
                || !now.contains(materials::NEVER_CUT_TEXT)
                || [at_once, now]
                    .iter()
                    .any(|t| t.contains(materials::MIRROR_NOW) != mirrored);
            let values = words(notes(&picked)[0]) - words(&c.name);
            let all = all.max(counted(&picked).1);
            longest = longest.max((all, format!("picked, {} on {}: {picked}", c.name, p.name)));
            if values > NOTE_WORDS {
                wrong.push(format!("a note of {values} words, {}: {picked}", p.name));
            }
            if all > MATERIAL_WORDS {
                wrong.push(format!("{all} words, {}: {picked}", p.name));
            }
            if few > groups::SHORT_WORDS || hidden || twice {
                wrong.push(format!("{few} words, {}: {text}", p.name));
            }
        }
    }
    println!("{seen} cards of materials");
    println!("longest short part: {short:?}\nlongest card: {longest:?}");
    assert!(seen > 100, "{seen}");
    assert!(wrong.is_empty(), "{}\n{}", wrong.len(), wrong[0]);
}

/// Every text of the tables, and every card the window puts together in many
/// states: names, numbers and states stand in them.
#[test]
fn no_card_put_together_is_too_long() {
    use flatcraft::ui::tools::{FIELD_CARDS, GROUPS, TOOLS};
    use flatcraft::ui::{calc, inspector::handwriting};
    use flatcraft_core::numexpr::Kind;
    let mut wrong = Vec::new();
    let mut longest = (0, 0);
    let mut check = |what: &str, text: &str| {
        let (short, both) = counted(text);
        longest = (longest.0.max(short), longest.1.max(both));
        if let Some(why) = too_long(text) {
            wrong.push(format!("{what}: {why}"));
        }
    };
    let settings = Setting::ALL.map(|s| (format!("{s:?}"), s.card(), s.number_kind()));
    // The table does not say which fields are numbers: each could be one.
    let fields = FIELD_CARDS
        .iter()
        .map(|(owner, key, card)| (format!("{owner} {key}"), *card, Some(Kind::Length)));
    for (name, card, number) in settings.into_iter().chain(fields) {
        check(&name, card);
        // As a number field shows it.
        if let Some(kind) = number {
            check(&name, &calc::with_hint(card, kind));
        }
    }
    for os in Os::ALL {
        check("Resize", &help::handle_card(os));
        check("Rotate", &help::rotate_card(os));
        check("Select", &help::select_card(os));
        check("Lasso", &help::lasso_card(os));
        check("Snap", &help::snap_card(os));
        check(
            "Angle",
            &calc::with_hint(&help::angle_card(os), Kind::Angle),
        );
    }
    for note in [handwriting::PEN_ONLY, handwriting::PEN_ONLY_ONE_STEP] {
        check(note, &handwriting::pen_note_card(note).expect("a card"));
    }
    for line in [NO_PANEL_VALUE, "Set on the panel: about 70 g."] {
        let (title, card) = panel_card(line);
        check(title, card);
    }
    for (title, text) in cards_with_names() {
        check(title, &text);
    }
    // On Linux it ends in the lines of the udev rule and a command, which
    // are longer than a card and cannot be shorter. Only its rest is: what
    // to do first stands in the short part.
    let linux = flatcraft::ui::devices::not_connected_card(true);
    assert!(counted(&linux).0 <= groups::SHORT_WORDS, "{linux}");
    assert!(
        parts(&linux)
            .0
            .ends_with("Plug the plotter in and switch it on."),
        "{linux}"
    );
    assert_eq!(
        parts(&linux).0,
        parts(&flatcraft::ui::devices::not_connected_card(false)).0
    );
    let drawn = drawn_cards();
    println!("{} cards drawn", drawn.len());
    for g in GROUPS {
        check(g.title, g.description);
    }
    for t in TOOLS {
        check(t.title, t.description);
    }
    for (title, text) in &drawn {
        check(title, text);
    }
    let mut now: Vec<_> = drawn
        .iter()
        .map(|(t, c)| (words(parts(c).0), t, c))
        .collect();
    now.sort();
    for (n, title, card) in now.iter().rev().take(40) {
        println!("at once {n}: {title}: {}", parts(card).0);
    }
    println!(
        "longest short part {}, longest card {}",
        longest.0, longest.1
    );
    assert!(drawn.len() > 300, "only {} cards", drawn.len());
    assert!(
        wrong.is_empty(),
        "{}\n\n{}",
        wrong.len(),
        wrong.join("\n\n")
    );
}

/// The marks around a note never show: not in the text for screen readers,
/// nor on the card, short or full.
#[test]
fn the_marks_of_a_note_never_show() {
    let marked = with_note(&with_note(&text(), " It is on."), " So is that.");
    assert_eq!(
        groups::without_notes(&marked).split_whitespace().count(),
        words(&text())
    );
    let plain = |t: &str| t.chars().all(|c| !('\u{fdd0}'..='\u{fdef}').contains(&c));
    assert!(!plain(&marked));
    assert!(plain(&full(&marked)), "{marked:?}");
    let mut h = bench(middle(), true, move |r| {
        groups::card(r, TITLE, &marked, None, false)
    });
    h.hover_at(middle().center());
    for _ in 0..12 {
        h.step();
        for t in texts(&h) {
            assert!(plain(&t), "{t:?}");
        }
    }
    assert!(
        texts(&h)
            .iter()
            .any(|t| t.contains("It is on. So is that."))
    );
}

/// A hint at the end of a text waits in the rest, unless all of it is short.
#[test]
fn a_hint_at_the_end_waits_in_the_rest() {
    let short = format!("{SHORT} Scotty says so.");
    assert_eq!(groups::with_more(SHORT, "Scotty says so."), short);
    let long = "word ".repeat(24);
    assert_eq!(
        parts(&groups::with_more(&long, "Scotty says so.")).1,
        Some("Scotty says so.")
    );
    assert_eq!(
        groups::with_more(&text(), "Scotty says so."),
        format!("{} Scotty says so.", text())
    );
}
