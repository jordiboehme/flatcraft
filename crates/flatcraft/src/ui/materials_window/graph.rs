//! The graph of Materials (spec Part 5 "Graph view"): speed
//! in mm/s across (linear), force in grams up (logarithmic). Each type is
//! an envelope (a faint area with a hairline edge); the selected and the
//! pinned material show their rated cuts, their start value, "Start here"
//! (the suggestion) and "Your setting". With the machine's numbers shown
//! (the Units switch) the right and top axes carry them too.
//!
//! Rating is told by shape, trust by fill, never by colour alone. Colour
//! means state only: ink for data, the selection accent for the pinned
//! material and what is under the pointer, `text_dim` for what is dimmed.
//!
//! Points are never dragged: a drag anywhere pans, scroll or pinch zooms,
//! "Fit all" shows everything again. A click on an area or a mark selects
//! its material; a right-click on a cut offers "Do not count this cut" (own),
//! "Delete this result" (added or saved results) or "Hide this point"
//! (reports). Nothing here sets a job's values.

use std::collections::BTreeSet;

use egui::{Color32, Painter, Pos2, Rect, RichText, Sense, Shape, Stroke, Ui, Vec2, pos2, vec2};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{CutPoint, Detail, HiddenPoint};
use flatcraft_materials::observe::ObsSource;
use flatcraft_materials::record::{CutResult, RecordOrigin};
use flatcraft_materials::setting::SettingState;

use super::list::{Conv, Units};
use super::{Do, MaterialsWindowState, text};
use crate::ui::canvas::{Wheel, wheel_events};
use crate::ui::groups::{card, card_on_plot};
use crate::ui::icons::Icon;
use crate::ui::theme::Tokens;
use crate::ui::{IconLook, icon_button, metrics, outcome};

// ---------------------------------------------------------------- the plot

/// A span of zero (one dot, or all at one speed) becomes this much either
/// side: mm/s and ln grams.
const ZERO_SPEED: f64 = 10.0;
const ZERO_LN_G: f64 = 0.2;
/// Room around what "Fit all" shows, on each side, as a share of the span.
const FIT_PAD: f64 = 0.05;
/// The view with nothing to show: mm/s and grams.
const EMPTY_SPEED: (f64, f64) = (0.0, 100.0);
const EMPTY_GRAMS: (f64, f64) = (10.0, 300.0);
/// How strongly an envelope's area is filled: a faint wash of its ink.
const ENVELOPE_FILL: f32 = 0.06;
const ENVELOPE_FILL_DIM: f32 = 0.04;
/// How far in and out zoom goes: the narrowest and widest spans, mm/s and
/// ln grams.
const SPAN_SPEED: (f64, f64) = (0.1, 10_000.0);
const SPAN_LN_G: (f64, f64) = (0.001, 30.0);

/// What part of the speed and force plane the graph shows, and where on
/// the screen: speed in mm/s across, ln grams up.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct PlotView {
    pub speed: (f64, f64),
    pub ln_g: (f64, f64),
    pub rect: Rect,
}

impl PlotView {
    /// The screen point of `mm_s` and `grams`.
    pub fn to_screen(&self, mm_s: f64, grams: f64) -> Pos2 {
        self.at(mm_s, grams.ln())
    }

    /// The screen point of plot coordinates: mm/s and ln grams.
    pub fn at(&self, mm_s: f64, ln_g: f64) -> Pos2 {
        let fx = (mm_s - self.speed.0) / (self.speed.1 - self.speed.0);
        let fy = (ln_g - self.ln_g.0) / (self.ln_g.1 - self.ln_g.0);
        pos2(
            (f64::from(self.rect.left()) + fx * f64::from(self.rect.width())) as f32,
            (f64::from(self.rect.bottom()) - fy * f64::from(self.rect.height())) as f32,
        )
    }

    /// The plot coordinates of a screen point: mm/s and ln grams.
    fn plot(&self, p: Pos2) -> (f64, f64) {
        let fx = f64::from(p.x - self.rect.left()) / f64::from(self.rect.width());
        let fy = f64::from(self.rect.bottom() - p.y) / f64::from(self.rect.height());
        (
            self.speed.0 + fx * (self.speed.1 - self.speed.0),
            self.ln_g.0 + fy * (self.ln_g.1 - self.ln_g.0),
        )
    }

    /// The mm/s and grams of a screen point.
    pub fn from_screen(&self, p: Pos2) -> (f64, f64) {
        let (s, l) = self.plot(p);
        (s, l.exp())
    }

    /// The view that shows every one of `points` (mm/s, ln grams) in
    /// `rect`, with 5 % room on each side. A span of zero becomes plus or
    /// minus 10 mm/s and plus or minus 0.2 ln grams; nothing at all shows
    /// 0 to 100 mm/s and 10 to 300 g.
    pub fn fit_all(points: &[(f64, f64)], rect: Rect) -> PlotView {
        let finite: Vec<(f64, f64)> = points
            .iter()
            .copied()
            .filter(|p| p.0.is_finite() && p.1.is_finite())
            .collect();
        if finite.is_empty() {
            return PlotView {
                speed: EMPTY_SPEED,
                ln_g: (EMPTY_GRAMS.0.ln(), EMPTY_GRAMS.1.ln()),
                rect,
            };
        }
        let span = |lo: f64, hi: f64, zero: f64| {
            if hi - lo <= f64::EPSILON * hi.abs().max(1.0) {
                let c = (lo + hi) / 2.0;
                (c - zero, c + zero)
            } else {
                let pad = (hi - lo) * FIT_PAD;
                (lo - pad, hi + pad)
            }
        };
        let lo = |f: fn(&(f64, f64)) -> f64| finite.iter().map(f).fold(f64::INFINITY, f64::min);
        let hi = |f: fn(&(f64, f64)) -> f64| finite.iter().map(f).fold(f64::NEG_INFINITY, f64::max);
        PlotView {
            speed: span(lo(|p| p.0), hi(|p| p.0), ZERO_SPEED),
            ln_g: span(lo(|p| p.1), hi(|p| p.1), ZERO_LN_G),
            rect,
        }
    }

