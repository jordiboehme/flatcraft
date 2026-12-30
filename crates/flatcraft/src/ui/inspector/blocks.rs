//! The building blocks of the side panels: the job line, a section that
//! folds to a one-line summary, a row with its change dot and reset arrow,
//! and a hint card. Every panel is made of these, so they look and behave
//! the same everywhere.

use std::collections::BTreeMap;

use egui::{Align, Color32, FontId, Id, Layout, Rect, Response, RichText, Sense, Ui, vec2};

use super::super::groups;
use super::super::icons::{self, Icon};
use super::super::rails::Dot;
use super::super::settings::set_name;
use super::super::theme::Tokens;
use super::super::{Action, metrics};

// ---------------------------------------------------------------- job line

/// What the job line says: plotter, material, mat and strategy, and the
/// state dot of the job.
#[derive(Debug, Clone, PartialEq)]
pub struct JobSummary {
    pub plotter: String,
    /// A shorter name of the plotter for the line, when its preset has
    /// one (the model of a USB plotter, "Cameo 2").
    pub plotter_short: Option<String>,
    pub material: String,
    pub mat: String,
    pub strategy: String,
    pub dot: Dot,
    /// Objects are selected: a click shows the Job panel over them.
    pub selection: bool,
    /// The Job panel shows over a selection: a click goes back.
    pub open: bool,
}

impl JobSummary {
    /// "Cameo 2 · Vinyl (permanent) · 12x12 · Quality".
    pub fn text(&self) -> String {
        [&self.plotter, &self.material, &self.mat, &self.strategy]
            .map(String::as_str)
            .join(" · ")
    }

    /// The accessible name of the job line.
    pub fn name(&self) -> String {
        format!("Job: {}", self.text())
    }
}

/// The card of the job line.
pub fn job_line_card(s: &JobSummary) -> String {
    let back = if s.open {
        "You see the Job panel over your selection now. Click again, or press Esc, to go back to the selection."
    } else if s.selection {
        "Click it to see only the job, over your selection. Click again, or press Esc, to go back to the selection."
    } else {
        "Nothing is selected, so the Job panel is right below. Select objects to choose what is cut of them; then a click shows the job."
    };
    let card =
        format!("The job: its plotter, its material, its mat and the order of the cut.\n{back}");
    let card = groups::with_note(&card, &format!("\n\nNow: {}.", s.text()));
    groups::with_note(&card, &format!(" {}.", s.dot.label()))
}

/// The height of the job line: one panel row.
pub const JOB_LINE_H: f32 = metrics::ROW;

/// What the job line did this frame.
pub struct JobLine {
    /// The job part (the dot, the summary and its chevron).
    pub job: Response,
    /// The panel's collapse button at its right end.
    pub collapse: Response,
}

/// The job line: one bordered element a row high. On the left the job
/// part, a button of its own: the state dot, the summary on one line (cut
/// short with "...", the card holds all of it) and a chevron. On the right,
/// after a thin divider, the panel's collapse button.
pub fn job_line(
    ui: &mut Ui,
    s: &JobSummary,
    t: &Tokens,
    collapse_name: &str,
    collapse_card: &str,
) -> JobLine {
    let w = ui.available_width();
    let (rect, _) = ui.allocate_exact_size(vec2(w, JOB_LINE_H), Sense::hover());
    let side = metrics::ICON_BUTTON + metrics::SPACE_4;
    let job_rect = Rect::from_min_max(rect.min, egui::pos2(rect.right() - side, rect.bottom()));
    let fold_rect = Rect::from_min_max(egui::pos2(rect.right() - side, rect.top()), rect.max);
    // With nothing selected the Job panel is already below: the line only
    // shows, a click does nothing.
    let sense = if s.selection {
        Sense::click()
    } else {
        Sense::hover()
    };
    let resp = ui.interact(job_rect, Id::unique("flatcraft-job-line"), sense);
    let name = s.name();
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name.as_str()));
    set_name(ui, &resp, &name);
    let fold = ui.interact(
        fold_rect,
        Id::unique("flatcraft-job-line-fold"),
        Sense::click(),
    );
    fold.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, collapse_name));
    set_name(ui, &fold, collapse_name);
    if ui.is_rect_visible(rect) {
        let p = ui.painter();
        let hovered = resp.hovered() && s.selection;
        let border = if s.open {
            t.accent_layout
        } else if hovered || fold.hovered() {
            t.text_dim
        } else {
            t.border
        };
        p.rect(
            rect.shrink(0.5),
            t.radius,
            t.panel,
            egui::Stroke::NONE,
            egui::StrokeKind::Inside,
        );
        // Hover is a light fill on the part under the pointer.
        if hovered {
            p.rect_filled(
                job_rect.shrink(1.0),
                egui::CornerRadius {
                    nw: t.radius,
                    sw: t.radius,
                    ne: 0,
                    se: 0,
                },
                t.surface,
            );
        }
        if fold.hovered() {
            p.rect_filled(
                fold_rect.shrink(1.0),
                egui::CornerRadius {
                    nw: 0,
                    sw: 0,
                    ne: t.radius,
                    se: t.radius,
                },
                t.surface,
            );
        }
        p.rect_stroke(
            rect.shrink(0.5),
            t.radius,
            egui::Stroke::new(1.0, border),
            egui::StrokeKind::Inside,
        );
        p.vline(
            fold_rect.left(),
            rect.y_range().shrink(metrics::SPACE_4),
            egui::Stroke::new(1.0, t.border),
        );
        let dot = rect.left_center() + vec2(metrics::SPACE_12, 0.0);
        p.circle_filled(dot, 4.0, dot_colour(s.dot, t));
        // Down opens the Job view over the selection, left goes back. No
        // chevron with nothing selected (nothing to open).
        let size = metrics::ICON_SMALL;
        let mut right = job_rect.right() - metrics::SPACE_8;
        let icon = match (s.selection, s.open) {
            (false, _) => None,
            (true, false) => Some(Icon::ChevronDown),
            (true, true) => Some(Icon::ChevronLeft),
        };
        if let Some(icon) = icon {
            let tex = icons::texture(ui.ctx(), icon, size);
            let icon_rect = Rect::from_center_size(
                egui::pos2(right - size / 2.0, rect.center().y),
                vec2(size, size),
            );
            p.image(
                tex.id(),
                icon_rect,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                t.text_dim,
            );
            right = icon_rect.left() - metrics::SPACE_4;
        }
        let left = dot.x + metrics::SPACE_8;
        line_parts(
            p,
            s,
            metrics::body(),
            t.text,
            egui::pos2(left, rect.center().y),
            (right - left).max(0.0),
        );
        let icon = metrics::ICON_COMPACT;
        let ink = if fold.hovered() { t.text } else { t.text_dim };
        let tex = icons::texture_colored(ui.ctx(), Icon::PanelRightClose, icon, ink);
        p.image(
            tex.id(),
            Rect::from_center_size(fold_rect.center(), vec2(icon, icon)),
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            egui::Color32::WHITE,
        );
    }
    let resp = if s.selection {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    groups::card(&resp, "Job", &job_line_card(s), None, false);
    groups::card(&fold, collapse_name, collapse_card, None, false);
    JobLine {
        job: resp,
        collapse: fold,
    }
}

