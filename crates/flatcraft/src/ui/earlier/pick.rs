//! "What is already cut on this sheet?": the jobs that may lie on a sheet
//! with a tick each, and the sheet with what is ticked beside them.

use std::collections::{BTreeMap, HashSet};
use std::path::Path;
use std::sync::Arc;
use std::time::Instant;

use egui::{Align, FocusDirection, Key, Layout, Modifiers, Rect, RichText, Sense, Ui, pos2, vec2};
use flatcraft_core::document::Tool;
use flatcraft_engine::cutlog::{self, CutLog, JobEnd};
use flatcraft_engine::earlier::{Look, Offer};
use flatcraft_engine::journal;
use jiff::Timestamp;
use jiff::tz::TimeZone;

use super::{Drawn, Place, Task, Worker};
use crate::ui::canvas::{self, CanvasView, PaintedFills};
use crate::ui::dialog::{self, Dialog, Kind};
use crate::ui::groups::card;
use crate::ui::inspector::blocks;
use crate::ui::job_picture::RowPictures;
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;
use crate::ui::{jobs, metrics};

pub const TITLE: &str = "What is already cut on this sheet?";
pub const PUT_BACK: &str =
    "Put the sheet back on the mat exactly where it was. FlatCraft can't see it.";
pub const NONE: &str = "None";
pub const NONE_CARD: &str =
    "Unticks all jobs. Nothing counts before you press the button on the right.";
pub const NONE_WHY: &str = "No job is ticked.";
pub const USE_CARD: &str = "Ticks these jobs for this sheet. When the design lies on one of them, it moves to the nearest free spot as one block.";
/// The same for the designs of the cut list.
pub const USE_LIST_CARD: &str = "Ticks these jobs for this sheet. FlatCraft packs the ticked designs of the cut list around them.";
pub const CANCEL_CARD: &str = "Closes the list. The ticks stay as they were.";
pub const ROW_CARD: &str = "Tick it when it is on the sheet that is on the mat now.";
pub const STOPPED: &str = "Stopped partway. The whole outline is kept free.";
pub const FAILED: &str = "Failed. Maybe nothing was cut.";
pub const CANCELLED: &str = "Cancelled on the plotter. The whole outline is kept free.";
pub const CUT: &str = "Cut";
/// Of a job that only had pen steps.
pub const DRAWN: &str = "Drawn";
pub const NO_DATE: &str = "I don't know when";
pub const DRAWING: &str = "Drawing the ticked jobs...";
/// Some ticks are of a job that was cut on more than one sheet.
pub const SEVERAL_SHEETS: &str =
    "This job was cut on several sheets. Tick only the one that is on the mat now.";
/// The rows are those of before.
pub const LOOK_FAILED: &str = "I could not look for jobs again, so the list may lack one. Close it and press Pick... to try again.";
pub const NOT_DRAWN: &str = "I can't draw the ticked jobs right now. They count all the same.";
/// The accessible name of the sheet beside the list.
pub const PREVIEW: &str = "The sheet with the ticked jobs";

/// "Use 3 jobs"
pub fn use_label(n: usize) -> String {
    match n {
        0 => "Use no job".into(),
        1 => "Use 1 job".into(),
        n => format!("Use {n} jobs"),
    }
}

/// The accessible name of the row of the job `name`.
pub fn row_name(name: &str) -> String {
    jobs::cut_list::tick_name(name)
}

/// Ticked jobs that are not in the list.
pub fn not_listed(n: usize) -> String {
    match n {
        1 => "1 more ticked job is not in the list, because it was removed from the journal. It stays ticked. None unticks it too.".into(),
        n => format!("{n} more ticked jobs are not in the list, because they were removed from the journal. They stay ticked. None unticks them too."),
    }
}