    /// Zooms by `factor` (above 1 closer) around the screen point `at`,
    /// which keeps its values.
    pub fn zoom(&mut self, at: Pos2, factor: f32) {
        let f = f64::from(factor);
        if !(f.is_finite() && f > 0.0) {
            return;
        }
        let (s, l) = self.plot(at);
        let scale = |(lo, hi): (f64, f64), c: f64, limits: (f64, f64)| {
            let r = ((hi - lo) / f).clamp(limits.0, limits.1) / (hi - lo);
            (c - (c - lo) * r, c + (hi - c) * r)
        };
        self.speed = scale(self.speed, s, SPAN_SPEED);
        self.ln_g = scale(self.ln_g, l, SPAN_LN_G);
    }

    /// Moves what is shown by `by` screen points (a drag).
    pub fn pan(&mut self, by: Vec2) {
        let ds = f64::from(by.x) / f64::from(self.rect.width()) * (self.speed.1 - self.speed.0);
        let dl = f64::from(by.y) / f64::from(self.rect.height()) * (self.ln_g.1 - self.ln_g.0);
        self.speed = (self.speed.0 - ds, self.speed.1 - ds);
        self.ln_g = (self.ln_g.0 + dl, self.ln_g.1 + dl);
    }
}

// ---------------------------------------------------------------- marks

/// What a mark stands for.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Mark {
    /// A rated cut that worked.
    Worked,
    TooShallow,
    TooDeep,
    /// The start value that came with the material.
    Start,
    /// FlatCraft's suggestion.
    StartHere,
    /// The person's setting.
    YourSetting,
}

impl Mark {
    /// The mark of a cut's result; a cut rated "something else" is not
    /// about force and has none.
    pub fn of(r: CutResult) -> Option<Mark> {
        match r {
            CutResult::Worked => Some(Mark::Worked),
            CutResult::TooShallow => Some(Mark::TooShallow),
            CutResult::TooDeep => Some(Mark::TooDeep),
            CutResult::Other => None,
        }
    }
}

/// Whose cut it is, and how far to trust it.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Trust {
    /// The person's own cut on this machine model.
    Own,
    /// A report of the same machine model.
    ReportSameModel,
    /// A cut of another machine model: its force came through grams.
    Translated,
}

impl Trust {
    pub fn of(c: &CutPoint) -> Trust {
        if c.translated {
            Trust::Translated
        } else if c.own {
            Trust::Own
        } else {
            Trust::ReportSameModel
        }
    }
}

/// The shape of a mark.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Glyph {
    Circle,
    TriangleUp,
    TriangleDown,
    Diamond,
    /// A ring with a dot in the middle.
    RingDot,
    Square,
}

/// How a mark is filled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Fill {
    Solid,
    Outline,
    Dashed,
}

/// How a mark looks, without its colour (colour means state only).
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct MarkStyle {
    pub glyph: Glyph,
    pub fill: Fill,
    /// Its width and height.
    pub size: f32,
}

/// The look of `mark`: rating by shape, trust by fill (cuts only). A
/// translated cut is dashed and a grid step smaller.
pub fn mark_style(mark: Mark, trust: Trust) -> MarkStyle {
    let style = |glyph, fill, size| MarkStyle { glyph, fill, size };
    let cut = |glyph| match trust {
        Trust::Own => style(glyph, Fill::Solid, metrics::ICON_SMALL),
        Trust::ReportSameModel => style(glyph, Fill::Outline, metrics::ICON_SMALL),
        Trust::Translated => style(glyph, Fill::Dashed, metrics::GRAPH_MARK_SMALL),
    };
    match mark {
        Mark::Worked => cut(Glyph::Circle),
        Mark::TooShallow => cut(Glyph::TriangleUp),
        Mark::TooDeep => cut(Glyph::TriangleDown),
        Mark::Start => style(Glyph::Diamond, Fill::Outline, metrics::ICON_SMALL),
        // A grid step larger, so the ring shows around Your setting's
        // square when both sit on one spot.
        Mark::StartHere => style(
            Glyph::RingDot,
            Fill::Outline,
            metrics::ICON_SMALL + metrics::GRID,
        ),
        Mark::YourSetting => style(Glyph::Square, Fill::Solid, metrics::ICON_SMALL),
    }
}

/// Points around a circle for a dashed one.
const CIRCLE_STEPS: usize = 24;