/// The separator between the parts of the job line.
const SEP: &str = " · ";

/// A preset's short name: its name before a part in brackets
/// ("Cardstock" for "Cardstock (heavy, about 250-300 g/m2)").
pub fn short_name(name: &str) -> &str {
    name.split(" (").next().unwrap_or(name).trim()
}

/// Paints the job line's parts from `at`, within `width`. The mat and the
/// strategy always show in full (they are short and they are what a
/// person checks after a change); the plotter and the material share the
/// rest, each cut short on its own with "...". Only when even the mat and
/// the strategy do not fit is the whole line cut short at its end.
fn line_parts(
    p: &egui::Painter,
    s: &JobSummary,
    font: FontId,
    color: Color32,
    at: egui::Pos2,
    width: f32,
) {
    let measure = |text: &str| {
        p.layout_no_wrap(text.to_string(), font.clone(), color)
            .size()
            .x
    };
    let plotter = s.plotter_short.as_deref().unwrap_or(&s.plotter);
    let sep = measure(SEP);
    let fixed = measure(&s.mat) + measure(&s.strategy) + 3.0 * sep;
    let room = width - fixed;
    // A material whose whole name does not fit shows its short name, the
    // part before the brackets ("Cardstock" for "Cardstock (heavy, ...)"),
    // so it is not cut off in the middle; the whole name is in the card.
    let material = if measure(plotter) + measure(&s.material) <= room {
        s.material.as_str()
    } else {
        short_name(&s.material)
    };
    let (pw, mw) = (measure(plotter), measure(material));
    // A part that needs less than half gives the rest to the other.
    let (pw, mw) = if pw + mw <= room {
        (pw, mw)
    } else if pw <= room / 2.0 {
        (pw, room - pw)
    } else if mw <= room / 2.0 {
        (room - mw, mw)
    } else {
        (room / 2.0, room / 2.0)
    };
    // Below a few letters a part says nothing: the whole line is cut short
    // (a part that is short by itself, like "File", is fine).
    let need = |w: f32, full: f32| w < full.min(metrics::SPACE_24);
    if need(pw, measure(plotter)) || need(mw, measure(material)) {
        one_line(
            p,
            &[plotter, material, &s.mat, &s.strategy].join(SEP),
            font,
            color,
            at,
            width,
            Align::LEFT,
        );
        return;
    }
    let mut x = at.x;
    let parts = [
        (plotter, pw + 0.5),
        (SEP, sep + 0.5),
        (material, mw + 0.5),
        (SEP, sep + 0.5),
        (s.mat.as_str(), f32::INFINITY),
        (SEP, sep + 0.5),
        (s.strategy.as_str(), f32::INFINITY),
    ];
    for (text, w) in parts {
        let r = one_line(
            p,
            text,
            font.clone(),
            color,
            egui::pos2(x, at.y),
            w,
            Align::LEFT,
        );
        x = r.right();
    }
}

/// The colour of a state dot.
pub fn dot_colour(d: Dot, t: &Tokens) -> Color32 {
    d.colour(t)
}

/// Paints the caret of something that folds, around `c`: right while folded,
/// down while open.
pub(crate) fn caret(p: &egui::Painter, c: egui::Pos2, open: bool, color: Color32) {
    let s = 3.5;
    let pts = if open {
        vec![
            c + vec2(-s, -s * 0.6),
            c + vec2(s, -s * 0.6),
            c + vec2(0.0, s * 0.8),
        ]
    } else {
        vec![
            c + vec2(-s * 0.6, -s),
            c + vec2(-s * 0.6, s),
            c + vec2(s * 0.8, 0.0),
        ]
    };
    p.add(egui::Shape::convex_polygon(pts, color, egui::Stroke::NONE));
}

/// Paints `text` on one line, at most `width` wide (cut short with "..."),
/// vertically centred on `at` and aligned at its x as `align` says.
/// Returns the painted rect.
pub(crate) fn one_line(
    p: &egui::Painter,
    text: &str,
    font: FontId,
    color: Color32,
    at: egui::Pos2,
    width: f32,
    align: Align,
) -> Rect {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, color);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    let galley = p.layout_job(job);
    let x = match align {
        Align::Max => at.x - galley.size().x,
        _ => at.x,
    };
    let pos = egui::pos2(x, at.y - galley.size().y / 2.0);
    let rect = Rect::from_min_size(pos, galley.size());
    p.galley(pos, galley, color);
    rect
}

// ---------------------------------------------------------------- sections

/// The open sections of the side panels, by id, as the person left them.
/// It lives in egui's memory so a section can read it while its body
/// borrows the panel state; the app seeds it from the preferences
/// ([`seed`]) and stores it back when it changed ([`take_changed`]).
#[derive(Debug, Clone, Default)]
struct Sections {
    open: BTreeMap<String, bool>,
    /// The ids opened or folded since the last [`take_changed`].
    changed: std::collections::BTreeSet<String>,
}

fn sections_id() -> Id {
    Id::unique("flatcraft-panel-sections")
}

/// Puts the stored open sections into `ctx`.
pub fn seed(ctx: &egui::Context, open: BTreeMap<String, bool>) {
    ctx.data_mut(|d| {
        d.insert_temp(
            sections_id(),
            Sections {
                open,
                changed: Default::default(),
            },
        );
    });
}

/// The sections opened or folded since the last call, with their new
/// state; `None` when there are none. Only these are stored, so another
/// window's choices for other sections are kept.
pub fn take_changed(ctx: &egui::Context) -> Option<BTreeMap<String, bool>> {
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<Sections>(sections_id());
        let changed = std::mem::take(&mut s.changed);
        (!changed.is_empty()).then(|| {
            changed
                .into_iter()
                .filter_map(|id| s.open.get(&id).map(|&o| (id, o)))
                .collect()
        })
    })
}

/// Whether the section `id` is open; `default` when the person never
/// opened or folded it.
pub fn is_open(ctx: &egui::Context, id: &str, default: bool) -> bool {
    ctx.data(|d| {
        d.get_temp::<Sections>(sections_id())
            .and_then(|s| s.open.get(id).copied())
            .unwrap_or(default)
    })
}

/// Opens or folds the section `id`.
pub fn set_open(ctx: &egui::Context, id: &str, open: bool) {
    ctx.data_mut(|d| {
        let s = d.get_temp_mut_or_default::<Sections>(sections_id());
        s.open.insert(id.to_string(), open);
        s.changed.insert(id.to_string());
    });
}

/// The height of a section header, in points. Fixed, so a changed
/// summary never moves what is below it.
pub const HEADER_H: f32 = metrics::SECTION_HEADER;

/// The id of a section's Advanced part.
pub fn advanced_id(id: &str) -> String {
    format!("{id}.advanced")
}