/// How the job ended, for its row; `drawn`: it only had pen steps.
pub fn ended(end: &JobEnd, drawn: bool) -> &'static str {
    match end {
        JobEnd::Done if drawn => DRAWN,
        JobEnd::Done => CUT,
        JobEnd::Stopped => STOPPED,
        JobEnd::CancelledAtPlotter => CANCELLED,
        end if end.is_unknown() => cutlog::CLOSED_WHILE_CUT,
        JobEnd::Failed { .. } => FAILED,
    }
}

/// When a job ended: "Today, 14:32", "Yesterday, 18:20", "26 Dec, 20:10",
/// with the year when it is another one.
pub fn when(date: &str, now: Timestamp, tz: &TimeZone) -> String {
    let Ok(at) = date.parse::<Timestamp>() else {
        return match date {
            "" => NO_DATE.into(),
            other => other.into(),
        };
    };
    let (at, today) = (tz.to_datetime(at), tz.to_datetime(now).date());
    let day = match at.date() {
        day if day == today => "Today".to_string(),
        day if today.yesterday().is_ok_and(|y| y == day) => "Yesterday".to_string(),
        _ => cutlog::day_in_words(date, now, tz),
    };
    format!("{day}, {}", at.strftime("%H:%M"))
}

/// The ticks as the person has them in the picker: those that are remembered,
/// with what the person changed. So a job that is ticked meanwhile, because it
/// was cut, is ticked here too.
#[derive(Debug, Clone, Default)]
pub struct Ticks {
    /// Remembered now.
    pub live: Vec<String>,
    /// What the person changed.
    changed: BTreeMap<String, bool>,
}

impl Ticks {
    pub fn has(&self, id: &str) -> bool {
        let live = || self.live.iter().any(|l| l == id);
        self.changed.get(id).copied().unwrap_or_else(live)
    }

    fn set(&mut self, id: &str, on: bool) {
        if self.live.iter().any(|l| l == id) == on {
            self.changed.remove(id);
        } else {
            self.changed.insert(id.to_string(), on);
        }
    }

    fn none(&mut self) {
        self.changed = self.live.iter().map(|id| (id.clone(), false)).collect();
    }

    /// All that are ticked.
    pub fn ids(&self) -> Vec<String> {
        let kept = self.live.iter().filter(|id| self.has(id));
        let new = self
            .changed
            .iter()
            .filter(|(id, on)| **on && !self.live.contains(id));
        kept.chain(new.map(|(id, _)| id)).cloned().collect()
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Use,
    Cancel,
}

/// The open picker.
pub struct Picker {
    pub place: Place,
    /// The document that moves when "Use" is pressed; none for the cut list.
    pub doc_id: Option<u64>,
    pub ticks: Ticks,
    /// The jobs to pick from, once a thread read them.
    offers: Option<Vec<Offer>>,
    looking: Option<Task<Vec<Offer>>>,
    /// What `offers` were looked for: the ticks, the cut log and where the mat
    /// lies.
    looked_for: Option<LookedFor>,
    /// The last look ended without an answer.
    look_failed: bool,
    look: Option<Look>,
    /// What the preview shows, for which ticks; `None`: it could not be
    /// prepared.
    drawn: Option<(Vec<String>, Option<Drawn>)>,
    drawing: Option<(Vec<String>, Task<Drawn>)>,
    painted: PaintedFills,
    pictures: RowPictures,
}

type LookedFor = (Vec<String>, Arc<CutLog>, Option<[f64; 2]>);

impl std::fmt::Debug for Picker {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Picker")
            .field("place", &self.place)
            .field("ticks", &self.ticks)
            .finish_non_exhaustive()
    }
}

impl Picker {
    pub(super) fn new(place: Place, doc_id: Option<u64>) -> Self {
        Self {
            place,
            doc_id,
            ticks: Ticks::default(),
            offers: None,
            looking: None,
            looked_for: None,
            look_failed: false,
            look: None,
            drawn: None,
            drawing: None,
            painted: PaintedFills::default(),
            pictures: RowPictures::with_max(PICTURE_PX),
        }
    }

