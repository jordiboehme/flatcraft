//! The window "Which pages do you want?": a head, the pages in a list that
//! scrolls, and a foot with the buttons. Head and foot stay in sight. The
//! window for the drawings has the same frame and keys, what is in it is in
//! [`super::size`].

use egui::{Align, Key, Layout, Modifiers, RichText, Sense, Ui, pos2, vec2};
use flatcraft_engine::commands::sources::FileKind;

use super::list::{self, Shown};
use super::pages::{self, COLUMNS, Cell, GAP, PITCH, ROW_W, TICK};
use super::said::amount;
use super::size::Kind as Rows;
use super::{Answer, At, ImportAsk, Stage, State};
use crate::ui::dialog::{Dialog, Kind};
use crate::ui::groups::card;
use crate::ui::metrics;
use crate::ui::settings::{painted_label, set_name};
use crate::ui::theme::Tokens;

pub const TITLE: &str = "Which pages do you want?";
pub const PAGES_CARD: &str =
    "The pages to import. Write single pages and ranges, like 1-3, 7-8. The ticks below follow.";
const ALL_CARD: &str = "Picks every page that can be imported.";
const NONE_CARD: &str = "Leaves out every page. Use it when you want only a few pages of a long file, then click those.";
const IMPORT_CARD: &str = "Imports the picked pages, side by side. One Undo takes all of it back.";
const NEXT_CARD: &str = "Goes on to the drawings, whose files do not say how big they are. Nothing is imported before that.";
const SIZE_CARD: &str =
    "Imports the drawing in the size you picked. One Undo takes all of it back.";
const SIZES_CARD: &str =
    "Imports every drawing in the size you picked, side by side. One Undo takes all of it back.";
const CANCEL_CARD: &str = "Closes this window and imports nothing.";
const CANCEL_OPENS_CARD: &str =
    "Closes this window and imports nothing. The project you dropped with the files still opens.";

/// The width of what is in the window: the pages and the room for the bar.
const WIDTH: f32 = ROW_W + list::BAR_ROOM;
/// A line of the head.
pub(super) const LINE: f32 = metrics::ROW;
/// The heading of a file, with the room under it.
const HEADING: f32 = metrics::ROW + metrics::SPACE_8;
/// A file that cannot be read: its reason in two lines.
const REASON: f32 = 2.0 * metrics::CONTROL;
/// The "Pages" field.
const FIELD_W: f32 = 160.0;
/// The least of the list that stays in a very small window.
const LIST_MIN: f32 = HEADING;

/// A row of the list.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Row {
    Heading(usize),
    /// Why a file cannot be read.
    Reason(usize),
    /// The pages from this one, up to [`COLUMNS`].
    Pages(At),
    /// A drawing, or a file that cannot be read among them.
    Drawing(usize),
}

/// What the window keeps from frame to frame.
#[derive(Default)]
pub(super) struct View {
    rows: Vec<Row>,
    heights: Vec<f32>,
    shown: Shown,
    /// Where the list scrolls to in the next frame.
    scroll: Option<f32>,
    /// The file whose field is typed in.
    pub typing: Option<usize>,
    /// The keyboard moved last, so the page it is on shows.
    keyed: bool,
    /// Every key that was down when the window opened is up again.
    armed: bool,
    opened: bool,
}

impl View {
    /// The pages in sight, and a test for those at most `views` times the
    /// list's height away.
    pub fn in_sight(&self, views: f32) -> (Vec<At>, impl Fn(At) -> bool + use<>) {
        let mut visible = Vec::new();
        for row in &self.rows[self.shown.rows.clone()] {
            match *row {
                Row::Pages(first) => visible.extend((0..COLUMNS).map(|i| At {
                    page: first.page + i,
                    ..first
                })),
                Row::Drawing(file) => visible.push(At { file, page: 0 }),
                Row::Heading(_) | Row::Reason(_) => {}
            }
        }
        let from = self.shown.offset - views * self.shown.height;
        let to = self.shown.offset + (views + 1.0) * self.shown.height;
        let mut top = 0.0;
        let mut near = std::collections::BTreeSet::new();
        for (row, height) in self.rows.iter().zip(&self.heights) {
            let first = match *row {
                Row::Pages(first) => Some(first),
                Row::Drawing(file) => Some(At { file, page: 0 }),
                Row::Heading(_) | Row::Reason(_) => None,
            };
            if let Some(first) = first
                && top + height > from
                && top < to
            {
                near.insert(first);
            }
            top += height;
        }
        let row_of = |at: At| At {
            page: at.page - at.page % COLUMNS,
            ..at
        };
        (visible, move |at| near.contains(&row_of(at)))
    }

