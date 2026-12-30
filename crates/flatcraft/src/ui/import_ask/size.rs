//! The window "How big is this drawing?" for DXF files that do not name
//! their unit: each drawing with its size in millimetres and in inches, one
//! of them picked. The frame, the list and the buttons are those of
//! [`super::window`]. Which one is likely, and why the other is not, says the
//! engine ([`SizeLook`]).

use egui::text::{LayoutJob, TextWrapping};
use egui::{Align, Align2, Color32, FontId, Key, Layout, Pos2, Rect, RichText, Sense, Stroke};
use egui::{StrokeKind, Ui, Vec2, pos2, vec2};
use flatcraft_core::units::{LengthUnit, both};
use flatcraft_engine::import_look::{Sheet, SizeLook, Unlikely, VERY_SMALL_MM};

use super::pages::{self, Pic, Why, fitted};
use super::said::amount;
use super::window::{LINE, fresh_click, list_id};
use super::worker::Drawn;
use super::{AskFile, At, ImportAsk, State, list};
use crate::ui::groups::card;
use crate::ui::metrics;
use crate::ui::settings::set_name;
use crate::ui::theme::Tokens;

/// Both units, in the order of the window and of [`SizeLook::why_not`].
const UNITS: [LengthUnit; 2] = [LengthUnit::Mm, LengthUnit::In];

/// Why FlatCraft has to ask.
const WHY_ASK: &str = "The file does not say if its numbers are millimetres or inches.";

/// The room between the parts of a row.
const GAP: f32 = metrics::SPACE_12;
/// The room for the name beside a picture.
const NAME_W: f32 = 120.0;
/// Half of the room between two rows, so the mark of the keyboard has some.
const ROOM: f32 = metrics::SPACE_4;

/// A drawing and the unit that is picked for it.
pub struct Drawing {
    pub look: SizeLook,
    pub unit: LengthUnit,
    /// Why it cannot be imported, once drawing it said so.
    pub why: Option<Why>,
    pub pic: Pic,
}

impl Drawing {
    pub(super) fn new(look: SizeLook) -> Self {
        Self {
            unit: look.picked,
            look,
            why: None,
            pic: Pic::None,
        }
    }

    /// Width and height in the picked unit.
    pub(super) fn size_mm(&self) -> [f64; 2] {
        self.look.size.map(|v| v * self.unit.mm())
    }

    fn unlikely(&self, unit: LengthUnit) -> Option<Unlikely> {
        self.look.why_not[usize::from(unit == LengthUnit::In)]
    }

    /// Takes its picture; `file` is its place in the import.
    pub(super) fn take(&mut self, ctx: &egui::Context, file: usize, drawn: Drawn) {
        match drawn {
            Drawn::Image { image, .. } => {
                let name = format!("import-drawing-{file}");
                let texture = ctx.load_texture(name, image, egui::TextureOptions::LINEAR);
                self.pic = Pic::Ready(texture);
                return;
            }
            Drawn::Empty { .. } => {
                let why = "There are no lines in this drawing, so there is nothing to import.";
                self.why = Some(Why::failed(why.into()));
            }
            Drawn::Failed(why) | Drawn::Unread(why) => self.why = Some(Why::failed(why)),
        }
        self.pic = Pic::None;
    }
}

/// How the drawings are shown.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    /// One drawing: a large picture beside its two sizes.
    One,
    /// Up to three files.
    Large,
    /// More: lower rows, so more of them are in sight.
    Low,
}

impl Kind {
    /// The box of a picture.
    fn picture(self) -> Vec2 {
        match self {
            Kind::One => vec2(168.0, 148.0),
            Kind::Large => vec2(84.0, 76.0),
            Kind::Low => vec2(52.0, 48.0),
        }
    }

    /// The room between a picture and its box.
    fn picture_pad(self) -> f32 {
        match self {
            Kind::One => metrics::SPACE_16,
            Kind::Large => metrics::SPACE_8,
            Kind::Low => metrics::SPACE_4,
        }
    }

    /// The box of a size to pick.
    fn choice(self) -> Vec2 {
        match self {
            Kind::One => vec2(368.0, 76.0),
            Kind::Large => vec2(208.0, 76.0),
            Kind::Low => vec2(264.0, 48.0),
        }
    }