    /// It is open. Before the jobs are read, nothing shows.
    pub fn shows(&self) -> bool {
        self.offers.is_some()
    }

    /// There is nothing to pick and nothing to untick.
    pub(super) fn finds_nothing(&self) -> bool {
        !self.look_failed
            && self.offers.as_ref().is_some_and(Vec::is_empty)
            && self.ticks.live.is_empty()
    }

    /// Nobody knows whether there is something to pick.
    pub(super) fn could_not_look(&self) -> bool {
        self.look_failed && self.rows().is_empty()
    }

    pub fn busy(&self) -> bool {
        self.looking.is_some() || self.drawing.is_some() || self.pictures.busy()
    }

    /// Once a frame: takes what came in, and asks for what changed since;
    /// `look` and `log` are of now. It may wait until `until`.
    pub(super) fn follow(
        &mut self,
        look: Look,
        log: &Arc<CutLog>,
        worker: &Worker,
        ctx: &egui::Context,
        until: Instant,
    ) {
        self.pictures.take(ctx);
        self.ticks.live = look.sheet.jobs.clone();
        let same = |(jobs, at, start): &LookedFor| {
            *jobs == self.ticks.live && Arc::ptr_eq(at, log) && *start == look.start_mm()
        };
        if self.looking.is_none() && !self.looked_for.as_ref().is_some_and(same) {
            self.looked_for = Some((self.ticks.live.clone(), Arc::clone(log), look.start_mm()));
            let look = look.clone();
            self.looking = Task::start(worker, ctx, move || look.offers());
            self.look_failed = self.looking.is_none();
        }
        self.look = Some(look);
        if let Some(found) = Task::take(&mut self.looking, until) {
            // After a crash the rows of before stay.
            let before = self.offers.take().unwrap_or_default();
            self.look_failed = found.is_err();
            self.offers = Some(found.unwrap_or(before));
        } else if self.looking.is_none() && self.offers.is_none() {
            self.offers = Some(Vec::new());
        }
        let ids = self.ticks.ids();
        if let Some((of, task)) = self.drawing.take() {
            let mut task = Some(task);
            match Task::take(&mut task, until) {
                Some(drawn) => self.drawn = Some((of, drawn.ok())),
                None => self.drawing = task.map(|task| (of, task)),
            }
        }
        let there = self.drawn.as_ref().is_some_and(|(of, _)| *of == ids);
        if self.shows() && !there && self.drawing.is_none() {
            let (look, of) = (self.look.clone(), ids.clone());
            let draw =
                move || Drawn::of(&look.map_or_else(Default::default, |look| look.ghosts_of(&of)));
            self.drawing = Task::start(worker, ctx, draw).map(|task| (ids, task));
        }
    }

    /// The ticked jobs without a row.
    fn not_listed(&self) -> usize {
        // The rows may be of before the last tick.
        if self.looking.is_some() || self.look_failed {
            return 0;
        }
        let rows: HashSet<&str> = self.rows().iter().map(|o| o.id.as_str()).collect();
        let ids = self.ticks.ids();
        ids.iter().filter(|id| !rows.contains(id.as_str())).count()
    }

    /// The job as Jobs and the Journal name it: a design that was never saved
    /// has no name of its own.
    fn name_of(&self, offer: &Offer) -> String {
        let named = || {
            let entry = self.look.as_ref()?.entry(&offer.entry)?;
            let sheet = offer.name.strip_prefix(entry.document.as_str())?;
            Some(format!("{}{sheet}", journal::design_name(entry)))
        };
        named().unwrap_or_else(|| offer.name.clone())
    }

    fn rows(&self) -> &[Offer] {
        self.offers.as_deref().unwrap_or_default()
    }