/// A section: a header with the title and, while folded, a one-line
/// summary on the right, then the body while open. `card` says what the
/// section holds (its hover card). An `advanced` part shows folded at the
/// end of the body, under its own header. Returns whether it is open.
#[allow(clippy::too_many_arguments)]
pub fn section(
    ui: &mut Ui,
    id: &str,
    title: &str,
    card: &str,
    summary: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui),
    advanced: Option<&mut dyn FnMut(&mut Ui)>,
) -> bool {
    section_named(
        ui,
        id,
        title,
        title,
        card,
        summary,
        default_open,
        body,
        advanced,
    )
}

/// [`section`] whose header has the accessible name `name` instead of its
/// title, for a title another control of the window already has (the
/// ribbon's Arrange group and the object inspector's Arrange section).
#[allow(clippy::too_many_arguments)]
pub fn section_named(
    ui: &mut Ui,
    id: &str,
    title: &str,
    name: &str,
    card: &str,
    summary: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui),
    advanced: Option<&mut dyn FnMut(&mut Ui)>,
) -> bool {
    section_kind(
        ui,
        id,
        title,
        name,
        card,
        summary,
        default_open,
        Kind::Section,
        body,
        advanced,
    )
}

/// [`section`] whose header says `live` while it is open: a state that
/// comes and goes ("checking...") sits in the header's one line, so the
/// body never changes height for it. Folded, the header shows `summary`
/// as usual. The live text is also a label for screen readers.
#[allow(clippy::too_many_arguments)]
pub fn section_live(
    ui: &mut Ui,
    id: &str,
    title: &str,
    card: &str,
    summary: &str,
    live: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    section_live_named(
        ui,
        id,
        title,
        title,
        card,
        summary,
        live,
        default_open,
        body,
    )
}

/// [`section_live`] whose header has the accessible name `name`.
#[allow(clippy::too_many_arguments)]
pub fn section_live_named(
    ui: &mut Ui,
    id: &str,
    title: &str,
    name: &str,
    card: &str,
    summary: &str,
    live: &str,
    default_open: bool,
    body: impl FnOnce(&mut Ui),
) -> bool {
    section_kind(
        ui,
        id,
        title,
        name,
        card,
        summary,
        default_open,
        Kind::Live(live),
        body,
        None,
    )
}

/// A line across the panel, as the headers have it, for rows after a
/// section that have no header of their own.
pub fn rule(ui: &mut Ui) {
    let size = vec2(ui.available_width(), metrics::SPACE_8);
    let (rect, _) = ui.allocate_exact_size(size, Sense::hover());
    let stroke = egui::Stroke::new(1.0, tokens(ui).border);
    ui.painter().hline(rect.x_range(), rect.center().y, stroke);
}

/// What a header is.
#[derive(Clone, Copy, PartialEq, Eq)]
enum Kind<'a> {
    /// A section's header: the summary shows while folded.
    Section,
    /// A section's header that shows this text while open.
    Live(&'a str),
    /// The header of a section's Advanced part.
    Sub,
}

#[allow(clippy::too_many_arguments)]
fn section_kind(
    ui: &mut Ui,
    id: &str,
    title: &str,
    name: &str,
    card: &str,
    summary: &str,
    default_open: bool,
    kind: Kind<'_>,
    body: impl FnOnce(&mut Ui),
    advanced: Option<&mut dyn FnMut(&mut Ui)>,
) -> bool {
    let open = header(ui, id, title, name, card, summary, default_open, kind);
    if open {
        clear_labels(ui);
        body(ui);
        if let Some(advanced) = advanced {
            let id = advanced_id(id);
            let card = format!(
                "Settings of {title} you rarely need. They are folded so the common ones stay in view."
            );
            if header(ui, &id, "Advanced", "Advanced", &card, "", false, Kind::Sub) {
                advanced(ui);
            }
        }
        clear_labels(ui);
    }
    open
}

/// The header of a section (or of its Advanced part, `sub`). Returns
/// whether the section is open after this frame's click.
#[allow(clippy::too_many_arguments)]
fn header(
    ui: &mut Ui,
    id: &str,
    title: &str,
    name: &str,
    card: &str,
    summary: &str,
    default_open: bool,
    kind: Kind<'_>,
) -> bool {
    let open = is_open(ui.ctx(), id, default_open);
    let open = header_row(ui, title, name, card, summary, open, kind);
    if open != is_open(ui.ctx(), id, default_open) {
        set_open(ui.ctx(), id, open);
    }
    open
}

/// Draws a header with the state `open` and returns it after a click.
fn header_row(
    ui: &mut Ui,
    title: &str,
    name: &str,
    card: &str,
    summary: &str,
    mut open: bool,
    kind: Kind<'_>,
) -> bool {
    let sub = kind == Kind::Sub;
    let w = ui.available_width();
    let h = if sub { metrics::SUB_HEADER } else { HEADER_H };
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::click());
    if resp.clicked() {
        open = !open;
    }
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Button, true, name));
    set_name(ui, &resp, name);
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_expanded(open);
    });
    if ui.is_rect_visible(rect) {
        let tk = tokens(ui);
        let (ink, dim, rule) = (tk.text, tk.text_dim, tk.border);
        let p = ui.painter();
        if !sub {
            p.hline(rect.x_range(), rect.top(), egui::Stroke::new(1.0, rule));
        }
        let c = egui::pos2(rect.left() + 5.0, rect.center().y);
        caret(p, c, open, if resp.hovered() { ink } else { dim });
        let font = if sub {
            metrics::subsection_title()
        } else {
            metrics::section_title()
        };
        let color = if sub { dim } else { ink };
        let left = rect.left() + metrics::CARET_SLOT;
        let t = one_line(
            p,
            title,
            font,
            color,
            egui::pos2(left, rect.center().y),
            (rect.right() - left).max(0.0),
            Align::LEFT,
        );
        let (shown, live) = match (open, kind) {
            (false, _) => (summary, false),
            (true, Kind::Live(l)) => (l, true),
            (true, _) => ("", false),
        };
        if !shown.is_empty() {
            let room = rect.right() - t.right() - metrics::SPACE_16;
            if room > metrics::SPACE_12 {
                let fitted = fit_parts(p, shown, metrics::secondary(), room);
                let r = one_line(
                    p,
                    &fitted,
                    metrics::secondary(),
                    dim,
                    egui::pos2(rect.right(), rect.center().y),
                    room,
                    Align::Max,
                );
                if live {
                    let node = ui.interact(r, resp.id.with("summary"), Sense::hover());
                    node.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, shown));
                    set_name(ui, &node, shown);
                }
            }
        }
    }
    let resp = resp.on_hover_cursor(egui::CursorIcon::PointingHand);
    let what = if open {
        "A click folds it."
    } else {
        "A click opens it."
    };
    let mut text = groups::with_more(card, what);
    // "..." waits for a run, and the card says so already.
    if !summary.is_empty() && summary != "..." {
        let dot = if summary.ends_with("...") { "" } else { "." };
        text = groups::with_note(&text, &format!("\n\nNow: {summary}{dot}"));
    }
    groups::card(&resp, title, &text, None, false);
    open
}

