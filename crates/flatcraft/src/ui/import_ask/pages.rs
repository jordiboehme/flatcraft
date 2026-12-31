//! The pages of a file: the field that names them ("1-3, 7-8") and the
//! picture of each with its tick.

use crate::ui::groups::with_note;
use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, StrokeKind, TextureHandle, Ui, pos2, vec2};
use flatcraft_engine::import_look::PageLook;

use crate::ui::groups::card;
use crate::ui::metrics;
use crate::ui::theme::Tokens;

/// The pages next to each other.
pub const COLUMNS: usize = 4;
/// The box of a page's picture.
pub const BOX: egui::Vec2 = vec2(144.0, 112.0);
/// The room between two boxes.
pub const GAP: f32 = metrics::SPACE_16;
/// The line under a box.
const CAPTION: f32 = metrics::CONTROL;
/// A row of pages with the room to the next one.
pub const PITCH: f32 = BOX.y + CAPTION + metrics::SPACE_12;
/// The width of a row.
pub const ROW_W: f32 = BOX.x * COLUMNS as f32 + GAP * (COLUMNS - 1) as f32;
/// A tick box.
pub const TICK: f32 = metrics::ICON_COMPACT;
/// The most lines a reason has in its box; the hover card has all of it.
const REASON_LINES: usize = 4;

/// What the field says when it cannot be read at all.
pub const WRITE_LIKE: &str = "Write pages like 1-3, 7-8.";

/// The most letters the field takes. Every other page of the longest file
/// is about 5000.
pub const MAX_FIELD: usize = 10_000;
/// What the field says to more.
pub const TOO_LONG: &str = "That is too long. Write pages like 1-3, 7-8.";

/// The pages `text` names in a file of `count` pages, from 1, each once and
/// in their order, or what is wrong with it. An empty text names none.
pub fn parse_pages(text: &str, count: usize) -> Result<Vec<usize>, String> {
    if text.chars().nth(MAX_FIELD).is_some() {
        return Err(TOO_LONG.into());
    }
    let number = |text: &str| -> Result<usize, String> {
        let text = text.trim();
        if text.is_empty() || !text.bytes().all(|b| b.is_ascii_digit()) {
            return Err(WRITE_LIKE.into());
        }
        let digits = text.trim_start_matches('0');
        match digits.parse::<usize>() {
            _ if digits.is_empty() => Err("Pages count from 1.".into()),
            Ok(n) if n <= count => Ok(n),
            _ if count == 1 => Err("There is only page 1.".into()),
            _ => Err(format!("There are only {count} pages.")),
        }
    };
    let mut named = vec![false; count];
    // What a word processor makes of a hyphen.
    let text = text.replace(['\u{2013}', '\u{2014}', '\u{2212}'], "-");
    for part in text.split([',', ';']) {
        if part.trim().is_empty() {
            continue;
        }
        let (first, last) = match part.split_once('-') {
            Some((first, last)) => (number(first)?, number(last)?),
            None => (number(part)?, number(part)?),
        };
        if first > last {
            return Err(format!("Write {last}-{first}, the smaller page first."));
        }
        named[first - 1..last].fill(true);
    }
    Ok((1..=count).filter(|n| named[n - 1]).collect())
}

/// `pages`, from 1 and in their order, as the field shows them.
pub fn write_pages(pages: &[usize]) -> String {
    let runs = pages.chunk_by(|a, b| a + 1 == *b);
    let write = |run: &[usize]| match run {
        [one] => one.to_string(),
        [first, .., last] => format!("{first}-{last}"),
        [] => String::new(),
    };
    runs.map(write).collect::<Vec<_>>().join(", ")
}

/// Why a page cannot be picked: a few words, and the whole reason.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Why {
    pub short: String,
    pub reason: String,
}