/// Paints a mark of `style` centred on `at` in `colour`.
fn paint_mark(p: &Painter, at: Pos2, style: MarkStyle, colour: Color32) {
    let r = style.size / 2.0;
    let stroke = Stroke::new(metrics::HAIRLINE, colour);
    let corners = match style.glyph {
        Glyph::TriangleUp => Some(vec![
            pos2(at.x, at.y - r),
            pos2(at.x + r, at.y + r),
            pos2(at.x - r, at.y + r),
        ]),
        Glyph::TriangleDown => Some(vec![
            pos2(at.x - r, at.y - r),
            pos2(at.x + r, at.y - r),
            pos2(at.x, at.y + r),
        ]),
        Glyph::Diamond => Some(vec![
            pos2(at.x, at.y - r),
            pos2(at.x + r, at.y),
            pos2(at.x, at.y + r),
            pos2(at.x - r, at.y),
        ]),
        Glyph::Square => Some(vec![
            pos2(at.x - r, at.y - r),
            pos2(at.x + r, at.y - r),
            pos2(at.x + r, at.y + r),
            pos2(at.x - r, at.y + r),
        ]),
        Glyph::Circle | Glyph::RingDot => None,
    };
    let dashed = |p: &Painter, mut pts: Vec<Pos2>| {
        pts.push(pts[0]);
        p.extend(Shape::dashed_line(
            &pts,
            stroke,
            metrics::SPACE_2,
            metrics::SPACE_2,
        ));
    };
    match (corners, style.fill) {
        (Some(pts), Fill::Solid) => {
            p.add(Shape::convex_polygon(pts, colour, Stroke::NONE));
        }
        (Some(pts), Fill::Outline) => {
            p.add(crate::ui::lines::line(pts, true, stroke));
        }
        (Some(pts), Fill::Dashed) => dashed(p, pts),
        (None, Fill::Solid) => {
            p.circle_filled(at, r, colour);
        }
        (None, Fill::Outline) => {
            p.circle_stroke(at, r, stroke);
        }
        (None, Fill::Dashed) => {
            let pts = (0..CIRCLE_STEPS)
                .map(|i| {
                    let a = i as f32 / CIRCLE_STEPS as f32 * std::f32::consts::TAU;
                    at + vec2(a.cos(), a.sin()) * r
                })
                .collect();
            dashed(p, pts);
        }
    }
    if style.glyph == Glyph::RingDot {
        p.circle_filled(at, metrics::SPACE_2, colour);
    }
}

// ---------------------------------------------------------------- hover

/// The hover text of a cut: "Your cut of 3 Dec 2026 on My Cameo 2: worked.
/// Cameo 2: speed 5, force 10 (about 50 mm/s, 70 g). Blade 1, 1 pass, kiss
/// cut." or "Report, Cameo 2: too deep. Cameo 2: speed 5, force 14 (about
/// 98 g).", a translated one with how it came over. The speed and force
/// are in the numbers of the machine model it was cut on
/// (`machine_short` when the cut does not name one).
pub fn hover_text(cut: &CutPoint, machine_short: &str) -> String {
    let model = if cut.machine_model.is_empty() {
        machine_short
    } else {
        cut.machine_model.as_str()
    };
    let result = text::result_word(cut.raw.result);
    let mut s = if cut.own {
        let day = cut
            .at
            .as_deref()
            .map_or_else(|| text::month(&cut.month), outcome::day);
        match &cut.machine_name {
            Some(m) => format!("Your cut of {day} on {m}: {result}."),
            None => format!("Your cut of {day}: {result}."),
        }
    } else {
        format!("Report, {model}: {result}.")
    };
    // The values are a note, they show at once.
    let what = std::mem::take(&mut s);
    s.push_str(&format!(
        " {model}: speed {}, force {}",
        cut.raw.speed, cut.raw.force
    ));
    let about = match (cut.mm_s, cut.grams) {
        (Some(v), Some(g)) => Some(format!("about {v:.0} mm/s, {g:.0} g")),
        (None, Some(g)) => Some(format!("about {g:.0} g")),
        (Some(v), None) => Some(format!("about {v:.0} mm/s")),
        (None, None) => None,
    };
    if let Some(a) = about {
        s.push_str(&format!(" ({a})"));
    }
    s.push('.');
    if cut.own {
        let mut parts = Vec::new();
        if let Some(d) = cut.blade_depth {
            parts.push(format!("Blade {d}"));
        }
        parts.push(match cut.raw.passes {
            1 => "1 pass".to_string(),
            n => format!("{n} passes"),
        });
        parts.push(
            match cut.intent {
                flatcraft_materials::facts::CutIntent::Kiss => "kiss cut",
                flatcraft_materials::facts::CutIntent::Through => "through cut",
            }
            .to_string(),
        );
        s.push_str(&format!(" {}.", parts.join(", ")));
    }
    if cut.translated {
        s.push_str(if cut.extrapolated {
            " Translated outside the measured range."
        } else {
            " Translated through measured anchors."
        });
    }
    crate::ui::groups::with_note(&crate::ui::groups::kept(&what), &s)
}

// ---------------------------------------------------------------- state

/// A type's envelope: its id and its hull in mm/s and ln grams.
pub type Envelope = (String, Vec<(f64, f64)>);

/// How an envelope is drawn.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Look {
    /// Plain: no search, or it matches the search.
    Ink,
    /// The pinned material's type.
    Accent,
    /// It does not match the search.
    Dim,
}

/// A mark the graph drew.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawn {
    /// The material it belongs to.
    pub material: String,
    pub mark: Mark,
    /// Cuts only.
    pub trust: Option<Trust>,
    /// Where on the screen.
    pub at: Pos2,
    /// Its mm/s and ln grams.
    pub plot: (f64, f64),
    /// Its label: the hover text of a cut, the line of the others.
    pub label: String,
    /// Drawn dimmed: another pool, or left out of the fit.
    pub dim: bool,
    /// Its shape, fill and size.
    pub style: MarkStyle,
    /// The colour it was painted in (transparent until drawn).
    pub colour: Color32,
}

/// The graph's view and what it drew last frame.
#[derive(Debug, Default)]
pub struct GraphState {
    pub(super) view: Option<PlotView>,
    /// The machine the view was fitted for: another machine fits again.
    fitted: Option<Option<MachineId>>,
    pub(super) drawn: Vec<Drawn>,
    pub(super) looks: Vec<(String, Look)>,
    /// The envelopes on the screen last frame, by type id.
    hulls: Vec<(String, Vec<Pos2>)>,
}