/// A summary of parts ("blade 3 · overcut 0.5 mm · track enhancing") that
/// fits `width`: whole parts from the front, then "..." for the rest, so
/// a header never ends in half a number. Text that fits, or whose first
/// part alone does not, comes back as it is (and is cut short on its
/// line as before). The whole summary is in the header's hover card.
pub(crate) fn fit_parts(p: &egui::Painter, text: &str, font: FontId, width: f32) -> String {
    const SEP: &str = " \u{b7} ";
    let wide = |s: &str| {
        p.layout_no_wrap(s.to_string(), font.clone(), Color32::WHITE)
            .size()
            .x
    };
    if wide(text) <= width {
        return text.to_string();
    }
    let parts: Vec<&str> = text.split(SEP).collect();
    let mut kept = String::new();
    for (i, part) in parts.iter().enumerate() {
        let next = if i == 0 {
            (*part).to_string()
        } else {
            format!("{kept}{SEP}{part}")
        };
        if wide(&format!("{next}{SEP}...")) > width {
            break;
        }
        kept = next;
    }
    if kept.is_empty() {
        text.to_string()
    } else {
        format!("{kept}{SEP}...")
    }
}

/// The tokens of the theme `ui` draws in.
pub(crate) fn tokens(ui: &Ui) -> Tokens {
    if ui.visuals().dark_mode {
        Tokens::dark()
    } else {
        Tokens::light()
    }
}

/// A line that is always there, one row high, with `text` (maybe empty)
/// on it: a state that comes and goes ("Checking...") never moves what
/// is below it. The text is cut short on its one line.
pub fn status_line(ui: &mut Ui, text: &str, color: Color32) -> Response {
    let h = metrics::ROW;
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, h), Sense::hover());
    if !text.is_empty() {
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, text));
        set_name(ui, &resp, text);
        one_line(
            ui.painter(),
            text,
            metrics::secondary(),
            color,
            egui::pos2(rect.left(), rect.center().y),
            w,
            Align::LEFT,
        );
    }
    resp
}

/// A line of text in normal ink, one row high, with its hover card: a
/// count or a state to read, not a control. For screen readers it is a
/// read-only field named `name` whose value is `text`, as in
/// [`value_row`]. The text is cut short on its one line.
pub fn text_line(ui: &mut Ui, name: &str, text: &str, card: &str) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, metrics::ROW), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, name));
    set_name(ui, &resp, name);
    ui.ctx().accesskit_node_builder(resp.id, |node| {
        node.set_read_only();
        node.set_value(text);
    });
    let ink = tokens(ui).text;
    one_line(
        ui.painter(),
        text,
        metrics::body(),
        ink,
        egui::pos2(rect.left(), rect.center().y),
        w,
        Align::LEFT,
    );
    groups::card(&resp, name, card, None, false);
    resp
}

/// A line of text buttons from the section's left edge, one row high
/// (more rows when the panel is narrow), for actions that belong to the
/// line above it.
pub fn buttons_line(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    let pad = (metrics::ROW - metrics::CONTROL) / 2.0;
    ui.add_space(pad);
    ui.horizontal_wrapped(|ui| {
        ui.spacing_mut().item_spacing = vec2(metrics::SPACE_4, pad + pad);
        add(ui);
    });
    ui.add_space(pad);
}

/// A status in a buttons line, as tall as a button so the line keeps its
/// height: quiet text with a dot before it, no fill and no edge, so it
/// never looks like a button. It takes no click; its card is titled
/// `text`.
pub fn chip(ui: &mut Ui, text: &str, card: &str) -> Response {
    let t = tokens(ui);
    let galley = ui
        .painter()
        .layout_no_wrap(text.to_string(), metrics::body(), t.text_dim);
    let size = vec2(metrics::DOT_SLOT + galley.size().x, metrics::CONTROL);
    let (rect, r) = ui.allocate_exact_size(size, Sense::hover());
    let mid = rect.center().y;
    ui.painter().circle_filled(
        egui::pos2(rect.min.x + metrics::DOT_SLOT / 2.0, mid),
        metrics::SPACE_4 * 0.75,
        t.text_dim,
    );
    let at = egui::pos2(rect.min.x + metrics::DOT_SLOT, mid - galley.size().y / 2.0);
    ui.painter().galley(at, galley, t.text_dim);
    r.widget_info(|| egui::WidgetInfo::labeled(egui::accesskit::Role::Label, true, text));
    groups::card(&r, text, card, None, false);
    r
}

/// A short dimmed line inside a section (an explanation, a "why").
pub fn note(ui: &mut Ui, text: &str, color: Color32) -> Response {
    ui.add(
        egui::Label::new(
            RichText::new(text)
                .size(metrics::TEXT_SECONDARY)
                .color(color),
        )
        .wrap(),
    )
}

// ---------------------------------------------------------------- rows

/// Where a value comes from, for the change dot: the source's name (for
/// example "the material Vinyl (permanent)"), its value, whether the
/// shown value differs from it, and the action that puts it back.
#[derive(Debug, Clone)]
pub struct SourceValue {
    pub label: String,
    pub value: String,
    pub changed: bool,
    pub reset: Action,
}

/// What a row did this frame.
pub struct RowResponse {
    /// The value widget.
    pub widget: Response,
    /// The reset arrow was clicked: run this.
    pub reset: Option<Action>,
}

/// The width of the change dot's slot.
const DOT_W: f32 = metrics::DOT_SLOT;

fn label_column_id(ui: &Ui) -> Id {
    ui.scope_id().with("flatcraft-label-column")
}

/// Sets the label column of the rows that follow in this section: as
/// wide as the longest of `labels` (within `metrics::LABEL_MIN` and
/// `LABEL_MAX`). Every section calls it first with all its labels, so
/// its rows line up and the column never changes from frame to frame.
pub fn labels(ui: &Ui, labels: &[&str]) {
    let w = label_column_of(ui, labels);
    let id = label_column_id(ui);
    ui.ctx().data_mut(|d| d.insert_temp(id, w));
}

/// [`labels`] without the upper limit, for a short list of the Prepare bar
/// whose labels are longer than a panel's: they show whole.
pub fn labels_whole(ui: &Ui, labels: &[&str]) {
    let w = metrics::label_column(0.0).max((widest_label(ui, labels) + metrics::SPACE_8).ceil());
    let id = label_column_id(ui);
    ui.ctx().data_mut(|d| d.insert_temp(id, w));
}

/// The label column [`labels`] sets for `labels`, without setting it.
pub fn label_column_of(ui: &Ui, labels: &[&str]) -> f32 {
    metrics::label_column(widest_label(ui, labels))
}

fn widest_label(ui: &Ui, labels: &[&str]) -> f32 {
    let font = metrics::body();
    labels
        .iter()
        .map(|l| {
            ui.painter()
                .layout_no_wrap((*l).to_string(), font.clone(), Color32::PLACEHOLDER)
                .size()
                .x
        })
        .fold(0.0, f32::max)
}

/// Forgets the label column (a section's end).
fn clear_labels(ui: &Ui) {
    let id = label_column_id(ui);
    ui.ctx().data_mut(|d| d.remove::<f32>(id));
}