impl Why {
    pub fn empty(only_pictures: bool) -> Self {
        let (short, reason) = match only_pictures {
            true => (
                "Only pictures on this page",
                "This page has only pictures and no lines to cut or draw. To use a picture, save it as a PNG or JPEG file and import that: I trace it into cut lines.",
            ),
            false => (
                "Empty page",
                "Nothing on this page can be cut or drawn, so there is nothing to import.",
            ),
        };
        Self {
            short: short.into(),
            reason: reason.into(),
        }
    }

    pub fn failed(reason: String) -> Self {
        Self {
            short: reason.clone(),
            reason,
        }
    }
}

/// The picture of a page.
#[derive(Clone, Default)]
pub enum Pic {
    #[default]
    None,
    /// The thread has it on its list, or draws it.
    Asked,
    Ready(TextureHandle),
    /// Drawing it broke off. The page can be imported all the same.
    Broken,
}

/// A page and whether it is picked.
pub struct Page {
    /// From 1.
    pub number: u32,
    pub size_mm: Option<[f64; 2]>,
    pub ticked: bool,
    /// It was ticked until its picture said why it cannot be picked. After a
    /// second look at the file it is again.
    pub(super) lost: bool,
    pub why: Option<Why>,
    pub pic: Pic,
    /// Width and height of all its lines, once its picture was there.
    pub drawn_mm: Option<[f64; 2]>,
}

impl Page {
    pub fn new(look: &PageLook) -> Self {
        let why = look.size_mm.as_ref().err().cloned().map(Why::failed);
        Self {
            number: look.page,
            size_mm: look.size_mm.as_ref().ok().copied(),
            ticked: why.is_none(),
            lost: false,
            why,
            pic: Pic::None,
            drawn_mm: None,
        }
    }

    /// Ticks it or not; one that cannot be picked is ticked once it can.
    pub(super) fn tick(&mut self, on: bool) {
        self.ticked = on && self.why.is_none();
        self.lost = on && self.why.is_some();
    }

    /// "60 x 80 mm".
    pub fn size(&self) -> Option<String> {
        let whole = |v: f64| match v {
            v if v >= 10.0 => format!("{v:.0}"),
            v => format!("{}", (v * 10.0).round() / 10.0),
        };
        let [w, h] = self.size_mm?;
        Some(format!("{} x {} mm", whole(w), whole(h)))
    }
}

/// The fills of a box, picked and not.
pub fn grounds(t: &Tokens) -> [Color32; 2] {
    [t.panel.lerp_to_gamma(t.accent_layout, 0.12), t.rail]
}

/// A tick box in `rect`.
pub fn tick(ui: &Ui, rect: Rect, on: bool, t: &Tokens) {
    let (fill, ink) = t.prepare_button();
    let painter = ui.painter();
    let radius = metrics::SPACE_4;
    if !on {
        let edge = Stroke::new(metrics::HAIRLINE, t.field_border);
        painter.rect(rect, radius, t.panel, edge, StrokeKind::Inside);
        return;
    }
    painter.rect_filled(rect, radius, fill);
    let at = |x: f32, y: f32| rect.min + rect.size() * vec2(x, y);
    let line = Stroke::new(1.75, ink);
    let (a, b, c) = (at(0.25, 0.53), at(0.43, 0.70), at(0.76, 0.32));
    painter.line_segment([a, b], line);
    painter.line_segment([b, c], line);
}

/// `size` as large as it goes in the middle of `room`.
pub fn fitted(room: Rect, size: egui::Vec2) -> Rect {
    let scale = (room.width() / size.x).min(room.height() / size.y);
    Rect::from_center_size(room.center(), size * scale)
}

/// Where the picture of a page of `size` lies in its box `rect`.
fn picture_rect(rect: Rect, size: egui::Vec2) -> Rect {
    fitted(rect.shrink(metrics::SPACE_8), size)
}

/// The longer side the picture of a page of `size_mm` is shown with, points.
pub fn longer_side(size_mm: [f64; 2]) -> f32 {
    let all = Rect::from_min_size(Pos2::ZERO, BOX);
    let size = size_mm.map(|v| v as f32);
    let r = picture_rect(all, vec2(size[0].max(0.01), size[1].max(0.01)));
    r.width().max(r.height())
}