/// What the graph shows this frame.
pub(super) struct Input<'a> {
    /// Each type's envelope: id and hull in mm/s and ln grams.
    pub envelopes: &'a [Envelope],
    /// The types' names, by id.
    pub type_names: &'a [(String, String)],
    /// The materials whose marks show: the selected one, then the pinned.
    pub shown: Vec<&'a Detail>,
    pub pinned: Option<&'a str>,
    /// The types that match the search and filters; `None`: no search.
    pub matching: Option<BTreeSet<String>>,
    pub conv: Option<&'a Conv>,
    pub units: Units,
    pub export: bool,
    pub machine: Option<&'a MachineId>,
    pub machine_name: &'a str,
}

/// Whether `p` lies inside the polygon `poly`.
fn inside(poly: &[Pos2], p: Pos2) -> bool {
    if poly.len() < 3 {
        return false;
    }
    let mut on = false;
    let mut j = poly.len() - 1;
    for i in 0..poly.len() {
        let (a, b) = (poly[i], poly[j]);
        if (a.y > p.y) != (b.y > p.y) && p.x < (b.x - a.x) * (p.y - a.y) / (b.y - a.y) + a.x {
            on = !on;
        }
        j = i;
    }
    on
}

fn area(poly: &[Pos2]) -> f32 {
    let n = poly.len();
    (0..n)
        .map(|i| {
            let (a, b) = (poly[i], poly[(i + 1) % n]);
            a.x * b.y - b.x * a.y
        })
        .sum::<f32>()
        .abs()
        / 2.0
}

/// The type whose envelope is under `p`: the smallest of those that hold it.
fn envelope_at(hulls: &[(String, Vec<Pos2>)], p: Pos2) -> Option<&str> {
    hulls
        .iter()
        .filter(|(_, h)| inside(h, p))
        .min_by(|a, b| area(&a.1).total_cmp(&area(&b.1)))
        .map(|(id, _)| id.as_str())
}

/// A spot inside the envelope of `type_id` where a click selects that
/// type: no other smaller envelope and no mark there (tests).
#[doc(hidden)]
pub fn envelope_spot(st: &MaterialsWindowState, type_id: &str) -> Option<Pos2> {
    let g = &st.graph;
    let view = g.view?;
    let (_, hull) = g.hulls.iter().find(|(id, _)| id == type_id)?;
    let bounds = Rect::from_points(hull).intersect(view.rect);
    let step = metrics::SPACE_4;
    let mut y = bounds.top();
    while y <= bounds.bottom() {
        let mut x = bounds.left();
        while x <= bounds.right() {
            let p = pos2(x, y);
            let free = g
                .drawn
                .iter()
                .all(|d| (d.at - p).length() > metrics::ICON_BUTTON);
            if free && envelope_at(&g.hulls, p) == Some(type_id) {
                return Some(p);
            }
            x += step;
        }
        y += step;
    }
    None
}

// ---------------------------------------------------------------- drawing

/// Round steps for tick labels: 1, 2, 5 times a power of ten.
fn nice_steps() -> impl Iterator<Item = f64> {
    (-2..=5).flat_map(|k| [1.0, 2.0, 5.0].map(|m| m * 10f64.powi(k)))
}

/// A number for a tick: "0.5", "20", "100".
fn tick(v: f64) -> String {
    // No "-0" from a sum that lands a hair below zero.
    let v = if v.abs() < 1e-9 { 0.0 } else { v };
    let s = format!("{v:.2}");
    s.trim_end_matches('0').trim_end_matches('.').to_string()
}

/// A text with its card and accessible name, painted by `painter`.
fn caption(
    ui: &Ui,
    painter: &Painter,
    at: Pos2,
    align: egui::Align2,
    s: &str,
    hint: &str,
    ink: Color32,
) {
    let r = painter.text(at, align, s, metrics::small(), ink);
    let resp = ui.interact(
        r,
        egui::Id::unique(("flatcraft-graph-caption", s)),
        Sense::hover(),
    );
    resp.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Label, true, s));
    card(&resp, s, hint, None, false);
}

/// One entry of the legend: a mark and its word, both with the card.
fn legend_item(ui: &mut Ui, name: &str, hint: &str, style: MarkStyle, ink: Color32, t: &Tokens) {
    let (r, swatch) = ui.allocate_exact_size(Vec2::splat(metrics::ICON_SMALL), Sense::hover());
    paint_mark(ui.painter(), r.center(), style, ink);
    card(&swatch, name, hint, None, false);
    let l = ui.add(
        egui::Label::new(RichText::new(name).font(metrics::small()).color(t.text_dim))
            .extend()
            .selectable(false),
    );
    card(&l, name, hint, None, false);
}

/// The toolbar: Fit all and the legend, the marks in one row and what
/// their fill says in the next. True when Fit all was clicked.
fn toolbar(ui: &mut Ui, t: &Tokens) -> bool {
    let own = |m| mark_style(m, Trust::Own);
    let marks = [
        (
            text::LEGEND_WORKED,
            text::LEGEND_WORKED_HINT,
            own(Mark::Worked),
        ),
        (
            text::LEGEND_SHALLOW,
            text::LEGEND_SHALLOW_HINT,
            own(Mark::TooShallow),
        ),
        (
            text::LEGEND_DEEP,
            text::LEGEND_DEEP_HINT,
            own(Mark::TooDeep),
        ),
        (
            text::START_VALUE_TITLE,
            text::START_VALUE_HINT,
            own(Mark::Start),
        ),
        (
            text::START_HERE_TITLE,
            text::START_HERE_HINT,
            own(Mark::StartHere),
        ),
        (
            text::SETTING_TITLE,
            text::SETTING_HINT,
            own(Mark::YourSetting),
        ),
    ];
    let fills = [
        (
            text::LEGEND_OWN,
            text::LEGEND_OWN_HINT,
            own(Mark::Worked),
            t.text,
        ),
        (
            text::LEGEND_REPORT,
            text::LEGEND_REPORT_HINT,
            mark_style(Mark::Worked, Trust::ReportSameModel),
            t.text,
        ),
        (
            text::LEGEND_TRANSLATED,
            text::LEGEND_TRANSLATED_HINT,
            mark_style(Mark::Worked, Trust::Translated),
            t.text,
        ),
        (
            text::LEGEND_DIM,
            text::LEGEND_DIM_HINT,
            own(Mark::Worked),
            t.text_dim,
        ),
    ];
    let mut fit = false;
    ui.horizontal(|ui| {
        fit = icon_button(
            ui,
            Icon::ZoomFit,
            IconLook::Boxed,
            text::FIT_ALL,
            text::FIT_ALL_HINT,
            None,
        )
        .clicked();
        ui.vertical(|ui| {
            ui.horizontal(|ui| {
                for (name, hint, style) in marks {
                    legend_item(ui, name, hint, style, t.text, t);
                }
            });
            ui.horizontal(|ui| {
                for (name, hint, style, ink) in fills {
                    legend_item(ui, name, hint, style, ink, t);
                }
            });
        });
    });
    fit
}