    fn row_of(&self, at: At) -> Option<usize> {
        let is = |r: &Row| match r {
            Row::Pages(first) => first.file == at.file && at.page - at.page % COLUMNS == first.page,
            Row::Drawing(file) | Row::Reason(file) => *file == at.file,
            Row::Heading(_) => false,
        };
        self.rows.iter().position(is)
    }
}

pub(super) fn list_id() -> egui::Id {
    egui::Id::unique("flatcraft-import-pages")
}

fn field_id(file: usize) -> egui::Id {
    egui::Id::unique(("flatcraft-import-field", file))
}

/// A click that is not the second one of a double click: that one began on the
/// Next of the window before.
pub(super) fn fresh_click(r: &egui::Response) -> bool {
    r.clicked() && !r.double_clicked() && !r.triple_clicked()
}

impl ImportAsk {
    /// The dialog while the files are looked at.
    pub(super) fn show_looking(&self, ctx: &egui::Context, t: &Tokens) -> Option<Answer> {
        let title = match self.files.as_slice() {
            [one] => format!("Looking into {}", one.name),
            files => format!("Looking into {} files", files.len()),
        };
        let answer = Dialog::new("import-look", Kind::Info, title)
            .cancel_hint(self.cancel_card())
            .show(ctx, t, |ui| {
                ui.horizontal(|ui| {
                    ui.add(egui::Spinner::new().size(metrics::ICON_COMPACT));
                    ui.label(RichText::new(self.looks_for()).color(t.text_dim));
                });
            });
        answer.map(|_| Answer::Cancel)
    }