    pub(super) fn show(
        &mut self,
        ctx: &egui::Context,
        t: &Tokens,
        config_dir: &Path,
        clock: (Timestamp, &TimeZone),
    ) -> Option<Answer> {
        if !self.shows() {
            return None;
        }
        let window = ctx.content_rect().size();
        let width = metrics::PICKER_W.min(window.x - 2.0 * metrics::SPACE_16);
        let height = (window.y - 2.0 * metrics::SPACE_16 - AROUND)
            .clamp(2.0 * metrics::PICKER_ROW, MOST_ROWS * metrics::PICKER_ROW);
        let n = self.ticks.ids().len();
        let mut question = Dialog::new("earlier-cuts", Kind::Info, TITLE)
            .body(format!(
                "Jobs cut with {}. Tick the ones on the sheet that is on the mat now.",
                self.place.all()
            ))
            .without_badge()
            .primary(use_label(n))
            .primary_hint(match self.doc_id {
                Some(_) => USE_CARD,
                None => USE_LIST_CARD,
            })
            .secondary(NONE, false)
            .secondary_hint(NONE_CARD)
            .secondary_blocked((n == 0).then(|| NONE_WHY.to_string()))
            .cancel_hint(CANCEL_CARD);
        question.width = width;
        let answer = question.show_with(ctx, t, |ui| {
            ui.add_space(metrics::SPACE_12);
            let all = ui.available_width() - metrics::SPACE_16;
            let (list, sheet) = (all * LIST_SHARE, all * (1.0 - LIST_SHARE));
            ui.horizontal_top(|ui| {
                ui.spacing_mut().item_spacing.x = 0.0;
                let top = Layout::top_down(Align::Min);
                ui.allocate_ui_with_layout(vec2(list, height), top, |ui| {
                    ui.set_min_size(vec2(list, height));
                    self.list(ui, t, height, config_dir, clock);
                });
                ui.add_space(metrics::SPACE_16);
                ui.allocate_ui_with_layout(vec2(sheet, height), top, |ui| {
                    ui.set_min_size(vec2(sheet, height));
                    self.sheet(ui, t, vec2(sheet, height));
                });
            });
            None
        });
        self.pictures.ask(ctx);
        match answer? {
            dialog::Answer::Primary => Some(Answer::Use),
            dialog::Answer::Cancel => Some(Answer::Cancel),
            dialog::Answer::Secondary => {
                self.ticks.none();
                ctx.request_repaint();
                None
            }
        }
    }

    /// The rows. Up and Down go from one to the next, Space ticks it.
    fn list(
        &mut self,
        ui: &mut Ui,
        t: &Tokens,
        height: f32,
        config_dir: &Path,
        clock: (Timestamp, &TimeZone),
    ) {
        let offers = self.offers.take().unwrap_or_default();
        let id = |o: &Offer| egui::Id::unique(("flatcraft-earlier-job", &o.id));
        let step = ui.ctx().input_mut(|i| {
            let down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
            let up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
            i32::from(down) - i32::from(up)
        });
        let mut to = None;
        if step != 0 {
            // These keys are the list's: egui does not move the focus too.
            ui.memory_mut(|m| m.move_focus(FocusDirection::None));
        }
        if step != 0 && !offers.is_empty() {
            let focused = ui.ctx().memory(|m| m.focused());
            let at = offers.iter().position(|o| Some(id(o)) == focused);
            let last = offers.len() - 1;
            to = Some(match (at, step) {
                (None, 1) => 0,
                (None, _) => last,
                (Some(at), 1) => (at + 1).min(last),
                (Some(at), _) => at.saturating_sub(1),
            });
        }
        // The bar shows without a pointer on it: there are more jobs.
        let bar = &mut ui.spacing_mut().scroll;
        bar.dormant_handle_opacity = bar.interact_handle_opacity;
        egui::ScrollArea::vertical()
            .id_salt("flatcraft-earlier-jobs")
            .auto_shrink([false, false])
            .max_height(height)
            .show(ui, |ui| {
                ui.spacing_mut().item_spacing.y = 0.0;
                for (i, offer) in offers.iter().enumerate() {
                    let r = self.row(ui, t, offer, id(offer), config_dir, clock);
                    if to == Some(i) {
                        r.request_focus();
                        r.scroll_to_me(None);
                    }
                }
            });
        self.offers = Some(offers);
    }