/// The values of a mark that is not a cut, in mm/s and grams, through the
/// machine's mappings.
fn mapped(conv: Option<&Conv>, speed: u8, force: u8) -> Option<(f64, f64)> {
    let c = conv?;
    let mm_s = c.speed.as_ref()?.forward(f64::from(speed)).value;
    let g = c.force.as_ref()?.forward(f64::from(force)).value;
    (g > 0.0).then_some((mm_s, g.ln()))
}

/// What a mark's card says.
struct Placed {
    drawn: Drawn,
    title: &'static str,
    hint: String,
    /// The cut, for its context menu.
    cut: Option<CutPoint>,
}

/// The values of a mark that is not a cut, as its label says them: the
/// machine's numbers ("speed 5, force 10") in its units, else "about 50
/// mm/s, 70 g".
fn values_text(
    conv: Option<&Conv>,
    units: Units,
    speed: u8,
    force: u8,
    plot: (f64, f64),
) -> String {
    match units {
        Units::Machine => {
            text::machine_values(speed, conv.map_or("force", |c| c.word.as_str()), force)
        }
        Units::GramsMmS => text::physical_values(plot.0, plot.1.exp()),
    }
}

/// The marks of material `d` on the machine of `conv`, labelled in
/// `units` (not yet on the screen), and how many of its cuts have no
/// place on the graph: rated "something else", or cut on another model
/// without a speed in mm/s (tests).
#[doc(hidden)]
pub fn marks(d: &Detail, conv: Option<&Conv>, units: Units) -> (Vec<Drawn>, usize) {
    let (placed, unplaced) = marks_of(d, conv, units);
    (placed.into_iter().map(|p| p.drawn).collect(), unplaced)
}

/// The marks of one material and the count of its cuts not on the graph.
fn marks_of(d: &Detail, conv: Option<&Conv>, units: Units) -> (Vec<Placed>, usize) {
    let id = d.material.id.clone();
    let mut out = Vec::new();
    let mut unplaced = 0;
    let mut push = |mark, trust, plot: (f64, f64), label: String, dim, title, hint, cut| {
        out.push(Placed {
            drawn: Drawn {
                material: id.clone(),
                mark,
                trust,
                at: Pos2::ZERO,
                plot,
                label,
                dim,
                style: mark_style(mark, trust.unwrap_or(Trust::Own)),
                colour: Color32::TRANSPARENT,
            },
            title,
            hint,
            cut,
        });
    };
    // The start value that came with it, on this machine model.
    if let Some(c) = conv
        && let Some(s) = d.material.start.iter().find(|s| s.machine == c.model)
        && let Some(p) = mapped(conv, s.speed, s.force)
    {
        push(
            Mark::Start,
            None,
            p,
            text::start_value(&values_text(conv, units, s.speed, s.force, p)),
            false,
            text::START_VALUE_TITLE,
            text::START_VALUE_HINT.to_string(),
            None,
        );
    }
    if let SettingState::Active(s) = &d.setting
        && let Some(p) = mapped(conv, s.speed, s.force)
    {
        push(
            Mark::YourSetting,
            None,
            p,
            text::your_setting_mark(&values_text(conv, units, s.speed, s.force, p)),
            false,
            text::SETTING_TITLE,
            text::SETTING_HINT.to_string(),
            None,
        );
    }
    // Start here: the suggestion of the main pool.
    if let Some((_, Some(s))) = d.pools.first() {
        let speed = s.speed_mm_s.or_else(|| {
            conv.and_then(|c| c.speed.as_ref())
                .map(|m| m.forward(f64::from(s.speed)).value)
        });
        if let Some(v) = speed
            && s.grams > 0.0
        {
            let word = text::confidence(s.confidence.word(), s.counts.total, s.counts.own);
            let p = (v, s.grams.ln());
            let label = text::start_here(&values_text(conv, units, s.speed, s.force, p), &word);
            let hint = start_here_hint(&label);
            push(
                Mark::StartHere,
                None,
                p,
                label,
                false,
                text::START_HERE_TITLE,
                hint,
                None,
            );
        }
    }
    let short = conv.map_or("", |c| c.short.as_str());
    for c in &d.cuts {
        let Some(mark) = Mark::of(c.raw.result) else {
            unplaced += 1;
            continue;
        };
        // A cut of another model without its mm/s has no place across.
        let mm_s = c.mm_s.or_else(|| {
            (!c.translated)
                .then(|| conv.and_then(|v| v.speed.as_ref()))
                .flatten()
                .map(|m| m.forward(f64::from(c.raw.speed)).value)
        });
        let (Some(v), Some(g)) = (mm_s, c.grams.filter(|g| *g > 0.0)) else {
            unplaced += 1;
            continue;
        };
        let card = hover_text(c, short);
        let label = crate::ui::groups::full(&card);
        let mut hint = card;
        if c.hidden {
            hint = crate::ui::groups::with_note(&hint, &format!(" {}", text::POINT_HIDDEN));
        } else if !c.in_pool {
            hint = crate::ui::groups::with_note(&hint, &format!(" {}", text::POINT_OTHER_POOL));
        }
        push(
            mark,
            Some(Trust::of(c)),
            (v, g.ln()),
            label,
            c.hidden || !c.in_pool,
            text::CUT_TITLE,
            hint,
            Some(c.clone()),
        );
    }
    (out, unplaced)
}