/// The label column of a row labelled `label`: the section's, or one that
/// fits this label alone.
pub fn label_width(ui: &Ui, label: &str) -> f32 {
    let id = label_column_id(ui);
    ui.ctx().data(|d| d.get_temp::<f32>(id)).unwrap_or_else(|| {
        let w = ui
            .painter()
            .layout_no_wrap(label.to_string(), metrics::body(), Color32::PLACEHOLDER)
            .size()
            .x;
        metrics::label_column(w)
    })
}

/// Sets the panel spacing on `ui`: controls [`metrics::CONTROL`] tall and
/// no automatic room between widgets (rows and headers carry their own).
pub fn panel_spacing(ui: &mut Ui) {
    let s = ui.spacing_mut();
    s.interact_size.y = metrics::CONTROL;
    s.button_padding.y = metrics::SPACE_2;
    s.item_spacing.y = 0.0;
}

/// A row: the dimmed label, the change dot, the value widget and the
/// reset arrow. The widget gets the row's name (with "(modified)" while
/// the value differs from its source) and the hover card `card`, plus a
/// sentence on the source.
pub fn row(
    ui: &mut Ui,
    label: &str,
    card: &str,
    source: Option<SourceValue>,
    widget: impl FnOnce(&mut Ui) -> Response,
) -> RowResponse {
    row_dimmed(ui, label, card, None, source, widget)
}

/// [`row`] for a widget that may be dimmed: `why` says why and what to do
/// (the widget itself draws dimmed).
pub fn row_dimmed(
    ui: &mut Ui,
    label: &str,
    card: &str,
    why: Option<&str>,
    source: Option<SourceValue>,
    widget: impl FnOnce(&mut Ui) -> Response,
) -> RowResponse {
    let h = metrics::CONTROL;
    let w = ui.available_width();
    let changed = source.as_ref().is_some_and(|s| s.changed);
    let reset_w = h + metrics::SPACE_4;
    let label_w = label_width(ui, label);
    let mut reset = None;
    let mut out = None;
    let card = match &source {
        Some(s) if s.changed => groups::with_note(
            card,
            &format!(
                " Changed: {} says {}. The arrow puts it back.",
                s.label, s.value
            ),
        ),
        Some(s) => groups::with_note(
            card,
            &format!(" Unchanged: {} says {} too.", s.label, s.value),
        ),
        None => card.to_string(),
    };
    let (row_rect, _) = ui.allocate_exact_size(vec2(w, metrics::ROW), Sense::hover());
    let builder = egui::UiBuilder::new()
        .max_rect(row_rect)
        .layout(Layout::left_to_right(Align::Center));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (lr, lresp) = ui.allocate_exact_size(vec2(label_w, h), Sense::hover());
        let dim = tokens(ui).text_dim;
        one_line(
            ui.painter(),
            label,
            metrics::body(),
            dim,
            egui::pos2(lr.left(), lr.center().y),
            lr.width() - metrics::SPACE_4,
            Align::LEFT,
        );
        groups::card(&lresp, label, &card, why, false);
        let (dr, dresp) = ui.allocate_exact_size(vec2(DOT_W, h), Sense::hover());
        if changed {
            let color = tokens(ui).changed;
            ui.painter().circle_filled(dr.center(), 3.5, color);
            if let Some(s) = &source {
                groups::card(
                    &dresp,
                    "Changed",
                    &groups::kept(&format!(
                        "{label} differs from {}, which says {}.",
                        s.label, s.value
                    )),
                    None,
                    false,
                );
            }
        }
        let ww = (ui.available_width() - reset_w).max(metrics::CONTROL);
        let r = ui
            .allocate_ui_with_layout(vec2(ww, h), Layout::left_to_right(Align::Center), |ui| {
                ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
                widget(ui)
            })
            .inner;
        let name = if changed {
            format!("{label} (modified)")
        } else {
            label.to_string()
        };
        set_name(ui, &r, &name);
        groups::card(&r, label, &card, why, false);
        // A wide widget without a value to reset may use the room of the arrow.
        let room = ui.available_width().max(0.0);
        if source.is_some() || room > metrics::SPACE_4 {
            ui.add_space(metrics::SPACE_4);
        }
        match &source {
            Some(s) if s.changed => {
                let name = format!("Reset {}", label.to_lowercase());
                let b = reset_button(ui, &name);
                groups::card(
                    &b,
                    &name,
                    &groups::kept(&format!(
                        "Puts back {} from {}. One step to undo.",
                        s.value, s.label
                    )),
                    None,
                    false,
                );
                if b.clicked() {
                    reset = Some(s.reset.clone());
                }
            }
            Some(_) => {
                ui.allocate_exact_size(vec2(h, h), Sense::hover());
            }
            None => {
                let left = ui.available_width().clamp(0.0, h);
                ui.allocate_exact_size(vec2(left, h), Sense::hover());
            }
        }
        out = Some(r);
    });
    RowResponse {
        widget: out.expect("the row draws its widget"),
        reset,
    }
}

/// A switch row: a switch and its label on one [`metrics::ROW`], the
/// whole row one click target, so a long label is never cut short in a
/// label column. The switch is a [`metrics::ICON_COMPACT`] box with a tick
/// while it is on, centred in a [`metrics::CONTROL`] square. It reads as
/// a checkbox named `label`, with its state, to a screen reader. With
/// `why` it is dimmed and takes no click, and its hover card says `why`
/// first, as every dimmed row's does. Returns the row; a click on it means "switch it".
pub fn switch_row(ui: &mut Ui, label: &str, card: &str, on: bool, why: Option<&str>) -> Response {
    let enabled = why.is_none();
    let resp = ui
        .add_enabled_ui(enabled, |ui| {
            let w = ui.available_width();
            let (rect, resp) = ui.allocate_exact_size(vec2(w, metrics::ROW), Sense::click());
            resp.widget_info(|| {
                egui::WidgetInfo::selected(egui::accesskit::Role::CheckBox, enabled, on, label)
            });
            set_name(ui, &resp, label);
            if ui.is_rect_visible(rect) {
                let tk = tokens(ui);
                let v = ui.style().interact(&resp);
                let slot = Rect::from_min_size(
                    egui::pos2(rect.left(), rect.center().y - metrics::CONTROL / 2.0),
                    vec2(metrics::CONTROL, metrics::CONTROL),
                );
                tick_box(ui, slot, v, on, tk.text);
                let p = ui.painter();
                let left = slot.right() + metrics::SPACE_4;
                one_line(
                    p,
                    label,
                    metrics::body(),
                    tk.text,
                    egui::pos2(left, rect.center().y),
                    (rect.right() - left).max(0.0),
                    Align::LEFT,
                );
            }
            resp
        })
        .inner;
    let resp = if enabled {
        resp.on_hover_cursor(egui::CursorIcon::PointingHand)
    } else {
        resp
    };
    groups::card(&resp, label, card, why, false);
    resp
}