    fn row(
        &mut self,
        ui: &mut Ui,
        t: &Tokens,
        offer: &Offer,
        id: egui::Id,
        config_dir: &Path,
        (now, tz): (Timestamp, &TimeZone),
    ) -> egui::Response {
        let on = self.ticks.has(&offer.id);
        let why = offer.usable.as_ref().err();
        // What is ticked can always be unticked.
        let free = on || why.is_none();
        // What is said of a job without a known end takes two lines.
        let more = match why.is_none() && offer.end.is_unknown() {
            true => metrics::line_height(ui, &metrics::secondary()),
            false => 0.0,
        };
        let size = vec2(ui.available_width(), metrics::PICKER_ROW + more);
        let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
        let r = ui.interact(rect, id, Sense::click());
        let job = self.name_of(offer);
        let name = row_name(&job);
        r.widget_info(|| {
            egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, free, on, &name)
        });
        set_name(ui, &r, &name);
        let entry = self.look.as_ref().and_then(|l| l.entry(&offer.entry));
        let drawn = entry
            .is_some_and(|e| !e.steps.is_empty() && e.steps.iter().all(|s| s.tool == Tool::Pen));
        let ends = ended(&offer.end, drawn);
        let date = when(&offer.date, now, tz);
        let what = match &offer.end {
            JobEnd::Failed { reason } if !offer.end.is_unknown() => {
                format!("{date}\n{ends}\n{reason}\n\n")
            }
            _ => format!("{date}\n{ends}\n\n"),
        };
        let what = crate::ui::groups::with_note("", &what) + ROW_CARD;
        card(&r, &job, &what, why.map(String::as_str), true);
        // Enter is for the button of the dialog.
        let enter = ui.input(|i| i.key_pressed(Key::Enter));
        if r.clicked() && !enter && free {
            self.ticks.set(&offer.id, !on);
        }
        if !ui.is_rect_visible(rect) {
            return r;
        }
        let p = ui.painter();
        if on {
            p.rect_filled(rect, 0.0, t.accent_layout.gamma_multiply(0.10));
        }
        if r.has_focus() || (r.hovered() && free) {
            let fill = ui.visuals().widgets.hovered.weak_bg_fill;
            p.rect_filled(rect, 0.0, fill.gamma_multiply(0.5));
        }
        if r.has_focus() {
            let ring = egui::Stroke::new(metrics::HAIRLINE * 2.0, t.accent_layout);
            p.rect_stroke(rect, t.radius, ring, egui::StrokeKind::Inside);
        }
        p.hline(
            rect.x_range(),
            rect.bottom() - metrics::HAIRLINE / 2.0,
            egui::Stroke::new(metrics::HAIRLINE, t.border),
        );
        let slot = Rect::from_center_size(
            pos2(rect.left() + metrics::SPACE_16, rect.center().y),
            egui::Vec2::splat(metrics::CONTROL),
        );
        let faded = ui.visuals().disabled_alpha();
        let dim = |c: egui::Color32| if free { c } else { c.gamma_multiply(faded) };
        blocks::tick_box(ui, slot, ui.style().interact(&r), on, dim(t.text));
        let picture = Rect::from_min_size(
            pos2(
                slot.right() + metrics::SPACE_4,
                rect.center().y - PICTURE.y / 2.0,
            ),
            PICTURE,
        );
        let file = || {
            let entry = self.look.as_ref()?.entry(&offer.entry)?;
            cutlog::thumbnail_path(config_dir, entry)
        };
        let drawn = self.pictures.get(&offer.entry, file);
        p.rect(
            picture,
            t.radius,
            t.surface,
            egui::Stroke::new(metrics::HAIRLINE, t.border),
            egui::StrokeKind::Inside,
        );
        if let Some(drawn) = &drawn {
            let size = drawn.fitted(PICTURE - egui::Vec2::splat(metrics::SPACE_4));
            egui::Image::from_texture(egui::load::SizedTexture::new(drawn.tex.id(), size))
                .corner_radius(t.radius)
                .tint(dim(egui::Color32::WHITE))
                .paint_at(ui, Rect::from_center_size(picture.center(), size));
        }
        let left = picture.right() + metrics::SPACE_12;
        let words = Rect::from_min_max(
            pos2(left, rect.top()),
            pos2(rect.right() - metrics::SPACE_12, rect.bottom()),
        );
        let builder = egui::UiBuilder::new()
            .max_rect(words)
            .layout(Layout::top_down(Align::Min));
        // The row has its place already.
        let ui = &mut ui.new_child(builder);
        ui.spacing_mut().item_spacing.y = metrics::SPACE_2;
        let (big, small) = (metrics::section_title(), metrics::secondary());
        let (a, b) = (
            metrics::line_height(ui, &big),
            metrics::line_height(ui, &small),
        );
        let tall = a + 2.0 * (b + metrics::SPACE_2) + more;
        ui.add_space(((words.height() - tall) / 2.0).max(0.0));
        let mut say = |text: &str, font: egui::FontId, ink| {
            let text = RichText::new(text).font(font).color(ink);
            ui.add(egui::Label::new(text).selectable(false).truncate());
        };
        say(&job, big, dim(t.text));
        say(&date, small.clone(), t.text_dim);
        let last = why.map_or(ends, String::as_str);
        if more > 0.0 {
            let text = RichText::new(last).font(small).color(t.text_dim);
            ui.add(egui::Label::new(text).selectable(false).wrap());
        } else {
            say(last, small, t.text_dim);
        }
        r
    }

    /// The sheet with what is ticked, and what to know about it below.
    fn sheet(&mut self, ui: &mut Ui, t: &Tokens, size: egui::Vec2) {
        let mut notes = Vec::new();
        if self.ticks.ids().iter().any(|id| id.contains('#')) {
            notes.push(SEVERAL_SHEETS.to_string());
        }
        if self.look_failed {
            notes.push(LOOK_FAILED.to_string());
        }
        if let Some((_, None)) = &self.drawn {
            notes.push(NOT_DRAWN.to_string());
        }
        let hidden = self.not_listed();
        if hidden > 0 {
            notes.push(not_listed(hidden));
        }
        notes.push(PUT_BACK.to_string());
        let galleys: Vec<_> = notes
            .iter()
            .map(|text| {
                let (font, ink) = (metrics::secondary(), t.text_dim);
                ui.painter().layout(text.clone(), font, ink, size.x)
            })
            .collect();
        let below: f32 = galleys.iter().map(|g| g.size().y + metrics::SPACE_8).sum();
        let room = vec2(size.x, (size.y - below).max(metrics::PICKER_ROW));
        let (rect, r) = ui.allocate_exact_size(room, Sense::hover());
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, PREVIEW));
        set_name(ui, &r, PREVIEW);
        let painter = ui.painter_at(rect);
        let media = self.place.media;
        let view = CanvasView::fit(media.mat_rect, rect.shrink(metrics::SPACE_2));
        let (mat, contrast) = canvas::draw_media(&painter, rect, &view, media, true, t);
        if let Some((_, Some(drawn))) = &self.drawn {
            super::paint(&painter, &view, mat, drawn, Some(&mut self.painted));
        }
        if let Some(area) = media.area {
            let edge = egui::Stroke::new(metrics::HAIRLINE, contrast);
            painter.rect_stroke(
                view.rect_to_screen(area),
                0.0,
                edge,
                egui::StrokeKind::Middle,
            );
        }
        let old = (self.drawn.as_ref()).is_none_or(|(of, _)| *of != self.ticks.ids());
        if old && self.drawing.is_some() {
            let at = rect.left_top() + egui::Vec2::splat(metrics::SPACE_8);
            let galley = canvas::note_galley(&painter, rect, DRAWING, t);
            canvas::note_at(&painter, at, galley, t);
        }
        ui.spacing_mut().item_spacing.y = 0.0;
        for text in notes {
            ui.add_space(metrics::SPACE_8);
            blocks::note(ui, &text, t.text_dim);
        }
    }

    /// The ticks and the names of the rows, newest first (tests).
    #[doc(hidden)]
    pub fn listed(&self) -> Vec<(String, bool)> {
        let row = |o: &Offer| (self.name_of(o), self.ticks.has(&o.id));
        self.rows().iter().map(row).collect()
    }

    /// How many pictures the rows have (tests).
    #[doc(hidden)]
    pub fn pictures(&self) -> usize {
        self.pictures.count()
    }

    /// How many lines the sheet beside the list shows (tests).
    #[doc(hidden)]
    pub fn drawn_lines(&self) -> usize {
        let drawn = self.drawn.as_ref().and_then(|(_, d)| d.as_ref());
        drawn.map_or(0, |d| d.lines.len())
    }
}