    /// Where the sizes in `unit` are, from the left of a row and from its top.
    fn place(self, unit: LengthUnit) -> Vec2 {
        let second = unit == LengthUnit::In;
        let left = self.picture().x + GAP;
        let step = if second { 1.0 } else { 0.0 };
        match self {
            Kind::One => vec2(left + GAP, step * (self.choice().y + GAP)),
            Kind::Large | Kind::Low => {
                let first = left + NAME_W + GAP;
                vec2(first + step * (self.choice().x + GAP), 0.0)
            }
        }
    }

    /// The height of a row with the room to the next one.
    pub(super) fn pitch(self) -> f32 {
        let height = match self {
            Kind::One => self.picture().y + metrics::CONTROL,
            Kind::Large | Kind::Low => self.picture().y,
        };
        height + 2.0 * ROOM
    }

    /// The width of a row without the room for the bar.
    fn row(self) -> f32 {
        self.place(LengthUnit::In).x + self.choice().x
    }

    pub(super) fn width(self) -> f32 {
        match self {
            Kind::One => self.row(),
            Kind::Large | Kind::Low => self.row() + list::BAR_ROOM,
        }
    }

    /// The longer side the picture of a drawing of `size` is shown with,
    /// points.
    pub(super) fn longer_side(self, size: [f64; 2]) -> f32 {
        let room = Rect::from_min_size(Pos2::ZERO, self.picture()).shrink(self.picture_pad());
        let shown = fitted(room, drawn_size(size)).size();
        shown.x.max(shown.y)
    }
}

/// The size of a drawing for its picture: a single line has no height.
fn drawn_size(size: [f64; 2]) -> Vec2 {
    let longer = size[0].max(size[1]).max(f64::MIN_POSITIVE);
    let [w, h] = size.map(|v| (v / longer).max(1e-3) as f32);
    vec2(w, h)
}

fn unit_name(unit: LengthUnit) -> &'static str {
    match unit {
        LengthUnit::Mm => "Millimetres",
        LengthUnit::In => "Inches",
    }
}

/// "Larger than your mat".
fn unlikely_text(why: Unlikely) -> &'static str {
    match why {
        Unlikely::LargerThanYour(Sheet::Mat) => "Larger than your mat",
        Unlikely::LargerThanYour(Sheet::Roll) => "Larger than your roll",
        Unlikely::VerySmall => "Very small",
    }
}

/// The hover card of a size: `why` is what is against it, `other` what is
/// against the other one. It is probably the wrong one only when nothing is
/// against the other: else FlatCraft may have picked this one itself.
fn choice_card(size: &str, why: Option<Unlikely>, other: Option<Unlikely>) -> String {
    // What is against it shows at once, what to do about it is the rest.
    let (note, how) = match why.filter(|_| other.is_some()) {
        Some(Unlikely::LargerThanYour(Sheet::Mat)) => (
            " It does not fit on your mat.".into(),
            " You can make it smaller after the import, or cut it on a larger mat.",
        ),
        Some(Unlikely::LargerThanYour(Sheet::Roll)) => (
            // Too long for one roll is too long for every roll.
            " It is wider or longer than your roll.".into(),
            " You can make it smaller after the import.",
        ),
        Some(Unlikely::VerySmall) => (
            format!(
                " That is under {VERY_SMALL_MM} mm on its longer side, very small for a whole drawing."
            ),
            " You can make it larger after the import.",
        ),
        None => (wrong_one(why), ""),
    };
    let card = format!(
        "Imports the drawing as {size}.\n{WHY_ASK}{how} The wrong one is 25.4 times too large or too small."
    );
    crate::ui::groups::with_note(&card, &note)
}

/// Why a size is probably the wrong one of the two.
fn wrong_one(why: Option<Unlikely>) -> String {
    match why {
        None => String::new(),
        Some(Unlikely::LargerThanYour(Sheet::Mat)) => {
            " It would not fit on your mat, so this is probably the wrong one.".into()
        }
        Some(Unlikely::LargerThanYour(Sheet::Roll)) => {
            " It would be wider or longer than your roll, so this is probably the wrong one.".into()
        }
        Some(Unlikely::VerySmall) => format!(
            " That is under {VERY_SMALL_MM} mm on its longer side, very small for a whole drawing, so probably the wrong one."
        ),
    }
}

