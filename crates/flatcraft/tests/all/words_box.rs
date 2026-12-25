//! The Words box of the Text and the Handwriting section: as wide as the
//! panel, with room for a card, and it grows line by line.

use super::common::*;

use egui::{Event, Key, PointerButton, Rect, Shape, pos2};
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::inspector::{handwriting, text};
use flatcraft::ui::metrics;
use flatcraft_import::text::testing;
use serde_json::json;

const CARD: &str = "Dear Anna,\nhappy birthday to you!\nI hope your day is full of cake,\ngood friends and sunshine.\nWith love from all of the family,\nTom";

/// Lines of one word each.
fn lines(n: usize) -> String {
    let all: Vec<String> = (1..=n).map(|i| format!("line {i}")).collect();
    all.join("\n")
}

#[derive(Clone, Copy, Debug, PartialEq)]
enum Of {
    Handwriting,
    Text,
}

struct Desk {
    of: Of,
    _dir: tempfile::TempDir,
    h: AppHarness,
}

/// The section of a new handwriting, or of a text, with `words`.
fn desk(of: Of, height: f32, words: &str) -> Desk {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().set_fonts(testing::fixed_library());
    if of == Of::Text {
        let p = json!({ "text": if words.is_empty() { "Hi" } else { words }, "at": { "x": 50.0, "y": 40.0 } });
        let made =
            s.lock()
                .unwrap()
                .execute("object.text", p, flatcraft_engine::session::Origin::User);
        made.unwrap();
    }
    let mut h = harness_sized(&dir, s.clone(), [1400.0, height], 8, |a| a);
    to_layout(&mut h);
    if of == Of::Handwriting {
        let doc = s.lock().unwrap().doc().id();
        let drafts = &mut app_mut(&mut h).ui.prepare.handwriting.drafts;
        drafts.place(doc, [50.0, 60.0]);
    }
    settle(&mut h);
    let mut d = Desk { of, _dir: dir, h };
    if of == Of::Handwriting && !words.is_empty() {
        d.write(words);
    }
    d
}

impl Desk {
    fn node(&self, label: &str) -> Rect {
        let canvas = app(&self.h).ui.prepare.canvas_rect;
        let mut found = self
            .h
            .query_all_by_label(label)
            .filter(|n| n.rect().left() >= canvas.right() && n.rect().bottom() >= canvas.top());
        found.next().unwrap_or_else(|| panic!("{label}")).rect()
    }

    /// The box around the words, as painted.
    fn words_box(&self) -> Rect {
        let words = self.node(text::WORDS);
        let head = self.header();
        painted(&self.h)
            .into_iter()
            .filter_map(|s| match s {
                Shape::Rect(r) if r.stroke.width > 0.0 => Some(r.rect),
                _ => None,
            })
            .filter(|r| r.top() >= head.bottom() && r.intersects(words))
            .filter(|r| (r.width() - words.width()).abs() < 12.0)
            .min_by(|a, b| a.top().total_cmp(&b.top()))
            .expect("the box is painted")
    }

    /// Writes `words` in place of what is there.
    fn write(&mut self, words: &str) {
        self.h.get_by_label(text::WORDS).focus();
        self.h.step();
        self.h.key_press_modifiers(egui::Modifiers::COMMAND, Key::A);
        self.h.step();
        self.add(words);
    }

    fn add(&mut self, words: &str) {
        self.h.event(Event::Paste(words.into()));
        for _ in 0..12 {
            self.h.step();
        }
    }

    /// The rows the words take on the screen.
    fn rows(&self, words: &str) -> usize {
        let found = painted(&self.h).into_iter().find_map(|s| match s {
            Shape::Text(t) if t.galley.text() == words => Some(t.galley.rows.len()),
            _ => None,
        });
        found.expect("the words are painted")
    }

    fn line(&self) -> f32 {
        let body = egui::TextStyle::Body.resolve(&self.h.ctx.global_style());
        self.h.ctx.fonts_mut(|f| f.row_height(&body))
    }

    /// How many lines the box has room for.
    fn room(&self) -> f32 {
        let margins = 2.0 * metrics::FIELD_MARGIN.y;
        (self.words_box().height() - margins) / self.line()
    }

    fn has_room_for(&self, n: usize) {
        let room = self.room();
        assert!((room - n as f32).abs() < 0.15, "{room} lines, not {n}");
    }

    /// The header of the section goes from padding to padding.
    fn header(&self) -> Rect {
        self.node(match self.of {
            Of::Handwriting => handwriting::NAME,
            Of::Text => text::NAME,
        })
    }
}

fn near(a: f32, b: f32) -> bool {
    (a - b).abs() < 1.0
}