/// The room of a picture in its row.
const PICTURE: egui::Vec2 = vec2(64.0, 52.0);
/// The larger side of its texture: sharp on a screen with two pixels a point.
const PICTURE_PX: u32 = 128;
/// The part of the width the list takes.
const LIST_SHARE: f32 = 0.54;
/// The most rows that show at once: a part of a row says that there are more.
const MOST_ROWS: f32 = 6.3;
/// What the dialog has above and below its list, with two lines of text under
/// the title.
const AROUND: f32 = 160.0;

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_date_in_words() {
        let now: Timestamp = "2026-12-28T12:00:00Z".parse().unwrap();
        let tz = TimeZone::fixed(jiff::tz::offset(1));
        for (date, said) in [
            ("2026-12-28T11:32:05Z", "Today, 12:32"),
            // After midnight here, before it in UTC.
            ("2026-12-27T23:30:00Z", "Today, 00:30"),
            ("2026-12-27T17:20:00Z", "Yesterday, 18:20"),
            ("2026-12-26T19:10:00Z", "26 Dec, 20:10"),
            ("2025-12-26T19:10:00Z", "26 Dec 2025, 20:10"),
            ("", NO_DATE),
            ("junk", "junk"),
        ] {
            assert_eq!(when(date, now, &tz), said, "{date}");
        }
    }

    #[test]
    fn a_pen_draws() {
        assert_eq!(ended(&JobEnd::Done, true), DRAWN);
        assert_eq!(ended(&JobEnd::Done, false), CUT);
        assert_eq!(ended(&JobEnd::Stopped, true), STOPPED);
        let failed = |reason: &str| JobEnd::Failed {
            reason: reason.into(),
        };
        assert_eq!(ended(&failed("The cable is out"), true), FAILED);
        let unknown = failed(cutlog::CLOSED_WHILE_CUT);
        assert_eq!(ended(&unknown, false), cutlog::CLOSED_WHILE_CUT);
    }

    fn ids(of: &[&str]) -> Vec<String> {
        of.iter().map(|s| s.to_string()).collect()
    }

    /// What the person changed stays while the remembered ticks change.
    #[test]
    fn changes_lie_over_what_is_remembered() {
        let mut ticks = Ticks {
            live: ids(&["a", "b"]),
            ..Ticks::default()
        };
        ticks.set("a", false);
        ticks.set("c", true);
        assert_eq!(ticks.ids(), ["b", "c"]);
        ticks.live = ids(&["a", "b", "d"]);
        assert_eq!(ticks.ids(), ["b", "d", "c"]);
        ticks.none();
        assert_eq!(ticks.ids(), [] as [&str; 0]);
        // One that is cut after None counts: it is on the sheet.
        ticks.live = ids(&["a", "b", "d", "e"]);
        assert_eq!(ticks.ids(), ["e"]);
    }
}