/// A line of text, cut at `width`.
fn line(parts: &[(&str, FontId, Color32)], width: f32) -> LayoutJob {
    let mut job = LayoutJob::default();
    for (text, font, colour) in parts {
        let format = egui::TextFormat::simple(font.clone(), *colour);
        job.append(text, 0.0, format);
    }
    job.wrap = TextWrapping::truncate_at_width(width);
    job
}

/// The circle of a choice at `centre`.
fn radio(ui: &Ui, centre: Pos2, on: bool, t: &Tokens) {
    let radius = metrics::ICON_COMPACT / 2.0 - metrics::HAIRLINE;
    let edge = if on { t.layout_ink } else { t.field_border };
    let line = Stroke::new(metrics::HAIRLINE, edge);
    ui.painter().circle(centre, radius, t.panel, line);
    if on {
        ui.painter()
            .circle_filled(centre, radius / 2.0, t.layout_ink);
    }
}

/// A size to pick.
struct Choice<'a> {
    file: &'a str,
    unit: LengthUnit,
    size: [f64; 2],
    on: bool,
    why: Option<Unlikely>,
    /// What is against the other size.
    other: Option<Unlikely>,
    kind: Kind,
}

impl Choice<'_> {
    /// Draws it in `rect`. True when it was clicked.
    fn show(&self, ui: &mut Ui, rect: Rect, t: &Tokens) -> bool {
        let unit = unit_name(self.unit);
        let size = both(self.size, self.unit);
        let why = self.why.map(unlikely_text);
        // Not one Tab stop each: the list has the keyboard.
        let second = self.unit == LengthUnit::In;
        let r = ui.interact(rect, ui.scope_id().with(("size", second)), Sense::CLICK);
        let mut name = format!("{}: {unit}, {size}", self.file);
        if let Some(why) = why {
            name.push_str(&format!(". {why}"));
        }
        let role = egui::accesskit::Role::RadioButton;
        r.widget_info(|| egui::WidgetInfo::selected(role, true, self.on, &name));
        card(
            &r,
            unit,
            &choice_card(&size, self.why, self.other),
            None,
            false,
        );

        let [picked, _] = pages::grounds(t);
        let (fill, edge) = match (self.on, r.hovered()) {
            (true, _) => (picked, Stroke::new(metrics::SPACE_2, t.layout_ink)),
            (false, true) => (t.panel, Stroke::new(metrics::HAIRLINE, t.field_border)),
            (false, false) => (t.panel, Stroke::new(metrics::HAIRLINE, t.border)),
        };
        let painter = ui.painter();
        painter.rect(rect, t.radius, fill, edge, StrokeKind::Inside);

        let left = rect.left() + metrics::SPACE_12 + metrics::ICON_COMPACT + metrics::SPACE_4;
        let room = rect.right() - metrics::SPACE_8 - left;
        let (main, other) = size.split_at(size.find(" (").unwrap_or(size.len()));
        let body = |text| (text, metrics::body(), t.text);
        let dim = |text| (text, metrics::secondary(), t.text_dim);
        let warn = |text| (text, metrics::secondary(), t.warn_text);
        let whole = [body(main), dim(other)];
        let mut lines = match self.kind {
            Kind::One => vec![
                line(&[(unit, metrics::section_title(), t.text)], room),
                line(&whole, room),
            ],
            Kind::Large => vec![line(&whole[..1], room), line(&[dim(other.trim())], room)],
            Kind::Low => {
                let fits = painter.layout_job(line(&whole, f32::INFINITY)).size().x <= room;
                match (fits, why) {
                    (true, _) => vec![line(&whole, room)],
                    // Very long numbers: never cut them for the reason.
                    (false, None) => {
                        vec![line(&whole[..1], room), line(&[dim(other.trim())], room)]
                    }
                    (false, Some(why)) => vec![
                        line(&whole[..1], room),
                        line(&[dim(other.trim()), warn(" "), warn(why)], room),
                    ],
                }
            }
        };
        if let Some(why) = why.filter(|_| self.kind != Kind::Low || lines.len() == 1) {
            lines.push(line(&[warn(why)], room));
        }
        // From the top, so the sizes of a row stand on one line.
        let mut top = rect.top()
            + match self.kind {
                Kind::One | Kind::Low => metrics::SPACE_8,
                Kind::Large => metrics::SPACE_12,
            };
        for (i, job) in lines.into_iter().enumerate() {
            let galley = painter.layout_job(job);
            let height = galley.size().y;
            if i == 0 {
                let x = rect.left() + metrics::SPACE_12 + metrics::ICON_COMPACT / 2.0;
                radio(ui, pos2(x, top + height / 2.0), self.on, t);
            }
            painter.galley(pos2(left, top), galley, t.text);
            top += height + metrics::HAIRLINE;
        }
        r.clicked()
    }
}