/// Paints a tick box of [`metrics::ICON_COMPACT`] in the middle of `slot`,
/// with its tick in `ink` while it is `on`: for a row that is one click
/// target with its box.
pub fn tick_box(ui: &Ui, slot: Rect, v: &egui::style::WidgetVisuals, on: bool, ink: Color32) {
    let size = metrics::ICON_COMPACT;
    let b = Rect::from_center_size(slot.center(), vec2(size, size));
    let p = ui.painter();
    let edge = egui::Stroke::new(metrics::HAIRLINE, tokens(ui).field_border);
    let inside = egui::StrokeKind::Inside;
    p.rect(b, v.corner_radius, v.bg_fill, edge, inside);
    if on {
        let c = b.shrink(metrics::SPACE_4);
        p.line(
            vec![
                egui::pos2(c.left(), c.center().y),
                egui::pos2(c.center().x - c.width() / 6.0, c.bottom()),
                egui::pos2(c.right(), c.top()),
            ],
            egui::Stroke::new(v.fg_stroke.width.max(metrics::HAIRLINE), ink),
        );
    }
}

/// A row of buttons (or links) after the dimmed label, for actions that
/// belong together ("Align": six small buttons). The buttons keep their
/// own names and cards; `card` is the label's. They wrap to more lines
/// when the panel is narrow. An empty label leaves the label column empty.
pub fn actions_row(ui: &mut Ui, label: &str, card: &str, add: impl FnOnce(&mut Ui)) {
    // Each line of buttons is a row: the buttons sit in its middle.
    let pad = (metrics::ROW - metrics::ICON_BUTTON) / 2.0;
    let label_w = label_width(ui, label);
    ui.horizontal_top(|ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let (lr, lresp) =
            ui.allocate_exact_size(vec2(label_w + DOT_W, metrics::ROW), Sense::hover());
        if !label.is_empty() {
            let dim = tokens(ui).text_dim;
            one_line(
                ui.painter(),
                label,
                metrics::body(),
                dim,
                egui::pos2(lr.left(), lr.center().y),
                label_w - metrics::SPACE_4,
                Align::LEFT,
            );
            groups::card(&lresp, label, card, None, false);
        }
        ui.vertical(|ui| {
            ui.add_space(pad);
            ui.horizontal_wrapped(|ui| {
                ui.spacing_mut().item_spacing = vec2(metrics::SPACE_4, 2.0 * pad);
                ui.spacing_mut().interact_size.y = metrics::ICON_BUTTON;
                add(ui);
            });
            ui.add_space(pad);
        });
    });
}

/// The height of the heading under the job line: one panel row.
pub const HEADING_H: f32 = metrics::HEADING;

/// The heading under the job line, on one line: what the panel shows
/// ("2 objects", "Group 'Badge'"), then dimmed what the panel shows
/// nowhere else ("· in group Badge", "· 1 of 3 linked copies"), cut short
/// with "..." when it does not fit. Always one row tall, so nothing below
/// it moves when the selection changes; its card holds the whole text.
pub fn heading(ui: &mut Ui, title: &str, subtitle: &str, card: &str) -> Response {
    let w = ui.available_width();
    let (rect, resp) = ui.allocate_exact_size(vec2(w, HEADING_H), Sense::hover());
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, title));
    set_name(ui, &resp, title);
    if ui.is_rect_visible(rect) {
        let tk = tokens(ui);
        let p = ui.painter();
        let y = rect.center().y;
        let t = one_line(
            p,
            title,
            metrics::heading(),
            tk.text,
            egui::pos2(rect.left(), y),
            w,
            Align::LEFT,
        );
        if !subtitle.is_empty() {
            let sep = one_line(
                p,
                SEP,
                metrics::secondary(),
                tk.text_dim,
                egui::pos2(t.right(), y),
                (rect.right() - t.right()).max(0.0),
                Align::LEFT,
            );
            let room = rect.right() - sep.right();
            if room > metrics::SPACE_24 {
                one_line(
                    p,
                    subtitle,
                    metrics::secondary(),
                    tk.text_dim,
                    egui::pos2(sep.right(), y),
                    room,
                    Align::LEFT,
                );
            }
        }
    }
    let text = if subtitle.is_empty() {
        card.to_string()
    } else {
        groups::with_note("", &format!("{title} · {subtitle}.\n\n")) + card
    };
    groups::card(&resp, title, &text, None, false);
    resp
}

/// The small reset arrow of a changed row.
pub(crate) fn reset_button(ui: &mut Ui, name: &str) -> Response {
    let size = metrics::ICON_COMPACT;
    let tex = icons::texture(ui.ctx(), Icon::RotateLeft, size);
    let image =
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), vec2(size, size)))
            .alt_text(name);
    let h = metrics::CONTROL;
    let r = ui.add_sized(vec2(h, h), egui::Button::image(image).frame(false));
    set_name(ui, &r, name);
    r
}

/// A row that only shows a value (one that is changed elsewhere, for
/// example in the presets). The value is painted on one line; for screen
/// readers it is a read-only field named after the row.
pub fn value_row(ui: &mut Ui, label: &str, card: &str, value: &str) -> Response {
    row(ui, label, card, None, |ui| {
        let size = vec2(ui.available_width(), metrics::CONTROL);
        let (rect, resp) = ui.allocate_exact_size(size, Sense::hover());
        let ink = tokens(ui).text;
        one_line(
            ui.painter(),
            value,
            metrics::body(),
            ink,
            egui::pos2(rect.left() + metrics::SPACE_4, rect.center().y),
            rect.width() - metrics::SPACE_4,
            Align::LEFT,
        );
        resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::TextInput, true, label));
        ui.ctx().accesskit_node_builder(resp.id, |node| {
            node.set_read_only();
            node.set_value(value);
        });
        resp
    })
    .widget
}

/// A data line: the dimmed label in the section's label column and the
/// value in normal ink, one text line high with [`metrics::ROW_GAP`]
/// under it (a number to read, not a control). Both are labels, so a
/// screen reader reads the text; both are cut short on their line and
/// carry the hover card. `why` dims the line and says why in the card.
/// Returns the label.
pub fn data_row(ui: &mut Ui, label: &str, card: &str, value: &str, why: Option<&str>) -> Response {
    let label_w = label_width(ui, label) + DOT_W;
    let w = ui.available_width();
    let line = metrics::line_height(ui, &metrics::body());
    let (rect, _) = ui.allocate_exact_size(vec2(w, line + metrics::ROW_GAP), Sense::hover());
    let on = why.is_none();
    let tk = tokens(ui);
    let builder = egui::UiBuilder::new()
        .max_rect(rect)
        .layout(Layout::left_to_right(Align::Min));
    ui.scope_builder(builder, |ui| {
        ui.spacing_mut().item_spacing.x = 0.0;
        let slot = Rect::from_min_size(rect.min, vec2(label_w, line));
        let l = ui
            .scope_builder(
                egui::UiBuilder::new()
                    .max_rect(slot.with_max_x(slot.right() - metrics::SPACE_4))
                    .layout(Layout::left_to_right(Align::Min)),
                |ui| {
                    ui.add_enabled(
                        on,
                        egui::Label::new(RichText::new(label).color(tk.text_dim)).truncate(),
                    )
                },
            )
            .inner;
        // The value starts at the label column's end.
        ui.add_space((slot.right() - ui.cursor().left()).max(0.0));
        groups::card(&l, label, card, why, false);
        let v = ui.add_enabled(
            on,
            egui::Label::new(RichText::new(value).color(tk.text)).truncate(),
        );
        groups::card(&v, label, card, why, false);
        l
    })
    .inner
}