/// The right-click menu of a cut: leave it out (own), delete it (added
/// or saved), hide it (report); or let it count again.
fn point_menu(ui: &mut Ui, c: &CutPoint, out: &mut Vec<Do>) {
    let item = |ui: &mut Ui, label: &str, hint: &str| {
        let r = ui.button(label);
        card(&r, label, hint, None, true);
        r.clicked()
    };
    match &c.source {
        ObsSource::Own {
            record_id,
            cut_index,
            ..
        } => {
            let (label, hint) = if c.hidden {
                (text::PUT_BACK, text::PUT_BACK_HINT)
            } else {
                (text::LEAVE_OUT, text::LEAVE_OUT_HINT)
            };
            if item(ui, label, hint) {
                out.push(Do::Hide {
                    point: HiddenPoint::Own {
                        record_id: record_id.clone(),
                        cut: *cut_index,
                    },
                    hidden: !c.hidden,
                });
                ui.close();
            }
            if matches!(c.origin, RecordOrigin::Added | RecordOrigin::Saved)
                && item(ui, text::DELETE_RESULT, text::DELETE_RESULT_HINT)
            {
                out.push(Do::DeleteResult(record_id.clone()));
                ui.close();
            }
        }
        ObsSource::Report {
            file_id, cut_index, ..
        } => {
            let (label, hint) = if c.hidden {
                (text::SHOW_POINT, text::SHOW_POINT_HINT)
            } else {
                (text::HIDE_POINT, text::HIDE_POINT_HINT)
            };
            if item(ui, label, hint) {
                out.push(Do::Hide {
                    point: HiddenPoint::Report {
                        file_id: file_id.clone(),
                        cut: *cut_index,
                    },
                    hidden: !c.hidden,
                });
                ui.close();
            }
        }
    }
}