    /// What the look finds out.
    fn looks_for(&self) -> &'static str {
        let any = |kind| self.files.iter().any(|f| super::is_a(&f.path, kind));
        match (any(FileKind::Pdf), any(FileKind::Dxf)) {
            (true, true) => "I count the pages and measure the drawings.",
            (false, true) => "I measure what is drawn.",
            _ => "I count the pages.",
        }
    }

    fn cancel_card(&self) -> &'static str {
        match self.opens_project() {
            true => CANCEL_OPENS_CARD,
            false => CANCEL_CARD,
        }
    }

    /// The name of the page `at` for a screen reader.
    fn page_name(&self, at: At) -> Option<String> {
        let f = self.files.get(at.file)?;
        let number = f.pages().get(at.page)?.number;
        Some(match self.headed() {
            true => format!("Page {number} of {}", f.name),
            false => format!("Page {number}"),
        })
    }

    /// The name of the list: the page the keyboard is on, and whether it is
    /// picked. Only the list has the focus, so nothing else would say it.
    fn list_name(&self) -> String {
        if self.stage == Stage::Sizes {
            return self.sizes_name();
        }
        const LIST: &str = "Pages of the files";
        let At { file, page } = self.cursor;
        let Some(name) = self.page_name(self.cursor) else {
            return match self.files.get(file).filter(|f| f.failed()) {
                Some(f) => format!("{LIST}. {}", f.spoken()),
                None => LIST.into(),
            };
        };
        let page = &self.files[file].pages()[page];
        match (&page.why, page.ticked) {
            (Some(why), _) => format!("{LIST}. {name}, cannot be picked: {}", why.short),
            (None, true) => format!("{LIST}. {name}, picked"),
            (None, false) => format!("{LIST}. {name}, not picked"),
        }
    }

    /// Whether every file has its own heading and field.
    fn headed(&self) -> bool {
        let shown = |f: &&super::AskFile| matches!(f.state, State::Pages(_) | State::Failed(_));
        self.files.iter().filter(shown).count() > 1
    }

    fn layout(&mut self) {
        if self.stage == Stage::Sizes {
            let shown = |f: &super::AskFile| f.drawing().is_some() || f.failed();
            let files = self.files.iter().enumerate().filter(|(_, f)| shown(f));
            let rows: Vec<Row> = files.map(|(file, _)| Row::Drawing(file)).collect();
            self.view.heights = vec![self.kind().pitch(); rows.len()];
            self.view.rows = rows;
            return;
        }
        let headed = self.headed();
        let mut rows = Vec::new();
        for (file, f) in self.files.iter().enumerate() {
            match &f.state {
                State::Pages(pages) => {
                    if headed {
                        rows.push(Row::Heading(file));
                    }
                    let firsts = (0..pages.len()).step_by(COLUMNS);
                    rows.extend(firsts.map(|page| Row::Pages(At { file, page })));
                }
                State::Failed(_) => rows.extend([Row::Heading(file), Row::Reason(file)]),
                State::Plain | State::Size(_) | State::Looking => {}
            }
        }
        let height = |row: &Row| match row {
            Row::Heading(_) => HEADING,
            Row::Reason(_) => REASON,
            Row::Pages(_) | Row::Drawing(_) => PITCH,
        };
        self.view.heights = rows.iter().map(height).collect();
        self.view.rows = rows;
    }

    /// The keys of the list, before it draws.
    fn list_keys(&mut self, ctx: &egui::Context) {
        let events = ctx.input(|i| i.events.clone());
        for e in events {
            let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                modifiers,
                ..
            } = e
            else {
                continue;
            };
            if modifiers.command || modifiers.alt {
                continue;
            }
            let height = self.view.shown.height;
            let to = match key {
                // Another file may have moved the cursor away from a drawing.
                _ if self.stage == Stage::Sizes && !matches!(key, Key::PageUp | Key::PageDown) => {
                    self.size_key(key, repeat)
                }
                Key::Space if !repeat => {
                    self.toggle(self.cursor);
                    Some(self.cursor)
                }
                Key::ArrowLeft => self.step(-1),
                Key::ArrowRight => self.step(1),
                Key::ArrowUp => self.row_step(-1),
                Key::ArrowDown => self.row_step(1),
                Key::Home => self.end(false),
                Key::End => self.end(true),
                Key::PageUp | Key::PageDown => {
                    let way = if key == Key::PageUp { -height } else { height };
                    let from = self.view.scroll.unwrap_or(self.view.shown.offset);
                    self.view.scroll = Some(from + way);
                    None
                }
                _ => None,
            };
            let Some(to) = to else { continue };
            self.view.keyed = true;
            if key != Key::Space {
                if modifiers.shift && self.stage == Stage::Pages {
                    self.range(to);
                } else {
                    self.cursor = to;
                    self.anchor = None;
                }
            }
            if let Some(row) = self.view.row_of(to) {
                let shown = Shown {
                    offset: self.view.scroll.unwrap_or(self.view.shown.offset),
                    ..self.view.shown.clone()
                };
                self.view.scroll = Some(shown.bring(&self.view.heights, row));
            }
        }
    }

    /// The page before or after the cursor, across files. A file that cannot
    /// be read counts as one, so the keyboard gets to its reason.
    fn step(&self, way: isize) -> Option<At> {
        let At { file, page } = self.cursor;
        if let Some(page) = page.checked_add_signed(way)
            && page < self.files.get(file)?.pages().len()
        {
            return Some(At { file, page });
        }
        let has = |i: &usize| self.files[*i].has_place();
        if way < 0 {
            let file = (0..file).rev().find(has)?;
            let page = self.files[file].pages().len().saturating_sub(1);
            Some(At { file, page })
        } else {
            let file = (file + 1..self.files.len()).find(has)?;
            Some(At { file, page: 0 })
        }
    }

    /// The page above or below the cursor.
    fn row_step(&self, way: isize) -> Option<At> {
        let mut row = self.view.row_of(self.cursor)?;
        loop {
            row = row.checked_add_signed(way)?;
            match *self.view.rows.get(row)? {
                Row::Pages(first) => {
                    let last = self.files[first.file].pages().len() - 1;
                    let page = first.page + self.cursor.page % COLUMNS;
                    let page = page.min(last);
                    return Some(At { page, ..first });
                }
                Row::Reason(file) => return Some(At { file, page: 0 }),
                Row::Heading(_) | Row::Drawing(_) => {}
            }
        }
    }

    fn end(&self, last: bool) -> Option<At> {
        let mut firsts = (self.files.iter().enumerate()).filter(|(_, f)| f.has_place());
        if last {
            let (file, f) = firsts.next_back()?;
            let page = f.pages().len().saturating_sub(1);
            return Some(At { file, page });
        }
        firsts.next().map(|(file, _)| At { file, page: 0 })
    }

    /// Draws the window.
    pub(super) fn show(&mut self, ctx: &egui::Context, t: &Tokens) -> Option<Answer> {
        self.layout();
        let focused = ctx.memory(|m| m.focused());
        let typing = (0..self.files.len()).find(|i| focused == Some(field_id(*i)));
        let on_list = focused.is_none() || focused == Some(list_id());
        // A key that was down as the window opened was meant for something
        // else.
        self.view.armed |= ctx.input(|i| i.keys_down.is_empty());
        let armed = self.view.armed;
        if armed && on_list {
            self.list_keys(ctx);
        }
        if ctx.input(|i| i.pointer.any_pressed()) {
            self.view.keyed = false;
        }

        let mut answer = None;
        let frame = egui::Frame::new()
            .fill(t.panel)
            .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
            .corner_radius(t.ribbon_radius * 3)
            .inner_margin(egui::Margin::symmetric(metrics::WINDOW_PAD as i8, 0));
        let most = ctx.content_rect().height() - 2.0 * metrics::SPACE_24;
        // Windows of their own: the second one does not begin where the first
        // was scrolled to.
        let id = match self.stage {
            Stage::Pages => "flatcraft-import-ask",
            Stage::Sizes => "flatcraft-import-size",
        };
        let width = self.width();
        let modal = egui::Modal::new(egui::Id::unique(id))
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(width);
                ui.spacing_mut().item_spacing.y = 0.0;
                match self.stage {
                    Stage::Pages => self.head(ui, t),
                    Stage::Sizes => self.size_head(ui, t),
                }
                let room = most - ui.min_rect().height() - metrics::WINDOW_BAR;
                self.list(ui, room.max(LIST_MIN), t);
                answer = self.foot(ui, t);
            });
        self.view.typing =
            (0..self.files.len()).find(|i| ctx.memory(|m| m.has_focus(field_id(*i))));
        if let Some(file) = typing
            && self.view.typing != typing
            && let Some(f) = self.files.get_mut(file)
            && f.error.is_none()
        {
            // Done typing: "3,1-2" reads "1-3".
            f.write();
        }
        if !self.view.opened {
            self.view.opened = true;
            ctx.memory_mut(|m| m.request_focus(list_id()));
        }
        if answer.is_some() || !armed || !modal.is_top_modal {
            return answer;
        }
        let pressed = |key: Key| {
            ctx.input_mut(|i| {
                let fresh = |e: &egui::Event| {
                    matches!(e, egui::Event::Key { key: k, pressed: true, repeat: false, modifiers, .. }
                        if *k == key && *modifiers == Modifiers::NONE)
                };
                let is = i.events.iter().any(fresh);
                i.events.retain(|e| !fresh(e));
                is
            })
        };
        if pressed(Key::Escape) {
            return Some(Answer::Cancel);
        }
        // A button that has the keyboard takes Enter for itself.
        let free = on_list || typing.is_some();
        (free && pressed(Key::Enter) && self.blocked().is_none()).then_some(Answer::Import)
    }

    /// The width of what is in the window.
    fn width(&self) -> f32 {
        match self.stage {
            Stage::Pages => WIDTH,
            Stage::Sizes => self.kind().width(),
        }
    }

    /// The title, what the window is about, and what became of files.
    pub(super) fn headline(&self, ui: &mut Ui, title: &str, intro: String, t: &Tokens) {
        ui.add_space(metrics::WINDOW_PAD);
        ui.label(RichText::new(title).font(metrics::title()).color(t.text));
        ui.add_space(metrics::SPACE_4);
        ui.add(egui::Label::new(RichText::new(intro).color(t.text_dim)).wrap());
        if let Some(message) = self.message() {
            ui.add_space(metrics::SPACE_8);
            ui.add(egui::Label::new(RichText::new(message).color(t.warn_text)).wrap());
        }
        ui.add_space(metrics::SPACE_8);
    }

    fn head(&mut self, ui: &mut Ui, t: &Tokens) {
        self.headline(ui, TITLE, self.intro(), t);
        let headed = self.headed();
        let one = self.files.iter().position(|f| !f.pages().is_empty());
        let line = egui::Rect::from_min_size(ui.cursor().min, vec2(WIDTH, LINE));
        ui.allocate_rect(line, Sense::hover());
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("line")
                .max_rect(line)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let (ticked, all) = (self.files.iter().flat_map(|f| f.pages()))
            .fold((0, 0), |(on, all), p| (on + usize::from(p.ticked), all + 1));
        let picked = match headed {
            true => format!("{ticked} of {all} pages picked"),
            false => format!("{ticked} of {all} picked"),
        };
        if let Some(file) = one.filter(|_| !headed) {
            painted_label(&mut ui, "Pages");
            self.field(&mut ui, file, "Pages", t);
            ui.add_space(metrics::SPACE_8);
        }
        ui.label(
            RichText::new(picked)
                .font(metrics::section_title())
                .color(t.text),
        );
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            // Not over the list's bar.
            ui.add_space(list::BAR_ROOM);
            let none = ui.button("None");
            card(&none, "None", NONE_CARD, None, false);
            let all = ui.button("All");
            card(&all, "All", ALL_CARD, None, false);
            if none.clicked() || all.clicked() {
                self.all(None, all.clicked());
            }
        });
    }

    /// What the window is about, in one or two sentences.
    fn intro(&self) -> String {
        let sheet = self.sheet();
        let mut with = self.files.iter().filter(|f| !f.pages().is_empty());
        let files = with.clone().count();
        let mut text = match (with.next(), files) {
            (None, _) => "There are no pages to pick any more.".to_string(),
            (Some(f), 1) => format!(
                "{} has {} pages. Every page becomes an object of its own, side by side on your {sheet}.",
                f.name,
                f.pages().len()
            ),
            (Some(_), n) => format!(
                "{n} files have several pages. Every page becomes an object of its own, side by side on your {sheet}."
            ),
        };
        let plain = |f: &&super::AskFile| matches!(f.state, State::Plain);
        let (more, with) = match files {
            0 => ("", ""),
            _ => (" more", " with them"),
        };
        match self.files.iter().filter(plain).count() {
            0 => {}
            1 => text.push_str(&format!(" 1{more} file comes in{with}.")),
            n => text.push_str(&format!(" {n}{more} files come in{with}.")),
        }
        match self.files.iter().filter(|f| f.drawing().is_some()).count() {
            0 => {}
            1 => text.push_str(" After that I ask how big 1 drawing is."),
            n => text.push_str(&format!(" After that I ask how big {n} drawings are.")),
        }
        text.push_str(&self.stays_out());
        text
    }

    /// The field that names the picked pages of `file`.
    fn field(&mut self, ui: &mut Ui, file: usize, name: &str, t: &Tokens) {
        let f = &mut self.files[file];
        let wrong = f.error.is_some();
        ui.scope(|ui| {
            if wrong {
                let line = egui::Stroke::new(metrics::HAIRLINE, t.danger);
                let visuals = ui.visuals_mut();
                visuals.widgets.inactive.bg_stroke = line;
                visuals.widgets.hovered.bg_stroke = line;
                visuals.selection.stroke.color = t.danger;
            }
            let edit = egui::TextEdit::singleline(&mut f.field)
                .id(field_id(file))
                .hint_text("1-3, 7-8")
                // One more than it takes, so a longer text is wrong, not cut.
                .char_limit(pages::MAX_FIELD + 1)
                .desired_width(FIELD_W);
            let r = ui.add(edit);
            set_name(ui, &r, name);
            card(&r, "Pages", PAGES_CARD, f.error.as_deref(), false);
            if r.changed() {
                f.read();
                self.fits = None;
                self.anchor = None;
            }
        });
    }

    fn list(&mut self, ui: &mut Ui, room: f32, t: &Tokens) {
        let top = ui.cursor().top() + metrics::SPACE_4;
        ui.add_space(metrics::SPACE_4 + metrics::HAIRLINE);
        let room = room - metrics::SPACE_4 - 2.0 * metrics::HAIRLINE;
        let ctx = ui.ctx().clone();
        // The list has the keyboard, not each page.
        let place = egui::Rect::from_min_size(ui.cursor().min, vec2(self.width(), room));
        let r = ui.interact(place, list_id(), Sense::focusable_noninteractive());
        r.widget_info(|| {
            egui::WidgetInfo::labeled(egui::accesskit::Role::Group, true, self.list_name())
        });
        if r.has_focus() {
            let filter = egui::EventFilter {
                horizontal_arrows: true,
                vertical_arrows: true,
                ..Default::default()
            };
            ctx.memory_mut(|m| m.set_focus_lock_filter(list_id(), filter));
        }
        let marked = (self.view.keyed && r.has_focus()).then_some(self.cursor);
        let (rows, heights) = (self.view.rows.clone(), self.view.heights.clone());
        let scroll = self.view.scroll.take();
        let shown = ui
            .scope(|ui| {
                list::show(ui, &heights, room, scroll, t, |ui, i| match rows[i] {
                    Row::Heading(file) => self.heading(ui, file, t),
                    Row::Reason(file) => {
                        if let State::Failed(why) = &self.files[file].state {
                            // Room for the mark of the keyboard.
                            ui.add_space(metrics::SPACE_4);
                            ui.set_max_width(ROW_W);
                            let text = RichText::new(why).color(t.text_dim);
                            let mut on = ui.add(egui::Label::new(text).wrap()).rect;
                            if marked == Some(At { file, page: 0 }) {
                                on.max.x = on.min.x + ROW_W;
                                let line = egui::Stroke::new(metrics::SPACE_2, t.accent_layout);
                                let ring = on.expand(metrics::SPACE_4);
                                let kind = egui::StrokeKind::Inside;
                                ui.painter().rect_stroke(ring, t.radius, line, kind);
                            }
                        }
                    }
                    Row::Pages(first) => self.pages(ui, first, marked, t),
                    Row::Drawing(file) => self.drawing(ui, file, marked, t),
                })
            })
            .inner;
        // Lines where more is above or below.
        let x = ui.min_rect().x_range();
        let line = egui::Stroke::new(metrics::HAIRLINE, t.border);
        let total: f32 = heights.iter().sum();
        if shown.offset > 0.0 {
            ui.painter().hline(x, top, line);
        }
        ui.add_space(metrics::HAIRLINE);
        if shown.offset + shown.height < total - 0.5 {
            ui.painter().hline(x, ui.cursor().top(), line);
        }
        self.view.shown = shown;
    }

    fn heading(&mut self, ui: &mut Ui, file: usize, t: &Tokens) {
        let row =
            // As wide as the pages under it, also when no bar takes room.
            egui::Rect::from_min_size(ui.max_rect().min, vec2(ROW_W, metrics::ROW));
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("heading")
                .max_rect(row)
                .layout(Layout::left_to_right(Align::Center)),
        );
        let ui = &mut ui;
        let f = &self.files[file];
        let (name, count) = (f.name.clone(), f.pages().len());
        let can = f.pages().iter().any(|p| p.why.is_none());
        let on = f.pages().iter().any(|p| p.ticked);
        if count > 0 {
            let (rect, _) = ui.allocate_exact_size(vec2(TICK, TICK), Sense::hover());
            let sense = if can { Sense::click() } else { Sense::hover() };
            let r = ui.interact(
                rect.expand(metrics::SPACE_4),
                ui.scope_id().with("tick"),
                sense,
            );
            let role = egui::accesskit::Role::CheckBox;
            let label = format!("All pages of {name}");
            r.widget_info(|| egui::WidgetInfo::selected(role, can, on, &label));
            let why = (!can).then_some("No page of this file can be imported.");
            let hint = "Leaves out all pages of this file, or picks them all when none is picked.";
            card(&r, &label, hint, why, false);
            if can {
                pages::tick(ui, rect, on, t);
            }
            if r.has_focus() {
                let line = egui::Stroke::new(metrics::HAIRLINE, t.accent_layout);
                let ring = rect.expand(metrics::SPACE_2);
                let kind = egui::StrokeKind::Outside;
                ui.painter().rect_stroke(ring, metrics::SPACE_4, line, kind);
            }
            if r.clicked() {
                self.all(Some(file), !on);
            }
        }
        // The field keeps its place at the right, a long name is cut.
        ui.with_layout(Layout::right_to_left(Align::Center), |ui| {
            if count > 0 {
                self.field(ui, file, &format!("Pages of {name}"), t);
                painted_label(ui, "Pages");
                ui.add_space(metrics::SPACE_8);
            }
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let note = match count {
                    0 => "cannot be read".to_string(),
                    n => format!("{n} pages"),
                };
                let note = RichText::new(note).color(t.text_dim);
                let noted = egui::WidgetText::from(note.clone())
                    .into_galley(ui, None, f32::INFINITY, egui::TextStyle::Body)
                    .size()
                    .x;
                let text = RichText::new(&name)
                    .font(metrics::section_title())
                    .color(t.text);
                let room = ui.available_width() - noted - ui.spacing().item_spacing.x;
                ui.scope(|ui| {
                    ui.set_max_width(room.max(0.0));
                    ui.add(egui::Label::new(text).truncate());
                });
                ui.label(note);
            });
        });
    }

    fn pages(&mut self, ui: &mut Ui, first: At, marked: Option<At>, t: &Tokens) {
        let origin = ui.max_rect().min;
        let mut clicked = None;
        let f = &self.files[first.file];
        for (i, page) in f.pages().iter().enumerate().skip(first.page).take(COLUMNS) {
            let at = At { page: i, ..first };
            let x = origin.x + (i - first.page) as f32 * (pages::BOX.x + GAP);
            let name = self.page_name(at).unwrap_or_default();
            let cell = Cell {
                name: &name,
                marked: marked == Some(at),
            };
            // Half the room above, so the mark of the keyboard has some.
            let place = pos2(x, origin.y + metrics::SPACE_4);
            if pages::cell(ui, place, page, &cell, t) {
                clicked = Some(at);
            }
        }
        if let Some(at) = clicked {
            ui.memory_mut(|m| m.request_focus(list_id()));
            match ui.input(|i| i.modifiers.shift) && self.anchor.is_some() {
                true => self.range(at),
                false => self.toggle(at),
            }
        }
    }

    fn foot(&mut self, ui: &mut Ui, t: &Tokens) -> Option<Answer> {
        let blocked = self.blocked();
        let wrong = self.files.iter().any(|f| f.error.is_some());
        let note = match &blocked {
            Some(why) => Some((why.clone(), if wrong { t.danger } else { t.text_dim })),
            None if self.too_many() => {
                let sheet = self.sheet();
                let what = match self.stage {
                    Stage::Sizes if self.has_pages() => "This is more than fits",
                    Stage::Sizes => "More drawings than fit",
                    Stage::Pages => "More pages than fit",
                };
                let text = format!("{what} your {sheet}. You can arrange them after the import.");
                Some((text, t.text_dim))
            }
            None => None,
        };
        let size = vec2(self.width(), metrics::WINDOW_BAR);
        let bar = egui::Rect::from_min_size(ui.cursor().min, size);
        ui.allocate_rect(bar, Sense::hover());
        let mut ui = ui.new_child(
            egui::UiBuilder::new()
                .id_salt("foot")
                .max_rect(bar)
                .layout(Layout::right_to_left(Align::Center)),
        );
        let mut answer = None;
        // Right to left: the primary action is last.
        let (pages, files) = self.amount();
        let one = self.stage == Stage::Sizes && self.kind() == Rows::One;
        let label = match (pages, files) {
            _ if self.goes_on() => "Next".to_string(),
            (0, 0) => "Import".to_string(),
            (0, 1) if one => "Import".to_string(),
            _ => format!("Import {}", amount(pages, files)),
        };
        let (fill, ink) = t.prepare_button();
        let b = egui::Button::new(RichText::new(&label).color(ink).strong()).fill(fill);
        let r = ui.add_enabled(blocked.is_none(), b);
        let hint = match self.stage {
            _ if self.goes_on() => NEXT_CARD,
            Stage::Pages => IMPORT_CARD,
            Stage::Sizes if (pages, files) == (0, 1) => SIZE_CARD,
            Stage::Sizes => SIZES_CARD,
        };
        card(&r, &label, hint, blocked.as_deref(), false);
        let clicked = match self.stage {
            Stage::Pages => r.clicked(),
            Stage::Sizes => fresh_click(&r),
        };
        if clicked {
            answer = Some(Answer::Import);
        }
        let r = ui.button("Cancel");
        card(&r, "Cancel", self.cancel_card(), None, false);
        if r.clicked() {
            answer = Some(Answer::Cancel);
        }
        if self.files.iter().any(|f| f.again) {
            ui.add(egui::Spinner::new().size(metrics::ICON_COMPACT));
        }
        if let Some((text, colour)) = note {
            ui.with_layout(Layout::left_to_right(Align::Center), |ui| {
                let text = RichText::new(text).font(metrics::secondary()).color(colour);
                ui.add(egui::Label::new(text).wrap());
            });
        }
        answer
    }
}