/// The picture of a drawing in its box `rect`.
fn picture(ui: &Ui, rect: Rect, kind: Kind, drawing: Option<&Drawing>, t: &Tokens) {
    let painter = ui.painter();
    let [_, ground] = pages::grounds(t);
    let edge = Stroke::new(metrics::HAIRLINE, t.border);
    painter.rect(rect, t.radius, ground, edge, StrokeKind::Inside);
    let Some(drawing) = drawing.filter(|d| d.why.is_none()) else {
        return;
    };
    let room = rect.shrink(kind.picture_pad());
    match &drawing.pic {
        Pic::Ready(texture) => {
            let uv = Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0));
            let place = fitted(room, texture.resolution_vec2());
            painter.image(texture.id(), place, uv, Color32::WHITE);
        }
        Pic::Broken => {
            let mut job = LayoutJob::simple(
                "No picture".into(),
                metrics::secondary(),
                t.text_dim,
                room.width(),
            );
            job.halign = Align::Center;
            let galley = painter.layout_job(job);
            let top = rect.center().y - galley.size().y / 2.0;
            painter.galley(pos2(rect.center().x, top), galley, t.text_dim);
        }
        // Its outline, until the picture is there.
        Pic::None | Pic::Asked => {
            let place = fitted(room, drawn_size(drawing.look.size));
            painter.rect_stroke(place, 0.0, edge, StrokeKind::Inside);
        }
    }
}

impl ImportAsk {
    pub(super) fn kind(&self) -> Kind {
        let drawings = self.files.iter().filter(|f| f.drawing().is_some()).count();
        let failed = self.files.iter().filter(|f| f.failed()).count();
        match (drawings, failed) {
            (1, 0) => Kind::One,
            _ if drawings + failed <= 3 => Kind::Large,
            _ => Kind::Low,
        }
    }

    fn set_unit(&mut self, file: usize, unit: LengthUnit) {
        self.cursor = At { file, page: 0 };
        if let Some(drawing) = self.files.get_mut(file).and_then(AskFile::drawing_mut) {
            drawing.unit = unit;
        }
        self.fits = None;
    }

    fn all_units(&mut self, unit: LengthUnit) {
        for drawing in self.files.iter_mut().filter_map(AskFile::drawing_mut) {
            drawing.unit = unit;
        }
        self.fits = None;
    }

    /// The drawing the keyboard is on, when it can be imported.
    fn at_cursor(&self) -> Option<&Drawing> {
        let drawing = self.files.get(self.cursor.file)?.drawing()?;
        drawing.why.is_none().then_some(drawing)
    }

    /// The name of the list for a screen reader: the drawing the keyboard is
    /// on, its size and the picked unit, or why the file cannot be read.
    pub(super) fn sizes_name(&self) -> String {
        const LIST: &str = "Sizes of the drawings";
        let Some(f) = self.files.get(self.cursor.file) else {
            return LIST.into();
        };
        let d = match &f.state {
            State::Size(drawing) => drawing,
            State::Failed(_) => return format!("{LIST}. {}", f.spoken()),
            State::Looking | State::Plain | State::Pages(_) => return LIST.into(),
        };
        match &d.why {
            Some(why) => format!("{LIST}. {}, cannot be imported: {}", f.name, why.short),
            None => format!(
                "{LIST}. {}, {}, {} picked",
                f.name,
                both(d.look.size, d.unit),
                unit_name(d.unit).to_lowercase()
            ),
        }
    }