/// The card of a page.
const PAGE_CARD: &str = "A click picks this page or leaves it out.\nA click with Shift picks all pages from the last click to this one.";
/// Added to it when FlatCraft could not draw the page.
const BROKEN_NOTE: &str =
    " Something went wrong while I drew its picture. You can still import it.";

/// How a page is shown.
pub struct Cell<'a> {
    /// Its name for a screen reader.
    pub name: &'a str,
    /// The keyboard is on it.
    pub marked: bool,
}

/// Draws `page` with its top left at `at`. True when it was clicked.
pub fn cell(ui: &mut Ui, at: Pos2, page: &Page, cell: &Cell<'_>, t: &Tokens) -> bool {
    let rect = Rect::from_min_size(at, BOX);
    let all = Rect::from_min_size(at, vec2(BOX.x, BOX.y + CAPTION));
    let can = page.why.is_none();
    // Not one Tab stop for each of hundreds of pages: the list has the
    // keyboard.
    let sense = if can { Sense::CLICK } else { Sense::HOVER };
    let r = ui.interact(all, ui.scope_id().with(("page", page.number)), sense);
    r.widget_info(|| {
        egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, can, page.ticked, cell.name)
    });
    let title = format!("Page {}", page.number);
    let mut what = match page.size() {
        Some(size) => with_note(PAGE_CARD, &format!(" It is {size}.")),
        None => "I cannot tell the size of this page.".into(),
    };
    if matches!(page.pic, Pic::Broken) && can {
        what = with_note(&what, BROKEN_NOTE);
    }
    card(
        &r,
        &title,
        &what,
        page.why.as_ref().map(|w| w.reason.as_str()),
        false,
    );

    let [on, off] = grounds(t);
    let painter = ui.painter();
    let (fill, edge) = match (page.ticked, r.hovered() && can) {
        (true, _) => (on, Stroke::new(metrics::SPACE_2, t.layout_ink)),
        (false, true) => (off, Stroke::new(metrics::HAIRLINE, t.field_border)),
        (false, false) => (off, Stroke::new(metrics::HAIRLINE, t.border)),
    };
    painter.rect(rect, t.radius, fill, edge, StrokeKind::Inside);
    if cell.marked {
        let ring = rect.expand(metrics::SPACE_4);
        let line = Stroke::new(metrics::SPACE_2, t.accent_layout);
        painter.rect_stroke(ring, t.radius, line, StrokeKind::Inside);
    }
    let say = |text: &str| {
        let mut job = egui::text::LayoutJob::simple(
            text.into(),
            metrics::secondary(),
            t.text_dim,
            BOX.x - 2.0 * metrics::SPACE_12,
        );
        job.wrap.max_rows = REASON_LINES;
        job.halign = egui::Align::Center;
        let galley = painter.layout_job(job);
        let top = rect.center().y - galley.size().y / 2.0;
        painter.galley(pos2(rect.center().x, top), galley, t.text_dim);
    };
    match (&page.why, &page.pic) {
        (Some(why), _) => say(&why.short),
        (None, Pic::Broken) => say("No picture"),
        (None, Pic::Ready(texture)) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let place = picture_rect(rect, texture.resolution_vec2());
            painter.image(texture.id(), place, uv, Color32::WHITE);
        }
        // The page as a sheet, until its picture is there.
        (None, _) => {
            let [w, h] = page.size_mm.unwrap_or([1.0, 1.0]).map(|v| v as f32);
            let place = picture_rect(rect, vec2(w.max(0.01), h.max(0.01)));
            let line = Stroke::new(metrics::HAIRLINE, t.border);
            painter.rect_stroke(place, 0.0, line, StrokeKind::Inside);
        }
    }
    if can {
        let corner = rect.min + vec2(metrics::SPACE_8, metrics::SPACE_8);
        let place = Rect::from_min_size(corner, vec2(TICK, TICK));
        tick(ui, place, page.ticked, t);
    }

    let mut job = egui::text::LayoutJob::default();
    let mut add = |text: &str, colour: Color32| {
        let format = egui::TextFormat::simple(metrics::secondary(), colour);
        job.append(text, 0.0, format);
    };
    add(&title, if can { t.text } else { t.text_dim });
    if let Some(size) = page.size() {
        add(&format!(" \u{b7} {size}"), t.text_dim);
    }
    job.wrap = egui::text::TextWrapping::truncate_at_width(BOX.x);
    let galley = painter.layout_job(job);
    let line = Rect::from_min_max(pos2(rect.left(), rect.bottom()), all.max);
    let place = Align2::LEFT_CENTER.align_size_within_rect(galley.size(), line);
    painter.galley(place.min, galley, t.text);
    r.clicked()
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_import::pdf::MAX_LISTED_PAGES;

    #[test]
    fn a_field_of_pages_is_read() {
        let ok = |text: &str| parse_pages(text, 8).unwrap();
        assert_eq!(ok("1-3, 7-8"), [1, 2, 3, 7, 8]);
        assert_eq!(ok("1-3,7"), [1, 2, 3, 7]);
        assert_eq!(ok(" 2 - 4 "), [2, 3, 4]);
        assert_eq!(ok("7, 2, 2, 1-3, 07"), [1, 2, 3, 7], "each once, in order");
        assert_eq!(ok("1\u{2013}3"), [1, 2, 3]);
        assert_eq!(ok("5; 6"), [5, 6]);
        assert_eq!(ok("3,"), [3], "while it is typed");
        assert_eq!(ok("8"), [8]);
        for none in ["", "  ", ","] {
            assert!(ok(none).is_empty());
        }
    }

    #[test]
    fn a_wrong_field_of_pages_says_why() {
        let why = |text: &str| parse_pages(text, 8).unwrap_err();
        assert_eq!(why("3-1"), "Write 1-3, the smaller page first.");
        assert_eq!(why("0"), "Pages count from 1.");
        assert_eq!(why("0-3"), "Pages count from 1.");
        assert_eq!(why("9"), "There are only 8 pages.");
        assert_eq!(why("1-99999999999999999999999"), "There are only 8 pages.");
        for text in ["1-", "-3", "a", "1 2", "1-2-3", "1.5", "+1"] {
            assert_eq!(why(text), WRITE_LIKE, "{text}");
        }
        assert_eq!(parse_pages("2", 1).unwrap_err(), "There is only page 1.");
    }

    #[test]
    fn a_field_has_a_longest_text() {
        let long = "1-2000,".repeat(20_000);
        assert_eq!(parse_pages(&long, 2000).unwrap_err(), TOO_LONG);
        // Whatever can be picked can be written: every other page.
        let every_other: Vec<usize> = (1..=MAX_LISTED_PAGES).step_by(2).collect();
        let text = write_pages(&every_other);
        assert!(text.len() < MAX_FIELD, "{}", text.len());
        assert_eq!(parse_pages(&text, MAX_LISTED_PAGES), Ok(every_other));
        let most = "1-2000,".repeat(MAX_FIELD / 7);
        assert_eq!(parse_pages(&most, 2000).unwrap().len(), 2000);
    }

    #[test]
    fn pages_are_written_as_they_are_read() {
        assert_eq!(write_pages(&[1, 2, 3, 7, 8]), "1-3, 7-8");
        assert_eq!(write_pages(&[1, 3, 5]), "1, 3, 5");
        assert_eq!(write_pages(&[]), "");
        for pages in [vec![4], vec![1, 2], vec![2, 4, 5, 6, 9]] {
            assert_eq!(parse_pages(&write_pages(&pages), 9), Ok(pages));
        }
    }
}