// ---------------------------------------------------------------- hint cards

/// A button of a hint card: its text, its hover card and why it is
/// dimmed, if it is.
#[derive(Debug, Clone, Copy)]
pub struct HintButton<'a> {
    pub label: &'a str,
    pub card: &'a str,
    pub why: Option<&'a str>,
}

/// The tips the person hid with the X of their hint card, by id. Like
/// the open sections it lives in egui's memory: the app seeds it from
/// `Preferences.hidden_tips` ([`seed_tips`]) and stores what was hidden
/// ([`take_hidden_tips`]). The Settings window shows them again.
#[derive(Debug, Clone, Default)]
struct Tips {
    hidden: std::collections::BTreeSet<String>,
    /// Hidden since the last [`take_hidden_tips`].
    new: std::collections::BTreeSet<String>,
}

fn tips_id() -> Id {
    Id::unique("flatcraft-hidden-tips")
}

/// Puts the stored hidden tips into `ctx`.
pub fn seed_tips(ctx: &egui::Context, hidden: std::collections::BTreeSet<String>) {
    ctx.data_mut(|d| {
        let t = d.get_temp_mut_or_default::<Tips>(tips_id());
        t.hidden = hidden;
        // Hidden in this frame and not stored yet: still hidden.
        t.hidden.extend(t.new.iter().cloned());
    });
}

/// Whether the tip `id` is hidden.
pub fn tip_hidden(ctx: &egui::Context, id: &str) -> bool {
    ctx.data(|d| {
        d.get_temp::<Tips>(tips_id())
            .is_some_and(|t| t.hidden.contains(id))
    })
}

/// Hides the tip `id`.
pub fn hide_tip(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|d| {
        let t = d.get_temp_mut_or_default::<Tips>(tips_id());
        t.hidden.insert(id.to_string());
        t.new.insert(id.to_string());
    });
}

/// Shows the tip `id` again (the Undo of its note).
pub fn show_tip(ctx: &egui::Context, id: &str) {
    ctx.data_mut(|d| {
        let t = d.get_temp_mut_or_default::<Tips>(tips_id());
        t.hidden.remove(id);
        t.new.remove(id);
    });
}

/// The tips hidden since the last call, to store; `None` when none.
pub fn take_hidden_tips(ctx: &egui::Context) -> Option<std::collections::BTreeSet<String>> {
    ctx.data_mut(|d| {
        let t = d.get_temp_mut_or_default::<Tips>(tips_id());
        let new = std::mem::take(&mut t.new);
        (!new.is_empty()).then_some(new)
    })
}

/// The size of the X's hit target, in points.
pub const HIDE_TIP_TARGET: f32 = 20.0;

/// A tip's X: a small icon with a target big enough to hit. Returns
/// whether it was clicked.
pub fn hide_tip_button(ui: &mut Ui, t: &Tokens) -> bool {
    x_button(ui, t, HIDE_TIP, HIDE_TIP_CARD, None)
}

/// The X of a hint card: its `name`, its hover card and why it is dimmed.
/// Its frame shows under the pointer and on the keyboard's focus.
pub(crate) fn x_button(ui: &mut Ui, t: &Tokens, name: &str, card: &str, why: Option<&str>) -> bool {
    let size = metrics::ICON_SMALL;
    let tex = icons::texture(ui.ctx(), Icon::Close, size);
    let image =
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), vec2(size, size)))
            .tint(t.text_dim)
            .alt_text(name);
    let r = ui
        .scope(|ui| {
            ui.spacing_mut().button_padding = egui::Vec2::ZERO;
            if why.is_some() {
                ui.disable();
            }
            ui.add_sized(
                vec2(HIDE_TIP_TARGET, HIDE_TIP_TARGET),
                egui::Button::image(image).frame_when_inactive(false),
            )
        })
        .inner;
    set_name(ui, &r, name);
    groups::card(&r, name, card, why, false);
    r.clicked()
}

/// What the X of a hint card does.
pub enum Dismiss<'a> {
    /// A tip: hides it for every material and document until Settings (or
    /// the Undo of its note) shows it again. A hidden tip draws nothing.
    Tip(&'a str),
    /// A hint about the design: `clicked` tells the caller, which hides it
    /// in the project.
    Here {
        card: &'a str,
        why: Option<&'a str>,
        clicked: &'a mut bool,
    },
}

/// The name and the card of a hint card's X.
pub const HIDE_TIP: &str = "Hide this tip";
pub const HIDE_TIP_CARD: &str = "Hides this tip. You can show it again in Settings.";

/// A hint: an issue in a soft amber box, with a title (and its card), the
/// text and buttons that fix it. Returns the index of the clicked button.
/// A card with a `dismiss` has an X in its top right corner
/// ([`Dismiss`]).
pub fn hint_card(
    ui: &mut Ui,
    t: &Tokens,
    dismiss: Option<Dismiss<'_>>,
    title: Option<(&str, &str)>,
    issue: &str,
    actions: &[HintButton<'_>],
) -> Option<usize> {
    hint_card_with(ui, t, dismiss, title, issue, None, false, actions)
}

/// [`hint_card`] with a dimmed line under the text (`detail`: what to do
/// when no button fixes it); a `blocking` one (it stops the cut) is red.
#[allow(clippy::too_many_arguments)]
pub fn hint_card_with(
    ui: &mut Ui,
    t: &Tokens,
    dismiss: Option<Dismiss<'_>>,
    title: Option<(&str, &str)>,
    issue: &str,
    detail: Option<&str>,
    blocking: bool,
    actions: &[HintButton<'_>],
) -> Option<usize> {
    hint_card_slot(ui, t, dismiss, title, issue, &[], detail, blocking, actions)
}

/// [`hint_card_with`] whose text keeps the height of the tallest of
/// `slot` (every text it can show) at this width, so its buttons and what
/// is under the card never move when the text changes.
#[allow(clippy::too_many_arguments)]
pub fn hint_card_slot(
    ui: &mut Ui,
    t: &Tokens,
    dismiss: Option<Dismiss<'_>>,
    title: Option<(&str, &str)>,
    issue: &str,
    slot: &[&str],
    detail: Option<&str>,
    blocking: bool,
    actions: &[HintButton<'_>],
) -> Option<usize> {
    let tone = if blocking { Tone::Danger } else { Tone::Warn };
    tone_card(ui, t, dismiss, title, issue, slot, detail, tone, actions)
}

/// How loud a hint card is: red for what stops the cut, amber for what
/// is worth a look, neutral for what there is to tell (an empty
/// document, an issue of severity info). A hint of a kind good to know is
/// neutral too and says so by its sign: only for those is it true that
/// nothing has to change.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tone {
    Danger,
    Warn,
    Info,
    GoodToKnow,
}

impl Tone {
    /// The tone of an issue.
    pub fn of(issue: &flatcraft_engine::report::Issue) -> Self {
        use flatcraft_engine::report::Severity;
        match issue.severity {
            Severity::Error => Tone::Danger,
            Severity::Warning => Tone::Warn,
            Severity::Info if issue.code.good_to_know() => Tone::GoodToKnow,
            Severity::Info => Tone::Info,
        }
    }
}

/// The sign of a hint that is only good to know, so it differs from a
/// warning without its colour and for a screen reader.
fn good_to_know_sign(ui: &mut Ui, t: &Tokens) {
    let tex = icons::texture(ui.ctx(), Icon::Info, metrics::ICON_SMALL);
    let r = ui.add(
        egui::Image::from_texture(egui::load::SizedTexture::new(
            tex.id(),
            egui::Vec2::splat(metrics::ICON_SMALL),
        ))
        .tint(t.text_dim)
        .sense(Sense::hover()),
    );
    r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, GOOD_TO_KNOW));
    groups::card(&r, GOOD_TO_KNOW, GOOD_TO_KNOW_CARD, None, false);
}