    /// Does what `key` does in the list. Gives the drawing to bring into
    /// sight.
    pub(super) fn size_key(&mut self, key: Key, repeat: bool) -> Option<At> {
        let one = self.kind() == Kind::One;
        // The two sizes of one drawing lie on each other, those of a row side
        // by side.
        let unit = match key {
            Key::ArrowLeft => LengthUnit::Mm,
            Key::ArrowRight => LengthUnit::In,
            Key::ArrowUp if one => LengthUnit::Mm,
            Key::ArrowDown if one => LengthUnit::In,
            Key::Space if !repeat => match self.at_cursor()?.unit {
                LengthUnit::Mm => LengthUnit::In,
                LengthUnit::In => LengthUnit::Mm,
            },
            _ => {
                // A file that cannot be read too: its reason is to be read.
                let is = |i: &usize| self.files[*i].drawing().is_some() || self.files[*i].failed();
                let mut all = (0..self.files.len()).filter(is);
                let now = self.cursor.file;
                let file = match key {
                    Key::ArrowUp => all.rfind(|i| *i < now),
                    Key::ArrowDown => all.find(|i| *i > now),
                    Key::Home => all.next(),
                    Key::End => all.next_back(),
                    _ => None,
                };
                return file.map(|file| At { file, page: 0 });
            }
        };
        self.at_cursor()?;
        self.set_unit(self.cursor.file, unit);
        Some(self.cursor)
    }

    /// Whether every drawing has a size that fits as it was picked at first.
    fn all_fit(&self) -> bool {
        let too_large = |d: &Drawing| {
            let why = d.unlikely(d.look.picked);
            matches!(why, Some(Unlikely::LargerThanYour(_)))
        };
        let mut drawings = self.files.iter().filter_map(AskFile::drawing);
        self.usable.is_some() && !drawings.any(too_large)
    }

    /// What the window is about, and what comes in with the drawings.
    fn sizes_intro(&self) -> String {
        let drawings = self.files.iter().filter(|f| f.drawing().is_some()).count();
        let mut text = match drawings {
            0 => "There are no drawings to ask about any more.".to_string(),
            1 => "The file does not say if it was drawn in millimetres or inches.".to_string(),
            _ => {
                let picked = match self.all_fit() {
                    true => format!("what fits your {}", self.sheet()),
                    false => "the more likely size".into(),
                };
                format!(
                    "These files do not say if they were drawn in millimetres or inches. FlatCraft picked {picked}."
                )
            }
        };
        let pages = self.files.iter().map(|f| f.picked().len()).sum();
        let plain = |f: &&AskFile| matches!(f.state, State::Plain);
        let files = self.files.iter().filter(plain).count();
        let (more, with) = match drawings {
            0 => ("", ""),
            1 => (" more", " with it"),
            _ => (" more", " with them"),
        };
        match (pages, files) {
            (0, 0) => {}
            (0, 1) => text.push_str(&format!(" 1{more} file comes in{with}.")),
            (0, n) => text.push_str(&format!(" {n}{more} files come in{with}.")),
            (1, 0) => text.push_str(&format!(" 1 page comes in{with}.")),
            _ => text.push_str(&format!(" {} come in{with}.", amount(pages, files))),
        }
        text.push_str(&self.stays_out());
        text
    }

    pub(super) fn size_head(&mut self, ui: &mut Ui, t: &Tokens) {
        let kind = self.kind();
        let drawings = self.files.iter().filter_map(AskFile::drawing);
        let title = match drawings.clone().count() {
            // The last one names its unit by now, or is gone.
            0 if self.amount() == (0, 0) => "Nothing to import".to_string(),
            0 => "Ready to import".to_string(),
            1 => "How big is this drawing?".to_string(),
            n => format!("How big are these {n} drawings?"),
        };
        let counts = UNITS.map(|unit| {
            let picked = |d: &&Drawing| d.unit == unit && d.why.is_none();
            drawings.clone().filter(picked).count()
        });
        self.headline(ui, &title, self.sizes_intro(), t);
        if kind == Kind::One || !self.has_drawings() {
            return;
        }
        let line = Rect::from_min_size(ui.cursor().min, vec2(kind.width(), LINE));
        ui.allocate_rect(line, Sense::hover());
        let mut all = None;
        for (unit, count) in UNITS.into_iter().zip(counts) {
            let left = line.left() + kind.place(unit).x;
            let column = Rect::from_min_size(pos2(left, line.top()), vec2(kind.choice().x, LINE));
            let mut ui = ui.new_child(
                egui::UiBuilder::new()
                    .id_salt(("unit", unit == LengthUnit::In))
                    .max_rect(column)
                    .layout(Layout::left_to_right(Align::Center)),
            );
            let name = unit_name(unit);
            // Few rows are counted at a glance.
            let text = match kind {
                Kind::Low => format!("{name} \u{b7} {count}"),
                Kind::One | Kind::Large => name.to_string(),
            };
            let font = metrics::section_title();
            ui.label(RichText::new(text).font(font).color(t.text));
            let r = ui.button("Use for all");
            let label = format!("Use {} for all", name.to_lowercase());
            set_name(&ui, &r, &label);
            let hint = format!(
                "Sets {} for every drawing in this window.\nUse it when all of them come from the same program. You can still change single ones after that.",
                name.to_lowercase()
            );
            card(&r, &label, &hint, None, false);
            if fresh_click(&r) {
                all = Some(unit);
            }
        }
        if let Some(unit) = all {
            self.all_units(unit);
        }
    }