/// Draws the graph into the rest of `ui`. Returns the material a click
/// selected.
pub(super) fn show(
    ui: &mut Ui,
    g: &mut GraphState,
    inp: &Input,
    t: &Tokens,
    out: &mut Vec<Do>,
) -> Option<String> {
    let mut select = None;
    if toolbar(ui, t) {
        g.view = None;
    }
    ui.add_space(metrics::SPACE_8);
    let (outer, _) = ui.allocate_exact_size(ui.available_size(), Sense::hover());
    let conv = inp
        .conv
        .filter(|_| inp.units == Units::Machine && !inp.export);
    let machine_force = conv.and_then(|c| c.force.as_ref().map(|m| (c, m)));
    let machine_speed = conv.and_then(|c| c.speed.as_ref().map(|m| (c, m)));
    let right = if machine_force.is_some() {
        metrics::GRAPH_AXIS
    } else {
        metrics::SPACE_8
    };
    // Room for the titles' line (and the machine's speed numbers).
    let top = metrics::GRAPH_AXIS;
    let plot = Rect::from_min_max(
        outer.min + vec2(metrics::GRAPH_AXIS, top),
        outer.max - vec2(right, metrics::GRAPH_AXIS),
    );
    if plot.width() <= 0.0 || plot.height() <= 0.0 {
        return None;
    }

    // The marks of the shown materials, in plot coordinates.
    let mut marks: Vec<Placed> = Vec::new();
    let mut unplaced = 0;
    for d in &inp.shown {
        let (m, n) = marks_of(d, inp.conv, inp.units);
        marks.extend(m);
        unplaced += n;
    }

    // The view: fitted on the first frame, for another machine, or after
    // "Fit all"; else the same values in the plot's rect now.
    let fitted_for = Some(inp.machine.cloned());
    let view = match g.view {
        Some(mut v) if g.fitted == fitted_for => {
            v.rect = plot;
            v
        }
        _ => {
            let pts: Vec<(f64, f64)> = inp
                .envelopes
                .iter()
                .flat_map(|(_, h)| h.iter().copied())
                .chain(marks.iter().map(|m| m.drawn.plot))
                .collect();
            g.fitted = fitted_for;
            PlotView::fit_all(&pts, plot)
        }
    };
    let mut view = view;

    // The background: a drag pans, scroll or pinch zooms, a click on an
    // area selects its type.
    let bg = ui.interact(
        plot,
        egui::Id::unique("flatcraft-materials-graph"),
        Sense::click_and_drag(),
    );
    bg.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Canvas, true, text::PLOT_NAME));
    let (wheels, zoom, hover) = ui.input(|i| {
        (
            wheel_events(&i.raw.events),
            i.zoom_delta(),
            i.pointer.hover_pos(),
        )
    });
    if bg.contains_pointer()
        && let Some(at) = hover
    {
        let mut factor = zoom;
        for w in wheels {
            match w {
                Wheel::Pan(d) => view.pan(d),
                Wheel::Zoom(f) => factor *= f,
            }
        }
        if (factor - 1.0).abs() > f32::EPSILON {
            view.zoom(at, factor);
        }
    }
    if bg.dragged() {
        view.pan(bg.drag_delta());
    }
    g.view = Some(view);

    // The selection's ink, opaque (its fill is see-through).
    let accent = ui.visuals().selection.stroke.color;
    let painter = ui.painter().with_clip_rect(outer);
    let inner = ui.painter().with_clip_rect(plot);
    let hair = |c| Stroke::new(metrics::HAIRLINE, c);
    painter.rect_stroke(plot, 0.0, hair(t.border), egui::StrokeKind::Inside);

    // The axes: grams on the left, mm/s at the bottom; the machine's own
    // numbers on the right and on the top.
    let mut last: Option<f32> = None;
    for gr in nice_steps() {
        let y = view.to_screen(view.speed.0, gr).y;
        if !(plot.top()..=plot.bottom()).contains(&y)
            || last.is_some_and(|l| (l - y).abs() < metrics::ROW)
        {
            continue;
        }
        last = Some(y);
        inner.hline(plot.x_range(), y, hair(t.border));
        painter.text(
            pos2(plot.left() - metrics::SPACE_4, y),
            egui::Align2::RIGHT_CENTER,
            tick(gr),
            metrics::small(),
            t.text_dim,
        );
    }
    let span = view.speed.1 - view.speed.0;
    let step = nice_steps()
        .find(|s| s / span * f64::from(plot.width()) >= f64::from(metrics::ROW))
        .unwrap_or(span);
    let mut v = (view.speed.0 / step).ceil() * step;
    while v <= view.speed.1 {
        let x = view.at(v, view.ln_g.0).x;
        inner.vline(x, plot.y_range(), hair(t.border));
        painter.text(
            pos2(x, plot.bottom() + metrics::SPACE_4),
            egui::Align2::CENTER_TOP,
            tick(v),
            metrics::small(),
            t.text_dim,
        );
        v += step;
    }
    caption(
        ui,
        &painter,
        pos2(plot.center().x, plot.bottom() + metrics::SPACE_24),
        egui::Align2::CENTER_TOP,
        text::AXIS_SPEED,
        text::AXIS_SPEED_HINT,
        t.text_dim,
    );
    caption(
        ui,
        &painter,
        // On the titles' line, above the top axis's numbers.
        pos2(outer.left(), plot.top() - metrics::SPACE_24),
        egui::Align2::LEFT_BOTTOM,
        text::AXIS_FORCE,
        text::AXIS_FORCE_HINT,
        t.text_dim,
    );
    if let Some((c, m)) = machine_force {
        let mut last: Option<f32> = None;
        for u in m.range[0]..=m.range[1] {
            let gr = m.forward(f64::from(u)).value;
            if gr <= 0.0 {
                continue;
            }
            let y = view.to_screen(view.speed.0, gr).y;
            if !(plot.top()..=plot.bottom()).contains(&y)
                || last.is_some_and(|l| (l - y).abs() < metrics::ROW)
            {
                continue;
            }
            last = Some(y);
            painter.hline(
                plot.right()..=plot.right() + metrics::SPACE_4,
                y,
                hair(t.text_dim),
            );
            painter.text(
                pos2(plot.right() + metrics::SPACE_8, y),
                egui::Align2::LEFT_CENTER,
                u.to_string(),
                metrics::small(),
                t.text_dim,
            );
        }
        caption(
            ui,
            &painter,
            pos2(outer.right(), plot.top() - metrics::SPACE_24),
            egui::Align2::RIGHT_BOTTOM,
            &text::axis_machine_force(&c.short, &c.word),
            &text::axis_machine_force_hint(&c.short, &c.word),
            t.text_dim,
        );
    }
    if let Some((c, m)) = machine_speed {
        let mut last: Option<f32> = None;
        for u in m.range[0]..=m.range[1] {
            let x = view.at(m.forward(f64::from(u)).value, view.ln_g.0).x;
            if !(plot.left()..=plot.right()).contains(&x)
                || last.is_some_and(|l| (l - x).abs() < metrics::ROW)
            {
                continue;
            }
            last = Some(x);
            painter.vline(
                x,
                plot.top() - metrics::SPACE_4..=plot.top(),
                hair(t.text_dim),
            );
            painter.text(
                pos2(x, plot.top() - metrics::SPACE_4),
                egui::Align2::CENTER_BOTTOM,
                u.to_string(),
                metrics::small(),
                t.text_dim,
            );
        }
        caption(
            ui,
            &painter,
            pos2(plot.center().x, plot.top() - metrics::SPACE_24),
            egui::Align2::CENTER_BOTTOM,
            &text::axis_machine_speed(&c.short),
            &text::axis_machine_speed_hint(&c.short),
            t.text_dim,
        );
    }

    // The envelopes: faint areas with a hairline edge.
    let pinned_type = inp
        .shown
        .iter()
        .find(|d| Some(d.material.id.as_str()) == inp.pinned)
        .map(|d| d.material.type_id.clone());
    g.hulls = inp
        .envelopes
        .iter()
        .map(|(id, h)| (id.clone(), h.iter().map(|p| view.at(p.0, p.1)).collect()))
        .collect();
    let mark_hovered = marks.iter().any(|m| {
        hover.is_some_and(|p| {
            let at = view.at(m.drawn.plot.0, m.drawn.plot.1);
            Rect::from_center_size(at, Vec2::splat(metrics::ICON_SMALL)).contains(p)
        })
    });
    let under = (bg.hovered() && !mark_hovered)
        .then(|| hover.and_then(|p| envelope_at(&g.hulls, p).map(str::to_string)))
        .flatten();
    g.looks.clear();
    for (id, hull) in &g.hulls {
        let look = if pinned_type.as_deref() == Some(id.as_str()) {
            Look::Accent
        } else if inp.matching.as_ref().is_some_and(|m| !m.contains(id)) {
            Look::Dim
        } else {
            Look::Ink
        };
        g.looks.push((id.clone(), look));
        let colour = if under.as_deref() == Some(id.as_str()) {
            accent
        } else {
            match look {
                Look::Ink => t.text,
                Look::Accent => accent,
                Look::Dim => t.text_dim,
            }
        };
        let faint = match look {
            Look::Dim => ENVELOPE_FILL_DIM,
            _ => ENVELOPE_FILL,
        };
        let edge = colour;
        if hull.len() >= 3 {
            // Clockwise on the screen.
            let pts: Vec<Pos2> = hull.iter().rev().copied().collect();
            inner.add(Shape::convex_polygon(
                pts,
                colour.gamma_multiply(faint),
                hair(edge),
            ));
        } else if hull.len() == 2 {
            inner.line_segment([hull[0], hull[1]], hair(edge));
        }
    }

    // The marks, each a widget with its card: a click selects its
    // material, a right-click on a cut opens its menu.
    g.drawn.clear();
    let mut any_cut = false;
    for mut m in marks {
        let at = view.at(m.drawn.plot.0, m.drawn.plot.1);
        m.drawn.at = at;
        any_cut |= m.drawn.trust.is_some();
        if !plot.contains(at) {
            g.drawn.push(m.drawn);
            continue;
        }
        // By the cut and not by its place: an open menu stays with its cut.
        let which = match &m.cut {
            Some(c) => format!("{:?}", c.source),
            None => format!("{:?}", m.drawn.mark),
        };
        let id = egui::Id::unique(("flatcraft-graph-mark", &m.drawn.material, which));
        let r = ui.interact(
            Rect::from_center_size(at, Vec2::splat(metrics::ICON_SMALL)),
            id,
            Sense::click(),
        );
        let label = m.drawn.label.clone();
        r.widget_info(|| egui::WidgetInfo::labeled(egui::Role::Image, true, &label));
        card(&r, m.title, &m.hint, None, false);
        if r.clicked() {
            select = Some(m.drawn.material.clone());
        }
        if let Some(c) = &m.cut {
            r.context_menu(|ui| point_menu(ui, c, out));
        }
        let pinned = inp.pinned == Some(m.drawn.material.as_str());
        let colour = if r.hovered() || r.context_menu_opened() {
            accent
        } else if m.drawn.dim {
            t.text_dim
        } else if pinned {
            accent
        } else {
            t.text
        };
        m.drawn.colour = colour;
        paint_mark(&inner, at, m.drawn.style, colour);
        // Start here's label above the mark, Your setting's below, so
        // the two never cover each other when they sit on one spot; on
        // the right half they read to the left of the mark.
        let label_at = match m.drawn.mark {
            Mark::StartHere => Some(egui::Align::BOTTOM),
            Mark::YourSetting => Some(egui::Align::TOP),
            _ => None,
        };
        if let Some(v) = label_at {
            let right = at.x > plot.center().x;
            let dx = if right {
                -metrics::ICON_SMALL
            } else {
                metrics::ICON_SMALL
            };
            let dy = if v == egui::Align::BOTTOM {
                -metrics::SPACE_2
            } else {
                metrics::SPACE_2
            };
            let h = if right {
                egui::Align::RIGHT
            } else {
                egui::Align::LEFT
            };
            // Start here is short on the graph; its values are in its
            // card. Both labels sit on a backing in the window's colour,
            // so the areas and the marks under them never make them hard
            // to read.
            let shown = match m.drawn.mark {
                Mark::StartHere => text::START_HERE_TITLE.to_string(),
                _ => m.drawn.label.clone(),
            };
            let galley = inner.layout_no_wrap(shown, metrics::small(), t.text);
            let rect = egui::Align2([h, v]).anchor_size(at + vec2(dx, dy), galley.size());
            inner.rect_filled(rect.expand(metrics::SPACE_2), t.radius, t.panel);
            inner.galley(rect.min, galley, t.text);
        }
        g.drawn.push(m.drawn);
    }

    // Nothing cut yet: say so (an export machine has no numbers at all);
    // and count the cuts that have no place here.
    let empty = (!any_cut).then(|| {
        if inp.export {
            text::EXPORT_NO_VALUES.to_string()
        } else {
            text::NO_CUTS.to_string()
        }
    });
    let lines: Vec<(String, String)> = empty
        .map(|l| (l.clone(), l))
        .into_iter()
        .chain((unplaced > 0).then(|| (text::unplaced(unplaced), text::UNPLACED_HINT.to_string())))
        .collect();
    if !lines.is_empty() {
        ui.scope_builder(
            egui::UiBuilder::new().max_rect(plot.shrink(metrics::SPACE_8)),
            |ui| {
                for (line, hint) in &lines {
                    let l = ui.add(
                        egui::Label::new(RichText::new(line).color(t.text_dim))
                            .wrap()
                            .selectable(false),
                    );
                    card(&l, text::PLOT_TITLE, hint, None, false);
                }
            },
        );
    }

    // A click on an area selects its type; the card says what is there.
    if select.is_none()
        && bg.clicked()
        && let Some(p) = bg.interact_pointer_pos()
        && let Some(id) = envelope_at(&g.hulls, p)
    {
        select = Some(id.to_string());
    }
    if !mark_hovered && !bg.dragged() {
        let name = under.as_ref().map(|id| {
            inp.type_names
                .iter()
                .find(|(t, _)| t == id)
                .map_or_else(|| id.clone(), |(_, n)| n.clone())
        });
        let hint = text::envelope_hint(inp.machine_name);
        match &name {
            Some(n) => card_on_plot(&bg, n, &hint),
            None => card_on_plot(&bg, text::PLOT_TITLE, text::PLOT_HINT),
        }
    }
    select
}

/// The card of the Start here mark: its values (the mark's name, as
/// `label`), then what Start here is. The mark itself is labelled only
/// "Start here".
pub fn start_here_hint(label: &str) -> String {
    crate::ui::groups::with_note(text::START_HERE_HINT, &format!("\n\n{label}."))
}