pub const GOOD_TO_KNOW: &str = "Good to know";
pub const GOOD_TO_KNOW_CARD: &str =
    "A note, not a warning. Nothing has to change for the cut to work.";

/// [`hint_card_slot`] in the given [`Tone`].
#[allow(clippy::too_many_arguments)]
pub fn tone_card(
    ui: &mut Ui,
    t: &Tokens,
    dismiss: Option<Dismiss<'_>>,
    title: Option<(&str, &str)>,
    issue: &str,
    slot: &[&str],
    detail: Option<&str>,
    tone: Tone,
    actions: &[HintButton<'_>],
) -> Option<usize> {
    tone_card_with(ui, t, dismiss, title, tone, actions, |ui| {
        if slot.is_empty() {
            ui.add(egui::Label::new(RichText::new(issue).color(t.text)).wrap());
        } else {
            let w = ui.available_width();
            let font = egui::TextStyle::Body.resolve(ui.style());
            let tallest = slot
                .iter()
                .map(|s| {
                    ui.painter()
                        .layout(s.to_string(), font.clone(), t.text, w)
                        .size()
                        .y
                })
                .fold(0.0f32, f32::max);
            ui.allocate_ui_with_layout(vec2(w, tallest), Layout::top_down(Align::Min), |ui| {
                ui.set_min_height(tallest);
                ui.add(egui::Label::new(RichText::new(issue).color(t.text)).wrap());
            });
        }
        if let Some(detail) = detail {
            ui.add(egui::Label::new(RichText::new(detail).color(t.text_dim)).wrap());
        }
    })
}

/// [`tone_card`] with its own `body` between the title and the buttons
/// (lines with their own hover cards, say). Returns the index of the
/// button clicked.
pub fn tone_card_with(
    ui: &mut Ui,
    t: &Tokens,
    dismiss: Option<Dismiss<'_>>,
    title: Option<(&str, &str)>,
    tone: Tone,
    actions: &[HintButton<'_>],
    body: impl FnOnce(&mut Ui),
) -> Option<usize> {
    let (fill, stroke, title_ink) = match tone {
        Tone::Danger => (
            t.danger.gamma_multiply(0.10),
            t.danger.gamma_multiply(0.6),
            t.danger,
        ),
        Tone::Warn => (
            t.warn.gamma_multiply(0.10),
            t.warn.gamma_multiply(0.6),
            t.warn_text,
        ),
        Tone::Info | Tone::GoodToKnow => (t.surface, t.border, t.text),
    };
    let mut dismiss = dismiss;
    if let Some(Dismiss::Tip(id)) = &dismiss
        && tip_hidden(ui.ctx(), id)
    {
        return None;
    }
    let mut clicked = None;
    let mut hide = false;
    egui::Frame::new()
        .fill(fill)
        .stroke(egui::Stroke::new(1.0, stroke))
        .corner_radius(t.radius)
        .inner_margin(egui::Margin::same(metrics::CARD_PAD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
            let heading = |ui: &mut Ui| {
                if tone == Tone::GoodToKnow {
                    good_to_know_sign(ui, t);
                }
                if let Some((title, card)) = title {
                    let r = ui.label(
                        RichText::new(title)
                            .font(metrics::section_title())
                            .color(title_ink),
                    );
                    groups::card(&r, title, card, None, false);
                }
            };
            if let Some(dismiss) = &mut dismiss {
                // One row for both, as tall as a button, so the X is level
                // with the title.
                let height = ui.spacing().interact_size.y.max(HIDE_TIP_TARGET);
                let row = vec2(ui.available_width(), height);
                let right = Layout::right_to_left(Align::Center);
                ui.allocate_ui_with_layout(row, right, |ui| {
                    match dismiss {
                        Dismiss::Tip(_) => hide = hide_tip_button(ui, t),
                        Dismiss::Here { card, why, clicked } => {
                            **clicked = x_button(ui, t, super::hide::HIDE_HERE, card, *why);
                        }
                    }
                    ui.with_layout(Layout::left_to_right(Align::Center), heading);
                });
            } else if title.is_some() {
                ui.horizontal(heading);
            }
            body(ui);
            if !actions.is_empty() {
                ui.horizontal_wrapped(|ui| {
                    for (i, b) in actions.iter().enumerate() {
                        let r = ui.add_enabled(b.why.is_none(), egui::Button::new(b.label));
                        set_name(ui, &r, b.label);
                        groups::card(&r, b.label, b.card, b.why, false);
                        if r.clicked() {
                            clicked = Some(i);
                        }
                    }
                });
            }
        });
    if hide && let Some(Dismiss::Tip(id)) = dismiss {
        hide_tip(ui.ctx(), id);
        return None;
    }
    clicked
}

#[cfg(test)]
mod tests {
    use super::*;

    /// `fit_parts` at `width` points, in the summary font.
    fn fit(text: &str, width: f32) -> String {
        let ctx = egui::Context::default();
        let mut out = String::new();
        let mut output = ctx.run_ui(egui::RawInput::default(), |ui| {
            out = fit_parts(ui.painter(), text, metrics::secondary(), width);
        });
        output.textures_delta.clear();
        out
    }

    #[test]
    fn fit_parts_drops_whole_parts() {
        let text = "blade 3 \u{b7} overcut 0.5 mm \u{b7} track enhancing";
        assert_eq!(fit(text, 1000.0), text);
        let short = fit(text, 120.0);
        assert!(short.ends_with(" \u{b7} ..."), "{short}");
        let kept = short.trim_end_matches(" \u{b7} ...");
        assert!(text.starts_with(kept), "{short}");
        assert!(
            kept.split(" \u{b7} ")
                .all(|p| text.split(" \u{b7} ").any(|q| q == p))
        );
        // A first part that does not fit alone comes back whole, to be
        // cut short on its line.
        assert_eq!(fit("X 30.5", 5.0), "X 30.5");
    }
}