    /// Draws the row of the file `file`: its picture, its name and its two
    /// sizes, or why it cannot be imported.
    pub(super) fn drawing(&mut self, ui: &mut Ui, file: usize, marked: Option<At>, t: &Tokens) {
        let kind = self.kind();
        let origin = ui.max_rect().min + vec2(0.0, ROOM);
        let f = &self.files[file];
        let drawing = f.drawing();
        let pic = Rect::from_min_size(origin, kind.picture());
        picture(ui, pic, kind, drawing, t);

        // The name: under the one picture, else beside it.
        let (place, rows) = match kind {
            Kind::One => {
                let size = vec2(pic.width(), metrics::CONTROL);
                (Rect::from_min_size(pic.left_bottom(), size), 1)
            }
            Kind::Large => (name_column(pic), 4),
            Kind::Low => (name_column(pic), 2),
        };
        let cannot = match &f.state {
            State::Failed(why) => Some(why.as_str()),
            _ => drawing
                .and_then(|d| d.why.as_ref())
                .map(|w| w.reason.as_str()),
        };
        let ink = if cannot.is_some() { t.text_dim } else { t.text };
        let mut job = LayoutJob::simple(f.name.clone(), metrics::body(), ink, place.width());
        job.wrap.max_rows = rows;
        let galley = ui.painter().layout_job(job);
        let align = match kind {
            Kind::One => Align2::CENTER_CENTER,
            Kind::Large | Kind::Low => Align2::LEFT_CENTER,
        };
        let at = align.align_size_within_rect(galley.size(), place).min;
        ui.painter().galley(at, galley, ink);
        let r = ui.interact(
            pic.union(place),
            ui.scope_id().with("drawing"),
            Sense::HOVER,
        );
        let role = egui::accesskit::Role::Image;
        r.widget_info(|| egui::WidgetInfo::labeled(role, true, f.spoken()));
        let broken = drawing.is_some_and(|d| matches!(d.pic, Pic::Broken));
        let what = match broken {
            true => "Something went wrong while I drew its picture. You can still import it.",
            false => {
                "All lines of the drawing, each in the colour of the file. The picture is the same for both sizes."
            }
        };
        card(&r, &f.name, what, cannot, false);

        let choices = UNITS.map(|unit| {
            let size = kind.choice();
            Rect::from_min_size(origin + kind.place(unit), size)
        });
        if let Some(why) = cannot {
            let place = choices[0].union(choices[1]);
            let mut job = LayoutJob::simple(
                why.to_string(),
                metrics::secondary(),
                t.text_dim,
                place.width(),
            );
            // The hover card has all of it.
            job.wrap.max_rows = if kind == Kind::Low { 2 } else { 4 };
            let galley = ui.painter().layout_job(job);
            let at = Align2::LEFT_CENTER.align_size_within_rect(galley.size(), place);
            ui.painter().galley(at.min, galley, t.text_dim);
        }
        let mut clicked = None;
        if let Some(d) = drawing.filter(|_| cannot.is_none()) {
            for (unit, rect) in UNITS.into_iter().zip(choices) {
                let choice = Choice {
                    file: &f.name,
                    unit,
                    size: d.look.size,
                    on: d.unit == unit,
                    why: d.unlikely(unit),
                    other: d.unlikely(match unit {
                        LengthUnit::Mm => LengthUnit::In,
                        LengthUnit::In => LengthUnit::Mm,
                    }),
                    kind,
                };
                if choice.show(ui, rect, t) {
                    clicked = Some(unit);
                }
            }
        }
        if marked == Some(At { file, page: 0 }) {
            let picked = drawing.map_or(LengthUnit::Mm, |d| d.unit);
            let on = match kind {
                Kind::One => choices[usize::from(picked == LengthUnit::In)],
                Kind::Large | Kind::Low => pic.union(choices[1]),
            };
            let line = Stroke::new(metrics::SPACE_2, t.accent_layout);
            let ring = on.expand(ROOM);
            ui.painter()
                .rect_stroke(ring, t.radius, line, StrokeKind::Inside);
        }
        if let Some(unit) = clicked {
            ui.memory_mut(|m| m.request_focus(list_id()));
            self.set_unit(file, unit);
        }
    }
}