#[test]
fn the_box_is_as_wide_as_the_panel() {
    for of in [Of::Handwriting, Of::Text] {
        let mut d = desk(of, 900.0, "Hi");
        let first = d.header().width();
        assert!(near(first, 271.0), "{first}");
        for wider in [false, true] {
            if wider {
                // Pull the edge of the panel to the left.
                let edge = d.header().left() - metrics::PANEL_PAD_X;
                d.h.drag_at(pos2(edge, 500.0));
                d.h.step();
                d.h.hover_at(pos2(edge - 60.0, 500.0));
                d.h.step();
                d.h.drop_at(pos2(edge - 120.0, 500.0));
                settle(&mut d.h);
                assert!(d.header().width() > first + 50.0, "{of:?} wider");
            }
            let (all, words) = (d.header(), d.words_box());
            assert!(near(words.left(), all.left()), "{of:?}: {words:?} {all:?}");
            assert!(
                near(words.right(), all.right()),
                "{of:?}: {words:?} {all:?}"
            );
            // The label has the row above.
            let label = painted(&d.h).into_iter().find_map(|s| match s {
                Shape::Text(t) if t.galley.text() == text::WORDS => Some(t.visual_bounding_rect()),
                _ => None,
            });
            let label = label.expect("the label");
            assert!(label.bottom() <= words.top(), "{label:?} {words:?}");
            assert!(near(label.left(), all.left()));
            // The rows below stay as they were.
            let size = d.node("Line spacing");
            assert!(size.left() > all.left() + 60.0 && size.top() > words.bottom());
        }
    }
}

#[test]
fn a_card_shows_whole() {
    let d = desk(Of::Handwriting, 900.0, CARD);
    assert_eq!(d.rows(CARD), 6, "no line wraps");
    d.has_room_for(metrics::HANDWRITING_LINES);
    let (all, words) = (d.words_box(), d.node(text::WORDS));
    assert!(all.top() <= words.top() && words.bottom() <= all.bottom());
}

#[test]
fn it_grows_line_by_line_and_then_scrolls() {
    for (of, start) in [
        (Of::Handwriting, metrics::HANDWRITING_LINES),
        (Of::Text, metrics::TEXT_LINES),
    ] {
        let mut d = desk(of, 900.0, "");
        d.has_room_for(start);
        for n in [start, start + 1, 13, 14] {
            d.write(&lines(n));
            d.has_room_for(n);
        }
        for n in [15, 30] {
            d.write(&lines(n));
            d.has_room_for(metrics::WORDS_MAX_LINES);
            // The last line, where the cursor is, shows.
            let (all, words) = (d.words_box(), d.node(text::WORDS));
            assert!(words.height() > all.height(), "it scrolls");
            assert!(
                (words.bottom() - all.bottom()).abs() < 4.0,
                "{n}: {words:?} {all:?}"
            );
        }
        // And back.
        d.write("a");
        d.has_room_for(start);
    }
}

#[test]
fn a_selection_past_the_edge_scrolls() {
    let mut d = desk(Of::Handwriting, 900.0, &lines(30));
    let all = d.words_box();
    let before = d.node(text::WORDS).top();
    let button = |pos, pressed| Event::PointerButton {
        pos,
        button: PointerButton::Primary,
        pressed,
        modifiers: egui::Modifiers::NONE,
    };
    let from = pos2(all.left() + 30.0, all.center().y);
    d.h.event(Event::PointerMoved(from));
    d.h.event(button(from, true));
    d.h.step();
    for up in 0..12 {
        d.h.event(Event::PointerMoved(pos2(
            from.x,
            all.top() - 20.0 - up as f32,
        )));
        d.h.step();
    }
    let after = d.node(text::WORDS).top();
    d.h.event(button(pos2(from.x, all.top() - 30.0), false));
    d.h.step();
    assert!(after > before + 3.0 * d.line(), "{before} {after}");
}

#[test]
fn in_a_low_window_the_rows_below_stay_in_reach() {
    for n in [1, 30] {
        let d = desk(Of::Handwriting, 720.0, &lines(n));
        let words = d.words_box();
        // The panel goes from the ribbon to the foot of the window.
        let canvas = app(&d.h).ui.prepare.canvas_rect;
        assert!(
            words.height() <= canvas.height() / 3.0,
            "{words:?} {canvas:?}"
        );
        assert!(d.room() >= metrics::WORDS_MIN_LINES as f32 - 0.1);
        let go = d.node("Go to Prepare").top();
        for row in ["Size", handwriting::NEATNESS, handwriting::APPLY] {
            assert!(d.node(row).bottom() <= go, "{n}: {row} is under the foot");
        }
    }
}