/// The room for a name right of the picture in `picture`.
fn name_column(picture: Rect) -> Rect {
    let left = picture.right() + GAP;
    Rect::from_min_size(pos2(left, picture.top()), vec2(NAME_W, picture.height()))
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Nothing of a row lies on something else, and it fits its height.
    #[test]
    fn the_parts_of_a_row_have_their_room() {
        for kind in [Kind::One, Kind::Large, Kind::Low] {
            let row =
                Rect::from_min_size(Pos2::ZERO, vec2(kind.width(), kind.pitch() - 2.0 * ROOM));
            let picture = Rect::from_min_size(Pos2::ZERO, kind.picture());
            let [mm, inch] =
                UNITS.map(|unit| Rect::from_min_size(Pos2::ZERO + kind.place(unit), kind.choice()));
            for part in [picture, mm, inch] {
                assert!(row.contains_rect(part), "{kind:?}: {part:?} in {row:?}");
            }
            assert!(!picture.intersects(mm) && !mm.intersects(inch), "{kind:?}");
            if kind != Kind::One {
                let name = name_column(picture);
                assert!(!name.intersects(picture) && !name.intersects(mm));
            }
        }
        // The lower rows are lower.
        assert!(Kind::Low.pitch() < Kind::Large.pitch());
    }

    /// Where the parts of a row stand, in points.
    #[test]
    fn the_columns_of_a_row_have_their_places() {
        for (kind, name, mm, inch, size) in [
            (Kind::One, None, [192.0, 0.0], [192.0, 88.0], [560.0, 180.0]),
            (
                Kind::Large,
                Some([96.0, 216.0]),
                [228.0, 0.0],
                [448.0, 0.0],
                [672.0, 84.0],
            ),
            (
                Kind::Low,
                Some([64.0, 184.0]),
                [196.0, 0.0],
                [472.0, 0.0],
                [752.0, 56.0],
            ),
        ] {
            assert_eq!(kind.place(LengthUnit::Mm), vec2(mm[0], mm[1]), "{kind:?}");
            assert_eq!(kind.place(LengthUnit::In), vec2(inch[0], inch[1]));
            assert_eq!([kind.width(), kind.pitch()], size, "{kind:?}");
            if let Some(name) = name {
                let place = name_column(Rect::from_min_size(Pos2::ZERO, kind.picture()));
                assert_eq!([place.left(), place.right()], name, "{kind:?}");
            }
        }
    }

    /// "Probably the wrong one" only against a size with nothing against it.
    #[test]
    fn a_card_calls_a_size_wrong_only_beside_a_good_one() {
        let all = [
            Unlikely::LargerThanYour(Sheet::Mat),
            Unlikely::LargerThanYour(Sheet::Roll),
            Unlikely::VerySmall,
        ];
        let card = |why, other| choice_card("1 x 1 mm (0.04 x 0.04 in)", why, other);
        for why in all {
            assert!(card(Some(why), None).contains("probably the wrong one"));
            assert!(!card(None, Some(why)).contains("probably"));
            for other in all {
                let text = card(Some(why), Some(other));
                assert!(!text.contains("probably"), "{why:?} {other:?}: {text}");
                assert!(text.contains("after the import"), "{why:?}: {text}");
            }
        }
    }

    #[test]
    fn a_picture_is_as_large_as_its_box() {
        assert_eq!(Kind::Large.longer_side([120.0, 60.0]), 68.0);
        // A single line, and sizes far from those of a mat.
        for size in [[80.0, 0.0], [0.0, 1e-9], [1e8, 3.0]] {
            let side = Kind::Low.longer_side(size);
            assert!((16.0..=44.0).contains(&side), "{size:?}: {side}");
        }
    }
}
