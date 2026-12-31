//! The mat canvas: the mat in its colour, the printed grid, rulers, the
//! objects and the selection. It holds no geometry logic: it draws the
//! placed paths the engine gives (see `prepare::Snapshot`) and converts
//! between screen points and millimetres with [`CanvasView`]. Moves and
//! scales are sent as one registry command when the drag ends.

use crate::ui::metrics;
use egui::{Align2, Color32, Pos2, Rect, Sense, Stroke, Ui, Vec2, pos2, vec2};
use flatcraft_device::MediaKind;
use flatcraft_engine::placement;
use flatcraft_engine::reach::{self, Unreached};
use flatcraft_engine::roll::RollExtent;
use flatcraft_engine::start::Edge;
use serde_json::json;

use super::help::{self, PrepareKey};
use super::prepare::{Drag, NUDGE_BURST, Nudge, ObjView, PrepareState, SelectTool, Snapshot};
use super::theme::Tokens;
use super::{Action, fonts};
use super::{auto_group, canvas_snap, context_menu, covered, inside};
use flatcraft_core::document::ObjectId;
use flatcraft_core::geometry::FillRule;
use flatcraft_core::line_style::LineStyle;
use flatcraft_core::test_pattern::PatternSize;
use flatcraft_engine::lasso::{self, Lasso, Outlines};
use flatcraft_engine::line_styles::{CutAs, RingStyles};

/// Points per millimetre at 100 %: the CSS reference of 96 points per inch.
pub const PX_PER_MM_100: f32 = 96.0 / 25.4;
/// Zoom limits, in points per millimetre.
pub const MIN_PX_PER_MM: f32 = 0.1;
pub const MAX_PX_PER_MM: f32 = 200.0;
/// Distance of the printed grid lines.
pub const GRID_MM: f64 = 10.0;
/// Width of the rulers, in points.
pub const RULER: f32 = 18.0;
/// Half size of a selection handle, in points.
pub const HANDLE: f32 = 4.0;
/// Pick distance around a handle, in points.
pub const HANDLE_PICK: f32 = 7.0;
/// How far from a corner the rotate zone reaches, in points: from the end
/// of the handle's pick area out to 14 points past the handle's edge, and
/// only outside the selection box.
pub const ROTATE_REACH: f32 = HANDLE + 14.0;
/// The steps of a turn with Shift held, in degrees.
pub const SNAP_DEG: f64 = 15.0;

/// Pan and zoom of the mat canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct CanvasView {
    /// Screen position of the mm origin (the grid's 0,0), in points.
    pub offset: Vec2,
    /// Screen points per millimetre.
    pub px_per_mm: f32,
}

impl Default for CanvasView {
    fn default() -> Self {
        Self {
            offset: Vec2::ZERO,
            px_per_mm: 2.0,
        }
    }
}

impl CanvasView {
    pub fn screen_to_mm(&self, p: Pos2) -> kurbo::Point {
        let s = f64::from(self.px_per_mm);
        kurbo::Point::new(
            (f64::from(p.x) - f64::from(self.offset.x)) / s,
            (f64::from(p.y) - f64::from(self.offset.y)) / s,
        )
    }

    pub fn mm_to_screen(&self, p: kurbo::Point) -> Pos2 {
        let s = f64::from(self.px_per_mm);
        pos2(
            (p.x * s + f64::from(self.offset.x)) as f32,
            (p.y * s + f64::from(self.offset.y)) as f32,
        )
    }

    pub fn rect_to_screen(&self, r: kurbo::Rect) -> Rect {
        Rect::from_two_pos(
            self.mm_to_screen(kurbo::Point::new(r.x0, r.y0)),
            self.mm_to_screen(kurbo::Point::new(r.x1, r.y1)),
        )
    }

    /// Zooms by `factor`, keeping the millimetre under `at` in place.
    pub fn zoom_about(&mut self, at: Pos2, factor: f32) {
        let mm = self.screen_to_mm(at);
        self.px_per_mm = (self.px_per_mm * factor).clamp(MIN_PX_PER_MM, MAX_PX_PER_MM);
        let now = self.mm_to_screen(mm);
        self.offset += at - now;
    }

    /// The view that shows `mm` as large as fits into `screen`, centred.
    /// This view moved so `mm` sits in the middle of `screen`, at the same
    /// zoom when it fits there, else zoomed to fit it.
    pub fn showing(self, mm: kurbo::Rect, screen: Rect) -> Self {
        let w = mm.width() as f32 * self.px_per_mm;
        let h = mm.height() as f32 * self.px_per_mm;
        if w > screen.width() || h > screen.height() {
            return Self::fit(mm, screen);
        }
        let centre = mm.center();
        Self {
            offset: screen.center().to_vec2()
                - vec2(
                    centre.x as f32 * self.px_per_mm,
                    centre.y as f32 * self.px_per_mm,
                ),
            px_per_mm: self.px_per_mm,
        }
    }

    pub fn fit(mm: kurbo::Rect, screen: Rect) -> Self {
        let w = mm.width().max(1.0) as f32;
        let h = mm.height().max(1.0) as f32;
        let px = (screen.width() / w)
            .min(screen.height() / h)
            .clamp(MIN_PX_PER_MM, MAX_PX_PER_MM);
        let centre = mm.center();
        let offset = screen.center().to_vec2() - vec2(centre.x as f32 * px, centre.y as f32 * px);
        Self {
            offset,
            px_per_mm: px,
        }
    }
}

// ---------------------------------------------------------------- colours

pub use flatcraft_core::colour::{
    contrast_colour, contrast_ratio, cut_colour, luminance, margin_colour, object_colour,
    reads_on_all, selection_colour, weed_colour,
};

/// The weed path colour on `mat` for the theme `t` (see [`weed_colour`]).
pub fn weed_rgb(mat: [u8; 3], t: &Tokens) -> Color32 {
    let w = t.weed_path;
    rgb(weed_colour(mat, [w.r(), w.g(), w.b()]))
}

pub fn rgb(c: [u8; 3]) -> Color32 {
    Color32::from_rgb(c[0], c[1], c[2])
}

// ---------------------------------------------------------------- drawing

/// What the canvas found under the pointer.
#[derive(Debug, Clone, Copy, PartialEq)]
enum Hit {
    /// Handle `0..8` of the selection box: the corners (top-left,
    /// top-right, bottom-right, bottom-left), then the middles of the sides
    /// (top, right, bottom, left).
    Handle(usize),
    /// The rotate zone just outside corner `0..4` of the selection box.
    Rotate(usize),
    /// Point `i` of the one bridge selected on its own.
    Point(usize),
    /// End `i` (0 or 1) of the one line selected on its own.
    End(usize),
    Object(u64),
    Nothing,
}

/// What the pointer looks like over a hit.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Look {
    /// The resize cursor of handle `i`.
    Resize(usize),
    /// The painted rotate cursor.
    Rotate,
    Plain,
}

/// The look of the pointer over `hit` with `mods` held: a corner handle
/// with Cmd (macOS) or Ctrl held rotates, so it shows the rotate cursor.
fn look(hit: Hit, mods: egui::Modifiers) -> Look {
    match hit {
        Hit::Handle(i) if i < 4 && help::held(mods, PrepareKey::RotateOnCorner) => Look::Rotate,
        Hit::Handle(i) => Look::Resize(i),
        Hit::Rotate(_) => Look::Rotate,
        Hit::Point(_) | Hit::End(_) | Hit::Object(_) | Hit::Nothing => Look::Plain,
    }
}

/// The anchor names `object.scale` takes, in handle order.
const ANCHORS: [&str; 8] = [
    "top_left",
    "top_right",
    "bottom_right",
    "bottom_left",
    "top",
    "right",
    "bottom",
    "left",
];

/// The handle points of a box: the corners, then the middles of the sides
/// (see [`Hit::Handle`]).
fn handle_points(r: kurbo::Rect) -> [kurbo::Point; 8] {
    let c = r.center();
    [
        kurbo::Point::new(r.x0, r.y0),
        kurbo::Point::new(r.x1, r.y0),
        kurbo::Point::new(r.x1, r.y1),
        kurbo::Point::new(r.x0, r.y1),
        kurbo::Point::new(c.x, r.y0),
        kurbo::Point::new(r.x1, c.y),
        kurbo::Point::new(c.x, r.y1),
        kurbo::Point::new(r.x0, c.y),
    ]
}

/// The handle across the box from `handle`.
fn opposite(handle: usize) -> usize {
    if handle < 4 {
        (handle + 2) % 4
    } else {
        4 + (handle - 4 + 2) % 4
    }
}

/// A side of the box shorter than this on screen has no middle handle:
/// it would crowd the corners.
const SIDE_HANDLE_MIN: f32 = 4.0 * HANDLE_PICK;

/// Whether handle `i` is shown for a box of `screen` size.
fn handle_shown(i: usize, screen: Rect) -> bool {
    match i {
        4 | 6 => screen.width() >= SIDE_HANDLE_MIN,
        5 | 7 => screen.height() >= SIDE_HANDLE_MIN,
        _ => true,
    }
}

/// How the selection box is drawn and handled.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SelectionLook {
    /// Nothing selected.
    None,
    /// A solid box with handles, a rotate zone and a drag.
    Handles,
    /// Every selected object is hidden: a dashed box, no handles, and
    /// nothing on the canvas drags it (show it first, or use the fields).
    Hidden,
}

/// The look of the selection of `snap`.
pub fn selection_look(snap: &Snapshot) -> SelectionLook {
    let mut objs = snap
        .selection
        .iter()
        .filter_map(|id| snap.object(*id))
        .peekable();
    if objs.peek().is_none() {
        return SelectionLook::None;
    }
    if objs.any(ObjView::shown) {
        SelectionLook::Handles
    } else {
        SelectionLook::Hidden
    }
}

/// The common box of the selected objects, in mm: the shown ones, or all
/// when every one is hidden. Inside an object with shapes picked, the box
/// of the picked shapes: their handles scale and turn them.
pub fn selection_box(snap: &Snapshot) -> Option<kurbo::Rect> {
    if let Some((v, refs)) = inside::picks(snap) {
        return v.view.box_of(refs);
    }
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    drag_box(snap, &ids)
}

/// The box of the objects `ids` as the selection frame shows it: one test
/// pattern's page (the box the person sizes), else their common box.
/// Hidden members do not count while something shown is among them.
pub(crate) fn drag_box(snap: &Snapshot, ids: &[u64]) -> Option<kurbo::Rect> {
    if let Some(page) = snap
        .lone_pattern(ids)
        .and_then(|id| snap.object(id))
        .and_then(|o| o.page)
    {
        return Some(page);
    }
    snap.box_of(ids)
}

/// The hover card of a side handle of a test pattern (the spec's text).
/// What the cards of a test pattern's side and of an auto group's frame
/// handle add: the dragged edges snap, and how to place them freely.
pub static SNAPPING_HANDLE_NOTE: std::sync::LazyLock<String> = std::sync::LazyLock::new(|| {
    format!(
        "The edges you drag snap to the grid and to other objects. {}",
        super::help::suspend_sentence(super::help::Os::CURRENT)
    )
});

pub const PATTERN_HANDLE_CARD: &str = "Drag to fit your piece. The tests keep their size and rearrange to use the least material; the other side follows.";

/// The live page of a [`Drag::PatternSize`] on the mat (mm), the opposite
/// side fixed, and the tests' layout on it: one lookup in the pattern's
/// cached width table. The release sends the same size, so the page and
/// the places it shows are what the command makes.
pub fn pattern_drag_layout(
    snap: &Snapshot,
    d: &Drag,
) -> Option<(kurbo::Rect, flatcraft_engine::patterns::Layout)> {
    let Drag::PatternSize { handle, start, .. } = d else {
        return None;
    };
    let (f, size) = pattern_drag_size(snap, d)?;
    let layout = match size {
        PatternSize::Width(w) => f.for_width(w),
        PatternSize::Height(h) => f.for_height(h),
    };
    let (w, h) = (layout.page.x, layout.page.y);
    let page = match handle {
        // The left side: the right edge stays.
        7 => kurbo::Rect::new(start.x1 - w, start.y0, start.x1, start.y0 + h),
        // The top: the bottom edge stays.
        4 => kurbo::Rect::new(start.x0, start.y1 - h, start.x0 + w, start.y1),
        _ => kurbo::Rect::new(start.x0, start.y0, start.x0 + w, start.y0 + h),
    };
    Some((page, layout))
}

/// The width table of the pattern a [`Drag::PatternSize`] sizes (one
/// cache lookup), the pointer's width or height, and the smallest the
/// tests allow on that axis. Not held yet: [`pattern_drag_size`] does.
pub(crate) fn pattern_drag_raw(
    snap: &Snapshot,
    d: &Drag,
) -> Option<(
    std::sync::Arc<flatcraft_engine::patterns::Frontier>,
    f64,
    f64,
)> {
    let Drag::PatternSize {
        id,
        handle,
        start,
        current,
        ..
    } = d
    else {
        return None;
    };
    let tp = snap.object(*id)?.test_pattern.as_ref()?;
    let f = flatcraft_engine::patterns::frontier(&tp.tests, &tp.ladder);
    let (raw, min) = match handle {
        5 => (current.x - start.x0, f.min_width()),
        7 => (start.x1 - current.x, f.min_width()),
        6 => (current.y - start.y0, f.min_height()),
        4 => (start.y1 - current.y, f.min_height()),
        _ => return None,
    };
    Some((f, raw, min))
}

/// The width table of the pattern a [`Drag::PatternSize`] sizes (one
/// cache lookup) and the size it sets now: the snapped size, else the
/// pointer's, held at the smallest the tests allow and the most the
/// command takes.
fn pattern_drag_size(
    snap: &Snapshot,
    d: &Drag,
) -> Option<(
    std::sync::Arc<flatcraft_engine::patterns::Frontier>,
    PatternSize,
)> {
    let Drag::PatternSize {
        handle, snapped, ..
    } = d
    else {
        return None;
    };
    let (f, raw, min) = pattern_drag_raw(snap, d)?;
    let max = flatcraft_engine::patterns::OPEN_HEIGHT_MM.max(min);
    // A snap outside what the size may be is not taken.
    let v = snapped
        .filter(|s| (min..=max).contains(s))
        .unwrap_or(raw)
        .max(min)
        .min(max);
    Some((
        f,
        if handle % 2 == 1 {
            PatternSize::Width(v)
        } else {
            PatternSize::Height(v)
        },
    ))
}

/// The `object.set_test_pattern` a side handle drag of a pattern sends
/// when it ends: the size it shows, with the opposite side kept.
fn pattern_size_action(snap: &Snapshot, d: &Drag) -> Option<Action> {
    let Drag::PatternSize {
        doc_id,
        id,
        handle,
        start,
        current,
        ..
    } = d
    else {
        return None;
    };
    if *current == handle_points(*start)[*handle] {
        return None;
    }
    let (_, size) = pattern_drag_size(snap, d)?;
    let mut params = match size {
        PatternSize::Width(w) => json!({ "id": id, "width_mm": w }),
        PatternSize::Height(h) => json!({ "id": id, "height_mm": h }),
    };
    match handle {
        7 => params["anchor"] = json!("top_right"),
        4 => params["anchor"] = json!("bottom_left"),
        _ => {}
    }
    Some(Action::run(*doc_id, "object.set_test_pattern", params))
}

/// Which handles the selection box has.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Grips {
    /// Corners, sides and the rotate zone.
    All,
    /// A linked outline is selected: the rotate zone only. Its size comes
    /// from its sources, so it has no scale handles.
    RotateOnly,
    /// One test pattern on its own: the four sides, which set its width
    /// or height. No corners, no rotate zone.
    Sides,
    /// A test pattern with other objects: no handles, it only moves.
    None,
    /// One Auto-arrange group selected whole: the handles of its frame,
    /// which resize the frame. The rotate zone only shows why it does not
    /// turn.
    Frame,
    /// A selection that holds an Auto-arrange group with other things:
    /// the handles and the rotate zone are dimmed and only say why.
    Refused,
}

/// The handles of the selection of `snap`.
pub fn grips(snap: &Snapshot) -> Grips {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    if inside::picks(snap).is_some() {
        // The lines of a basic shape stay where its settings put them.
        if inside::fixed_why(snap).is_some() {
            Grips::Refused
        } else {
            Grips::All
        }
    } else if snap.lone_bridge().is_some() || snap.lone_line().is_some() {
        // Its points (a line's ends) have handles of their own; it turns
        // as usual.
        Grips::RotateOnly
    } else if auto_group::whole_alone(snap, &ids).is_some() {
        Grips::Frame
    } else if auto_group::scale_refusal_for(snap, &ids).is_some() {
        Grips::Refused
    } else if snap.lone_pattern(&ids).is_some() {
        Grips::Sides
    } else if snap.pattern_why(&ids).is_some() {
        Grips::None
    } else if snap.selected().any(ObjView::is_outline) {
        Grips::RotateOnly
    } else {
        Grips::All
    }
}

/// Whether handle `i` grabs the pointer for a box of `screen` size. A
/// pattern's side on a box too small on screen (the rule of
/// [`handle_shown`]) is drawn but not grabbed, so the tiny box still
/// moves instead of being all handles.
fn grip_picked(grips: Grips, i: usize, screen: Rect) -> bool {
    match grips {
        Grips::Sides => i >= 4 && handle_shown(i, screen),
        _ => grip_shown(grips, i, screen),
    }
}

/// Whether handle `i` is shown for a box of `screen` size. A pattern's
/// sides always show: it has no corners to crowd.
fn grip_shown(grips: Grips, i: usize, screen: Rect) -> bool {
    match grips {
        Grips::All | Grips::Frame | Grips::Refused => handle_shown(i, screen),
        Grips::Sides => i >= 4,
        Grips::RotateOnly | Grips::None => false,
    }
}

/// The selection box as it is right now: during a drag, where the drag
/// has it. The Position and size fields and the selection frame show it.
pub fn live_box(snap: &Snapshot, st: &PrepareState) -> Option<kurbo::Rect> {
    // Picked shapes inside an object: where the drag has them.
    if let Some(d) = st
        .drag
        .as_ref()
        .filter(|d| inside::drag_shapes(d).is_some())
    {
        return inside::drag_box(snap, d);
    }
    // A move shows the box of the drag's own objects (a deep pick drags
    // one member while the selection may still be the group). The snap
    // and its guides may use a larger box, when outlines move along.
    if let Some(Drag::Move {
        ids,
        start,
        current,
        offset,
        ..
    }) = &st.drag
    {
        return drag_box(snap, ids).map(|b| b + (*current - *start + *offset));
    }
    let b = selection_box(snap)?;
    Some(match &st.drag {
        Some(d @ Drag::Scale { .. }) => drag_stretch(d).map_or(b, |s| s.apply(b)),
        Some(d @ Drag::Rotate { ids, .. }) => drag_turn(d)
            .and_then(|a| turned_box(snap, ids, a))
            .unwrap_or(b),
        Some(d @ Drag::PatternSize { .. }) => pattern_drag_layout(snap, d).map_or(b, |(p, _)| p),
        Some(d @ Drag::FrameSize { .. }) => auto_group::live_frame(d).map_or(b, |(_, f)| f),
        Some(d @ Drag::LineEnd { id, .. }) => snap.object(*id).map_or(b, |o| {
            let [p, q] = super::shape_tool::ends_now(o, Some(d));
            kurbo::Rect::from_points(p, q)
        }),
        _ => b,
    })
}

/// The box of the objects `ids` placed with the extra affine `a`: the box
/// of their turned outlines.
fn turned_box(snap: &Snapshot, ids: &[u64], a: kurbo::Affine) -> Option<kurbo::Rect> {
    ids.iter()
        .filter_map(|id| snap.object(*id))
        .filter_map(|o| {
            let place = a * kurbo::Affine::translate(o.transform.center_mm.to_vec2());
            let mut pts = o.shape.lines.iter().flat_map(|l| l.points.iter());
            let first = pts.next().map(|p| place * *p);
            match first {
                Some(f) => Some(pts.fold(kurbo::Rect::from_points(f, f), |r, p| {
                    r.union_pt(place * *p)
                })),
                // No outline (yet): the turned box.
                None => o.bounds().map(|b| a.transform_rect_bbox(b)),
            }
        })
        .reduce(|a, b| a.union(b))
}

/// The angle the Angle field shows: the rotation all selected objects
/// share, plus the turn of a rotate drag, in [0, 360). `None` while they
/// are turned different ways (the field says Mixed) or nothing is
/// selected.
pub fn live_angle(snap: &Snapshot, st: &PrepareState) -> Option<f64> {
    // Picked shapes show their turn since the trace or import; a whole
    // group shows its own angle.
    let common = match inside::picks(snap) {
        Some((v, refs)) => v.view.angle_of(refs)?,
        None => common_angle(snap.units().into_iter().filter_map(|u| snap.unit_angle(u)))?,
    };
    let turn = match &st.drag {
        Some(d @ Drag::Rotate { .. }) => rotate_delta_of(d).unwrap_or(0.0),
        _ => 0.0,
    };
    Some(normalise_deg(common + turn))
}

/// The one angle of `angles`, if they are all the same (359.9999 counts as
/// 0); `None` for none or different ones.
pub fn common_angle(mut angles: impl Iterator<Item = f64>) -> Option<f64> {
    let first = angles.next()?;
    angles
        .all(|a| wrap_180(a - first).abs() < 1e-6)
        .then_some(first)
}

/// `deg` in [0, 360), with a value that would show as 360.00 as 0.
pub fn normalise_deg(deg: f64) -> f64 {
    let r = deg.rem_euclid(360.0);
    // + 0.0 turns -0.0 into 0.0.
    if 360.0 - r < 0.005 { 0.0 } else { r + 0.0 }
}

/// `deg` in (-180, 180].
fn wrap_180(deg: f64) -> f64 {
    let r = deg.rem_euclid(360.0);
    if r > 180.0 { r - 360.0 } else { r }
}

/// The turn of a rotate drag from `start` to `current` about `pivot`, in
/// degrees clockwise on screen (y down), in (-180, 180]. With `snap` the
/// result snaps to [`SNAP_DEG`] steps: the angle of the one object turned
/// (`base`), or the turn itself for several (`base` None).
pub fn rotate_delta(
    pivot: kurbo::Point,
    start: kurbo::Point,
    current: kurbo::Point,
    base: Option<f64>,
    snap: bool,
) -> f64 {
    // atan2 grows clockwise on screen, because y points down.
    let angle = |p: kurbo::Point| (p - pivot).atan2().to_degrees();
    let d = wrap_180(angle(current) - angle(start));
    if !snap {
        return d;
    }
    let step = |v: f64| (v / SNAP_DEG).round() * SNAP_DEG;
    match base {
        Some(b) => wrap_180(step(b + d) - b),
        None => wrap_180(step(d)),
    }
}

/// The turn of a rotate drag so far, in degrees.
pub(crate) fn rotate_delta_of(d: &Drag) -> Option<f64> {
    match d {
        Drag::Rotate {
            pivot,
            start,
            current,
            base,
            snap,
            ..
        } => Some(rotate_delta(*pivot, *start, *current, *base, *snap)),
        _ => None,
    }
}

/// The affine of a rotate drag so far: the turn about its pivot.
pub(crate) fn drag_turn(d: &Drag) -> Option<kurbo::Affine> {
    let deg = rotate_delta_of(d)?;
    let Drag::Rotate { pivot, .. } = d else {
        return None;
    };
    let p = pivot.to_vec2();
    Some(
        kurbo::Affine::translate(p)
            * kurbo::Affine::rotate(deg.to_radians())
            * kurbo::Affine::translate(-p),
    )
}

/// A rotate drag of the selection that starts at `start` (mm): one
/// object turns about its own centre, several about the mean of their
/// centres, as `object.rotate` does. Picked shapes inside an object turn
/// about the centre of their common box, as `shape.rotate` does.
fn rotate_drag(snap: &Snapshot, start: kurbo::Point) -> Option<Drag> {
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    if let Some((v, refs)) = inside::picks(snap) {
        return Some(Drag::Rotate {
            doc_id: snap.doc_id,
            ids: vec![v.id],
            pivot: v.view.box_of(refs)?.center(),
            start,
            current: start,
            base: v.view.angle_of(refs),
            snap: false,
            shapes: Some(refs.to_vec()),
        });
    }
    // A whole group turns as one piece about its box centre, and so does
    // a linked outline with its sources.
    let units = snap.units_of(&ids);
    let centres: Vec<kurbo::Point> = snap
        .pieces_of(&units)
        .iter()
        .filter_map(|p| snap.piece_centre(p))
        .collect();
    let pivot = placement::mean_centre(&centres)?;
    let base = match units.as_slice() {
        [one] => snap.unit_angle(*one),
        _ => None,
    };
    Some(Drag::Rotate {
        doc_id: snap.doc_id,
        ids,
        pivot,
        start,
        current: start,
        base,
        snap: false,
        shapes: None,
    })
}

/// The `object.rotate` a rotate drag sends when it ends, if it turned
/// anything: one object gets its new angle, several turn as one group.
fn rotate_action(d: &Drag) -> Option<Action> {
    if inside::drag_shapes(d).is_some() {
        return inside::release_action(d);
    }
    let Drag::Rotate {
        doc_id, ids, base, ..
    } = d
    else {
        return None;
    };
    let deg = rotate_delta_of(d)?;
    if deg.abs() <= 1e-9 {
        return None;
    }
    Some(match base {
        Some(b) => Action::run(
            *doc_id,
            "object.rotate",
            json!({ "ids": ids, "angle_deg": normalise_deg(b + deg) }),
        ),
        None => super::ribbon::rotate_action(*doc_id, ids, deg, false),
    })
}

/// The scale in percent a handle drag has reached, when it keeps the
/// shape.
pub fn live_percent(st: &PrepareState) -> Option<f64> {
    st.drag
        .as_ref()
        .and_then(drag_stretch)
        .filter(Stretch::uniform)
        .map(|s| s.fx * 100.0)
}

/// Why the width and height of these objects (or, inside an object, of
/// the picked shapes) cannot change apart, and what to do about it, or
/// `None` when they can. `object.scale` changes
/// them apart only for objects turned by a multiple of 90 degrees, and
/// linked copies (which share one scale) must be turned the same way.
pub fn aspect_lock(snap: &Snapshot, ids: &[u64]) -> Option<&'static str> {
    // Picked shapes inside an object: the rule of `shape.scale`.
    if let Some((v, refs)) = inside::picks(snap) {
        return (!flatcraft_engine::shapes::view::free_aspect(&v.view, refs))
            .then_some(flatcraft_engine::commands::shapes::TURNED);
    }
    // One Auto-arrange group on its own: its frame resizes freely.
    if auto_group::whole_alone(snap, ids).is_some() {
        return None;
    }
    let objects: Vec<_> = ids.iter().filter_map(|id| snap.object(*id)).collect();
    let quarter = |deg: f64| {
        let q = deg / 90.0;
        ((q - q.round()).abs() < 1e-9).then(|| (q.round() as i64).rem_euclid(2) == 1)
    };
    if objects
        .iter()
        .any(|o| quarter(o.transform.rotation_deg).is_none())
    {
        return Some(if objects.len() > 1 {
            "One of these objects is turned by an angle that is not a multiple of 90 degrees, so they keep their shape. Type 0, 90, 180 or 270 in the Angle field of Position and size to change width and height apart."
        } else {
            "This object is turned by an angle that is not a multiple of 90 degrees, so it keeps its shape. Type 0, 90, 180 or 270 in the Angle field of Position and size to change width and height apart."
        });
    }
    let crossed = objects.iter().any(|a| {
        objects.iter().any(|b| {
            a.link_group.is_some()
                && a.link_group == b.link_group
                && quarter(a.transform.rotation_deg) != quarter(b.transform.rotation_deg)
        })
    });
    crossed.then_some(
        "Linked copies here are turned different ways and share one scale, so they keep their shape. Select only copies turned the same way, or Unlink copies, to change width and height apart.",
    )
}

/// Whether width and height of these objects can change apart (see
/// [`aspect_lock`]).
pub fn free_aspect(snap: &Snapshot, ids: &[u64]) -> bool {
    !ids.is_empty() && aspect_lock(snap, ids).is_none()
}

/// The factor a corner drag scales by when it keeps the shape: the pointer
/// projected onto the diagonal from the fixed point.
fn corner_factor(anchor: kurbo::Point, corner: kurbo::Point, pointer: kurbo::Point) -> f64 {
    let d = corner - anchor;
    let len2 = d.hypot2();
    if len2 <= 1e-12 {
        return 1.0;
    }
    ((pointer - anchor).dot(d) / len2).max(MIN_FACTOR)
}

/// The smallest factor a handle drag gives: a drag past the fixed point
/// does not mirror.
pub(crate) const MIN_FACTOR: f64 = 0.01;

/// What a handle drag does: the factors along x and y about a fixed point.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Stretch {
    pub fx: f64,
    pub fy: f64,
    pub anchor: kurbo::Point,
    /// The `object.scale` anchor of the fixed point.
    pub anchor_name: &'static str,
}

impl Stretch {
    pub fn uniform(&self) -> bool {
        (self.fx - self.fy).abs() < 1e-12
    }

    pub fn affine(&self) -> kurbo::Affine {
        let a = self.anchor.to_vec2();
        kurbo::Affine::translate(a)
            * kurbo::Affine::scale_non_uniform(self.fx, self.fy)
            * kurbo::Affine::translate(-a)
    }

    pub fn apply(&self, r: kurbo::Rect) -> kurbo::Rect {
        self.affine().transform_rect_bbox(r)
    }
}

/// The stretch of a drag of `handle` of the box `start` to `pointer`.
/// `keep` keeps the shape; `centre` scales about the centre instead of
/// the opposite corner or side. A corner changes both sides, a side only
/// its own unless the shape is kept.
pub fn stretch(
    start: kurbo::Rect,
    handle: usize,
    pointer: kurbo::Point,
    keep: bool,
    centre: bool,
) -> Stretch {
    let points = handle_points(start);
    let grip = points[handle];
    let (anchor, anchor_name) = if centre {
        (start.center(), "center")
    } else {
        let o = opposite(handle);
        (points[o], ANCHORS[o])
    };
    let along = |p: f64, g: f64, a: f64| {
        if (g - a).abs() <= 1e-9 {
            1.0
        } else {
            ((p - a) / (g - a)).max(MIN_FACTOR)
        }
    };
    let fx = along(pointer.x, grip.x, anchor.x);
    let fy = along(pointer.y, grip.y, anchor.y);
    let (fx, fy) = match (handle, keep) {
        (0..=3, true) => {
            let f = corner_factor(anchor, grip, pointer);
            (f, f)
        }
        (0..=3, false) => (fx, fy),
        (5 | 7, true) => (fx, fx),
        (5 | 7, false) => (fx, 1.0),
        (_, true) => (fy, fy),
        (_, false) => (1.0, fy),
    };
    Stretch {
        fx,
        fy,
        anchor,
        anchor_name,
    }
}

/// Whether a handle drag keeps the shape: Keep aspect, flipped by Shift,
/// or always when width and height cannot change apart. `false` for any
/// other drag.
pub(crate) fn drag_keeps_shape(d: &Drag) -> bool {
    match d {
        Drag::Scale {
            keep, free, flip, ..
        } => !*free || (*keep != *flip),
        _ => false,
    }
}

/// The stretch of a handle drag so far, with its modifiers, as the
/// pointer has it (before the snap).
pub(crate) fn raw_stretch(d: &Drag) -> Option<Stretch> {
    match d {
        Drag::Scale {
            handle,
            start,
            current,
            centre,
            ..
        } => Some(stretch(
            *start,
            *handle,
            *current,
            drag_keeps_shape(d),
            *centre,
        )),
        _ => None,
    }
}

/// The stretch of a handle drag so far: the pointer's, with the snapped
/// factors of this frame when it snapped. A drag that keeps the shape
/// stops at the size limits of the texts in it.
pub(crate) fn drag_stretch(d: &Drag) -> Option<Stretch> {
    let s = raw_stretch(d)?;
    let s = match d {
        Drag::Scale {
            snapped: Some((fx, fy)),
            ..
        } => Stretch {
            fx: *fx,
            fy: *fy,
            ..s
        },
        _ => s,
    };
    Some(match d {
        Drag::Scale {
            limits: Some((lo, hi)),
            ..
        } if s.uniform() => {
            let f = s.fx.clamp(*lo, *hi);
            Stretch { fx: f, fy: f, ..s }
        }
        _ => s,
    })
}

/// The factors a uniform handle drag of the objects `ids` (groups for
/// all the objects in them) may take so no text in them goes below 1 mm
/// or above 500 mm (`flatcraft_core::text::SIZE_MM`); `None` without a
/// text. The factor is the texts' own: a selection that holds a linked
/// outline (whose margin would change the factor the engine gives its
/// sources) has no scale handles ([`grips`] is `RotateOnly`), and an
/// outline that is not selected is not part of the box.
pub fn text_limits(snap: &Snapshot, ids: &[u64]) -> Option<(f64, f64)> {
    let range = flatcraft_core::text::SIZE_MM;
    ids.iter()
        .flat_map(|id| snap.leaves_of(*id))
        .filter_map(|l| Some(snap.object(l)?.text.as_ref()?.size_mm))
        .filter(|size| *size > 0.0)
        .fold(None, |acc, size| {
            let (lo, hi) = (range.start() / size, range.end() / size);
            Some(match acc {
                None => (lo, hi),
                Some((a, b)) => (f64::max(a, lo), f64::min(b, hi)),
            })
        })
}

/// The group the person is in: it still exists in this document and the
/// selection lies in it (a selection made elsewhere, in the Objects panel
/// or with Select all, leaves it). An empty selection stays in it, so a
/// member cut from the group pastes back into it.
pub fn entered(snap: &Snapshot, st: &PrepareState) -> Option<u64> {
    let (doc, g) = st.entered?;
    let g = flatcraft_core::document::ObjectId(g);
    (doc == snap.doc_id
        && snap.tree.is_group(g)
        && snap
            .selection
            .iter()
            .all(|id| snap.tree.within(flatcraft_core::document::ObjectId(*id), g)))
    .then_some(g.0)
}

/// Forgets the group the person entered in this document when it is gone,
/// or when objects outside it are selected (Select All, an agent), so an
/// undo or redo that empties the selection later never enters it again
/// by itself. An empty selection keeps it: after a Cut inside the group,
/// Paste goes back in.
pub fn prune_entered(st: &mut PrepareState, snap: &Snapshot) {
    let Some((doc, g)) = st.entered else {
        return;
    };
    if doc == snap.doc_id && entered(snap, st).is_none() {
        let gone = !snap.tree.is_group(flatcraft_core::document::ObjectId(g));
        if gone || !snap.selection.is_empty() {
            st.entered = None;
        }
    }
}

/// What a click on object `leaf` selects, and the group the person is in
/// afterwards. A click picks the whole outermost group of the object, as
/// one object. `deep` (a double-click, or Cmd-click on macOS and
/// Ctrl-click elsewhere) picks the object alone and goes into its group.
/// Inside a group, a click on one of its members picks that member (or
/// the nested group it is in); a click outside leaves the group.
pub fn pick(snap: &Snapshot, st: &PrepareState, leaf: u64, deep: bool) -> (Vec<u64>, Option<u64>) {
    let tree = &snap.tree;
    let id = flatcraft_core::document::ObjectId(leaf);
    if deep {
        return (vec![leaf], tree.parent(id).map(|g| g.0));
    }
    if let Some(g) = entered(snap, st)
        && tree.within(id, flatcraft_core::document::ObjectId(g))
    {
        // The child of the group that holds the object.
        let up = tree.ancestors(id);
        let child = match up.iter().position(|a| a.0 == g) {
            Some(0) | None => leaf,
            Some(k) => up[k - 1].0,
        };
        return (snap.leaves_of(child), Some(g));
    }
    (snap.leaves_of(tree.top(id).0), None)
}

/// Escape inside a group: leaves it and returns the whole group's objects
/// to select, or `None` when the person is in no group.
pub fn leave_group(snap: &Snapshot, st: &mut PrepareState) -> Option<Vec<u64>> {
    let g = entered(snap, st)?;
    st.entered = None;
    Some(snap.leaves_of(g))
}

/// The last hit test and what it depended on: the hover card asks every
/// frame, and testing the fill of a large traced picture is not free, so
/// the test runs again only when the pointer moved, the view changed, or
/// the document, the selection or a shape did.
#[derive(Debug, Clone, Default)]
pub struct HitMemo {
    last: std::cell::RefCell<Option<(HitKey, Hit)>>,
    /// How many hit tests really ran (not answered from the memo).
    pub runs: std::cell::Cell<usize>,
}

#[derive(Debug, Clone, PartialEq)]
struct HitKey {
    doc_id: u64,
    doc_rev: u64,
    view: CanvasView,
    at: Pos2,
    /// The selection and every object's shape (its cached allocation) and
    /// centre, hashed.
    state: u64,
    /// The object one is inside: it has no handles there, its picked
    /// shapes have.
    inside: Option<u64>,
    picked: Vec<flatcraft_core::shapes::ShapeRef>,
}

impl HitKey {
    fn of(snap: &Snapshot, view: &CanvasView, at: Pos2) -> Self {
        use std::hash::{Hash, Hasher};
        let mut h = std::collections::hash_map::DefaultHasher::new();
        snap.selection.hash(&mut h);
        // The step view changes what is picked, and it changes without a
        // new revision.
        snap.step_view.active.hash(&mut h);
        snap.step_view.hidden.hash(&mut h);
        for o in &snap.objects {
            o.id.hash(&mut h);
            o.visible.hash(&mut h);
            (std::sync::Arc::as_ptr(&o.shape) as usize).hash(&mut h);
            o.transform.center_mm.x.to_bits().hash(&mut h);
            o.transform.center_mm.y.to_bits().hash(&mut h);
        }
        Self {
            doc_id: snap.doc_id,
            doc_rev: snap.doc_rev,
            view: *view,
            at,
            state: h.finish(),
            inside: snap.inside.as_ref().map(|v| v.id),
            picked: snap
                .inside
                .as_ref()
                .map_or_else(Vec::new, |v| v.picked.clone()),
        }
    }
}

/// [`hit_test`], answered from `memo` when nothing it reads changed.
fn hit_test_memo(snap: &Snapshot, view: &CanvasView, memo: &HitMemo, at: Pos2) -> Hit {
    let key = HitKey::of(snap, view, at);
    if let Some((k, hit)) = memo.last.borrow().as_ref()
        && *k == key
    {
        return *hit;
    }
    memo.runs.set(memo.runs.get() + 1);
    let hit = hit_test(snap, view, at);
    *memo.last.borrow_mut() = Some((key, hit));
    hit
}

fn hit_test(snap: &Snapshot, view: &CanvasView, at: Pos2) -> Hit {
    // A hidden selection has no handles and no rotate zone, and the
    // object one is inside has none of its own: its picked shapes have.
    if let Some(b) = selection_box(snap)
        && selection_look(snap) == SelectionLook::Handles
        && (snap.inside.is_none() || inside::picks(snap).is_some())
    {
        let screen = view.rect_to_screen(b);
        let grips = grips(snap);
        // The points of a bridge selected on its own come first.
        if let Some(o) = snap.lone_bridge()
            && let Some(i) = o
                .bridge_points()
                .iter()
                .position(|p| view.mm_to_screen(*p).distance(at) <= HANDLE_PICK)
        {
            return Hit::Point(i);
        }
        // So do the ends of a line selected on its own.
        if let Some(o) = snap.lone_line()
            && let Some(i) = super::shape_tool::line_ends(o)
                .iter()
                .position(|p| view.mm_to_screen(*p).distance(at) <= HANDLE_PICK)
        {
            return Hit::End(i);
        }
        // The corners first: they win where handles overlap.
        for (i, c) in handle_points(b).into_iter().enumerate() {
            if grip_picked(grips, i, screen) && view.mm_to_screen(c).distance(at) <= HANDLE_PICK {
                return Hit::Handle(i);
            }
        }
        // Then the rotate zone, just outside a corner. A handle always wins
        // inside its own pick area (above). An object that is not selected
        // wins over the zone only near one of its outlines, and never one
        // that lies behind the whole selection (a backing piece).
        if matches!(
            grips,
            Grips::All | Grips::RotateOnly | Grips::Frame | Grips::Refused
        ) && !screen.contains(at)
        {
            for (i, c) in handle_points(b).into_iter().take(4).enumerate() {
                if view.mm_to_screen(c).distance(at) <= ROTATE_REACH {
                    return outline_at(snap, view, at, b).map_or(Hit::Rotate(i), Hit::Object);
                }
            }
        }
    }
    object_at(snap, view, at).map_or(Hit::Nothing, Hit::Object)
}

/// The topmost visible object that is not selected and is hit at `at` as
/// a click hits it (on its line or fill, see [`hits`]), leaving out
/// objects whose box holds the whole selection box `selection` (mm).
fn outline_at(snap: &Snapshot, view: &CanvasView, at: Pos2, selection: kurbo::Rect) -> Option<u64> {
    let mm = view.screen_to_mm(at);
    let reach = f64::from(LINE_PICK / view.px_per_mm);
    // With a hair of slack: shapes that share an edge come out of the
    // import a few nanometres apart.
    let contains = |outer: kurbo::Rect, inner: kurbo::Rect| {
        let outer = outer.inflate(1e-3, 1e-3);
        outer.x0 <= inner.x0 && outer.y0 <= inner.y0 && outer.x1 >= inner.x1 && outer.y1 >= inner.y1
    };
    snap.objects
        .iter()
        .rev()
        .filter(|o| o.shown() && !snap.selection.contains(&o.id))
        .filter(|o| o.bounds().is_some_and(|b| !contains(b, selection)))
        .find(|o| hits(o, mm, reach))
        .map(|o| o.id)
}

/// How far from an object's line a click still hits it, in points.
pub const LINE_PICK: f32 = 4.0;

/// How far past the edge of a bridge's band a click still hits it, in
/// points.
pub const BRIDGE_PICK: f32 = 2.0;

/// The width of the selection box's line, and of the picked shapes'
/// outlines inside an object, in points.
pub const SELECTION_STROKE: f32 = 1.5;

/// The segments of a drawn line, closing ones included, in object space.
fn line_segments(
    l: &super::prepare::Line,
) -> impl Iterator<Item = (kurbo::Point, kurbo::Point)> + '_ {
    let pts = &l.points;
    let closing = (l.closed && pts.len() > 2).then(|| (pts[pts.len() - 1], pts[0]));
    pts.windows(2).map(|w| (w[0], w[1])).chain(closing)
}

/// Whether `mm` lies within `reach` mm of one of the lines of `o`, or of
/// the painted edge of a stroke (half its width out).
fn near_outline(o: &ObjView, mm: kurbo::Point, reach: f64) -> bool {
    let p = mm - o.transform.center_mm.to_vec2();
    o.shape.lines.iter().any(|l| {
        let r = reach + l.stroke_mm / 2.0;
        line_segments(l).any(|(a, b)| segment_distance(p, a, b) <= r)
    })
}

/// Whether `mm` lies in a filled area of `o`: inside a filled path by its
/// fill rule (a hole of an even-odd sheet is not filled).
fn in_fill(o: &ObjView, mm: kurbo::Point) -> bool {
    let p = mm - o.transform.center_mm.to_vec2();
    let mut paths: std::collections::BTreeMap<usize, (FillRule, i32)> = Default::default();
    for l in &o.shape.lines {
        let Some(rule) = l.fill else { continue };
        let pts = &l.points;
        if pts.len() < 3 {
            continue;
        }
        // The winding number of the ring (a filled open line closes).
        let mut wind: i32 = 0;
        for i in 0..pts.len() {
            let (a, b) = (pts[i], pts[(i + 1) % pts.len()]);
            let side = (b - a).cross(p - a);
            if a.y <= p.y {
                if b.y > p.y && side > 0.0 {
                    wind += 1;
                }
            } else if b.y <= p.y && side < 0.0 {
                wind -= 1;
            }
        }
        let e = paths.entry(l.path).or_insert((rule, 0));
        e.1 += match rule {
            FillRule::NonZero => wind,
            FillRule::EvenOdd => wind.abs() % 2,
        };
    }
    paths.values().any(|(rule, w)| match rule {
        FillRule::NonZero => *w != 0,
        FillRule::EvenOdd => w % 2 != 0,
    })
}

/// Whether a click at `mm` hits `o`, as vector apps do: on its painted
/// area (a fill) or within `reach` mm of its line, not anywhere in its box,
/// so the open middle of a frame is empty mat. An object with no lines
/// yet (a picture not traced, a shape still being built) is hit in its box.
fn hits(o: &ObjView, mm: kurbo::Point, reach: f64) -> bool {
    // A bridge: anywhere on its band, and [`BRIDGE_PICK`] past its edge.
    if let Some(b) = &o.bridge {
        let r = b.width_mm / 2.0 + reach * f64::from(BRIDGE_PICK / LINE_PICK);
        let points = o.bridge_points();
        return points
            .windows(2)
            .any(|w| segment_distance(mm, w[0], w[1]) <= r);
    }
    let Some(b) = o.bounds() else { return false };
    // The box may leave out the outer half of a thick stroke.
    let stroke = o
        .shape
        .lines
        .iter()
        .map(|l| l.stroke_mm / 2.0)
        .fold(0.0, f64::max);
    if !b.inflate(reach + stroke, reach + stroke).contains(mm) {
        return false;
    }
    o.shape.lines.is_empty() || near_outline(o, mm, reach) || in_fill(o, mm)
}

/// The distance from `p` to the segment `a`-`b`.
fn segment_distance(p: kurbo::Point, a: kurbo::Point, b: kurbo::Point) -> f64 {
    let d = b - a;
    let len2 = d.hypot2();
    let t = if len2 <= 1e-12 {
        0.0
    } else {
        ((p - a).dot(d) / len2).clamp(0.0, 1.0)
    };
    (p - (a + d * t)).hypot()
}

/// The topmost visible object under `at`: on its line or its fill (see
/// [`hits`]). Only when no object is hit that way, a selected object is
/// hit anywhere in its own box (3 points of slack), so the selection stays
/// easy to grab, while smaller objects inside a selected frame stay
/// clickable (as in Illustrator).
fn object_at(snap: &Snapshot, view: &CanvasView, at: Pos2) -> Option<u64> {
    let mm = view.screen_to_mm(at);
    let reach = f64::from(LINE_PICK / view.px_per_mm);
    let slack = f64::from(3.0 / view.px_per_mm);
    // The active step's objects first, then those of the other shown
    // steps (a click there makes their step active, see
    // `activate_step_of`). With one step that is every shown object.
    let shown = |active: bool| {
        snap.objects
            .iter()
            .rev()
            .filter(move |o| o.shown() && snap.in_active_step(o) == active)
    };
    let hit = |active: bool| {
        shown(active)
            .find(|o| hits(o, mm, reach))
            .or_else(|| {
                shown(active).find(|o| {
                    snap.selection.contains(&o.id)
                        && o.bounds()
                            .is_some_and(|b| b.inflate(slack, slack).contains(mm))
                })
            })
            .map(|o| o.id)
    };
    hit(true).or_else(|| hit(false))
}

/// The `steps.show` that makes the step of object `id` the active one,
/// when a click picks an object of another step.
fn activate_step_of(snap: &Snapshot, id: u64, actions: &mut Vec<Action>) {
    if let Some(o) = snap.object(id)
        && !snap.in_active_step(o)
    {
        actions.push(Action::run(
            snap.doc_id,
            "steps.show",
            json!({ "id": o.step, "active": true }),
        ));
    }
}

/// True if object `id` is in the active step and every selected object
/// is in its step too: only then may a Shift click add it to the
/// selection.
fn same_step_as_selection(snap: &Snapshot, id: u64) -> bool {
    let Some(o) = snap.object(id) else {
        return false;
    };
    snap.in_active_step(o)
        && snap
            .selection
            .iter()
            .filter_map(|i| snap.object(*i))
            .all(|s| s.step == o.step)
}

/// The last answer of [`under_inside`] and what it read: the hover asks
/// every frame, and finding the nearest line reads every ring.
#[derive(Debug, Clone, Default)]
pub struct UnderMemo(Option<(UnderKey, Option<inside::Under>)>);

#[derive(Debug, Clone, PartialEq)]
struct UnderKey {
    doc_id: u64,
    doc_rev: u64,
    /// Which steps are hidden changes what is under the pointer, without
    /// a new revision.
    step_view: flatcraft_core::document::StepView,
    view: CanvasView,
    at: Pos2,
    /// The shapes view of the object inside (its allocation).
    shapes: usize,
    selection: Vec<u64>,
    entered: Option<(u64, u64)>,
    banner: Option<Rect>,
}

/// What a click at `at` does inside an object: picks the shape or hole of
/// the object inside that `ShapesView::pick_at` finds within the line
/// reach (hidden ones too, drawn faint), else leaves and picks another
/// object hit there, else clears the pick. `None` when not inside, or on
/// the banner.
pub fn under_inside(snap: &Snapshot, st: &mut PrepareState, at: Pos2) -> Option<inside::Under> {
    let v = snap.inside.as_ref().filter(|_| st.inside.is_some())?;
    let key = UnderKey {
        doc_id: snap.doc_id,
        doc_rev: snap.doc_rev,
        step_view: snap.step_view.clone(),
        view: st.view,
        at,
        shapes: std::sync::Arc::as_ptr(&v.view) as usize,
        selection: snap.selection.iter().copied().collect(),
        entered: st.entered,
        banner: st.banner_rect,
    };
    if let Some((k, under)) = &st.under_memo.0
        && *k == key
    {
        return *under;
    }
    let under = if st.banner_rect.is_some_and(|r| r.contains(at)) {
        None
    } else {
        let mm = st.view.screen_to_mm(at);
        let reach = f64::from(LINE_PICK / st.view.px_per_mm);
        Some(if let Some(r) = v.view.pick_at(mm, reach) {
            inside::Under::Shape(r)
        } else if let Some(o) = snap
            .objects
            .iter()
            .rev()
            .filter(|o| o.shown() && o.id != v.id)
            .find(|o| hits(o, mm, reach))
        {
            let (ids, _) = pick(snap, st, o.id, false);
            let unit = match snap.units_of(&ids).as_slice() {
                [unit] => *unit,
                _ => o.id,
            };
            inside::Under::Other { leaf: o.id, unit }
        } else {
            inside::Under::Mat
        })
    };
    st.under_memo.0 = Some((key, under));
    under
}

/// How a dragged object is shown before the drag is sent. A scale also
/// shows the linked copies of the scaled objects that are not dragged:
/// they take the scale and keep their own centre, as `object.scale` does.
/// Linked outlines and their sources move together (see
/// `Snapshot::followers`): the sources of a dragged outline take the drag,
/// and so does an outline all of whose sources move. An outline only some
/// of whose sources move stays put: it is made again at the drop. A move
/// and a turn are exact; a scale is close (the outline keeps its
/// distance, it does not scale).
///
/// A drag of picked shapes inside an object moves no object: see
/// [`inside::shape_drag_preview`].
pub fn drag_preview(drag: Option<&Drag>, snap: &Snapshot, id: u64) -> Option<kurbo::Affine> {
    let moves = |ids: &[u64]| snap.links.follows(ids, id);
    let drag = drag?;
    if inside::drag_shapes(drag).is_some() {
        return None;
    }
    match drag {
        Drag::Move {
            ids,
            start,
            current,
            offset,
            ..
        } if moves(ids) => Some(kurbo::Affine::translate(*current - *start + *offset)),
        d @ Drag::Scale { ids, .. } => {
            let st = drag_stretch(d)?;
            if moves(ids) {
                return Some(st.affine());
            }
            let o = snap.object(id)?;
            let group = o.link_group?;
            let own = Stretch {
                anchor: o.transform.center_mm,
                ..st
            };
            ids.iter()
                .any(|i| snap.object(*i).is_some_and(|m| m.link_group == Some(group)))
                .then(|| own.affine())
        }
        // Linked copies keep their own rotation: only the turned objects.
        d @ Drag::Rotate { ids, .. } if moves(ids) => drag_turn(d),
        Drag::LineEnd { .. } => super::shape_tool::end_affine(snap.object(id)?, Some(drag)),
        _ => None,
    }
}

/// The snapshot's objects as the lasso reads them: the cached shapes the
/// canvas draws and their boxes of what is cut.
struct SnapOutlines<'a> {
    by_id: std::collections::HashMap<u64, &'a ObjView>,
    /// The active step: a box or a lasso takes its objects only.
    active: u32,
}

impl<'a> SnapOutlines<'a> {
    fn of(snap: &'a Snapshot) -> Self {
        Self {
            by_id: snap.objects.iter().map(|o| (o.id, o)).collect(),
            active: snap.active_step.0,
        }
    }
}

impl Outlines for SnapOutlines<'_> {
    fn visible(&self, id: ObjectId) -> bool {
        self.by_id
            .get(&id.0)
            .is_some_and(|o| o.shown() && o.step == self.active)
    }

    fn bounds(&self, id: ObjectId) -> Option<kurbo::Rect> {
        self.by_id.get(&id.0)?.bounds()
    }

    fn with_lines(&self, id: ObjectId, f: &mut lasso::LinesVisitor<'_>) -> bool {
        let Some(o) = self.by_id.get(&id.0) else {
            return false;
        };
        let lines: Vec<(&[kurbo::Point], bool)> = o
            .shape
            .lines
            .iter()
            .map(|l| (l.points.as_slice(), l.closed))
            .collect();
        f(&lines, o.transform.center_mm.to_vec2())
    }
}

/// What the lasso `l` picks on the canvas, the same rule as
/// `selection.set_in_polygon`: inside the group the person is in, its
/// members; elsewhere whole groups. `touch` for the lasso, fully inside
/// for the box.
pub fn lasso_pick(snap: &Snapshot, st: &PrepareState, l: &Lasso, touch: bool) -> lasso::Picked {
    let within = entered(snap, st).map(ObjectId);
    lasso::pick(&snap.tree, &SnapOutlines::of(snap), l, touch, within)
}

/// The selection after a pick of `units`: they replace it, or with
/// `toggle` (Shift) each flips in or out of it.
fn combined(snap: &Snapshot, units: &[Vec<ObjectId>], toggle: bool) -> Vec<u64> {
    let current: Vec<ObjectId> = snap.selection.iter().map(|i| ObjectId(*i)).collect();
    let mode = if toggle {
        lasso::Mode::Toggle
    } else {
        lasso::Mode::Replace
    };
    lasso::combine(&current, units, mode)
        .into_iter()
        .map(|i| i.0)
        .collect()
}

/// A lasso or box smaller than this on screen, in points, is a click.
pub const TINY_LASSO: f32 = 2.0;

/// A lasso point is kept only this far from the last one, in points.
const LASSO_STEP: f32 = 1.5;

/// Draws the canvas into `rect` and handles the pointer.
pub fn show(
    ui: &mut Ui,
    rect: Rect,
    snap: &Snapshot,
    (st, cut, earlier): (
        &mut PrepareState,
        &mut super::cut::CutState,
        &mut super::earlier::EarlierUi,
    ),
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    st.canvas_rect = rect;
    st.rotate_cursor = None;
    st.under = None;
    if st.view_doc != Some(snap.doc_id) {
        st.view_doc = Some(snap.doc_id);
        st.fit_pending = true;
        // A drag belongs to the document it started in, and so does the
        // Text tool.
        st.drag = None;
        super::text_edit::end_tool(st);
        st.handwriting_tool = false;
    }
    if st.fit_pending {
        if let Some(m) = &snap.mat {
            st.view = CanvasView::fit(snap.view_rect(m), fit_rect(rect));
        }
        st.fit_pending = false;
    }
    if let Some(ids) = st.center_on.take()
        && let Some(b) = snap
            .objects
            .iter()
            .filter(|o| ids.contains(&o.id))
            .filter_map(ObjView::bounds)
            .reduce(|a, b| a.union(b))
    {
        st.view = st.view.showing(b, fit_rect(rect));
    }

    let resp = ui.interact(
        rect,
        ui.scope_id().with("flatcraft-canvas"),
        Sense::click_and_drag(),
    );
    // A document switch or another selection (a click in Objects,
    // Select all, an undo) cancels the frame tool; else its suggestion
    // follows the objects.
    if let Some(f) = &st.frame_tool {
        let same: std::collections::BTreeSet<u64> = f.ids.iter().copied().collect();
        if f.doc_id != snap.doc_id || same != snap.selection {
            st.frame_tool = None;
        } else if let Some(next) = auto_group::restart(snap, &f.ids, f.copies) {
            let drag = f.drag;
            st.frame_tool = Some(auto_group::FrameTool { drag, ..next });
        }
    }
    // Another tool that owns the pointer (the frame tool, the keep
    // picker) ends the Text tool: only one waits for the click.
    if st.frame_tool.is_some() || st.keep_pick.is_some() {
        super::text_edit::end_tool(st);
        super::handwriting::tool::leave(st);
        super::bridge_tool::end(st);
        super::shape_tool::end(st);
    }
    // Only a move, a resize and drawing a shape or a frame snap: anything
    // else (a drop, a cancel, a turn, the keep picker) leaves no lines and
    // no targets behind.
    if !canvas_snap::snaps(st.drag.as_ref())
        && !super::shape_tool::drawing(st)
        && auto_group::drawn_frame(st).is_none()
    {
        canvas_snap::forget(st);
    }
    // The Text tool (its button while typing) and the Handwriting tool
    // start afresh: the typing ends first.
    if (st.text_tool || st.handwriting_tool) && st.typing.is_some() {
        super::text_edit::stop(st, snap, actions);
    }
    let framing = st.frame_tool.is_some();
    let typing_tool = st.text_tool;
    let bridging = st.bridge_tool.is_some();
    let shaping = st.shape_tool.is_some();
    let writing_tool = st.handwriting_tool;
    let picking =
        st.keep_pick.is_some() || framing || typing_tool || writing_tool || bridging || shaping;
    if shaping {
        // A shape tool owns the pointer: a drag draws the shape, a click
        // drops one; the view still pans and zooms.
        let (wheels, zoom, hover) = ui.input(|i| {
            (
                wheel_events(&i.raw.events),
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        scroll(&resp, &mut st.view, wheels, zoom, hover);
        let v = st.view;
        super::shape_tool::tool_pointer(ui, &resp, snap, st, &v, actions);
    } else if bridging {
        // The Bridge tool owns the pointer: a drag or clicks draw the
        // bridge; the view still pans and zooms.
        let (wheels, zoom, hover) = ui.input(|i| {
            (
                wheel_events(&i.raw.events),
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        scroll(&resp, &mut st.view, wheels, zoom, hover);
        let v = st.view;
        super::bridge_tool::tool_pointer(ui, &resp, snap, st, &v, actions);
    } else if typing_tool {
        // The Text tool owns the pointer: a click places the text; the
        // view still pans and zooms.
        let (wheels, zoom, hover) = ui.input(|i| {
            (
                wheel_events(&i.raw.events),
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        scroll(&resp, &mut st.view, wheels, zoom, hover);
        super::text_edit::tool_pointer(ui, &resp, snap, st, actions);
    } else if writing_tool {
        // The Handwriting tool owns the pointer: a click sets where the
        // first line starts; the view still pans and zooms.
        let (wheels, zoom, hover) = ui.input(|i| {
            (
                wheel_events(&i.raw.events),
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        scroll(&resp, &mut st.view, wheels, zoom, hover);
        super::handwriting::tool::pointer(ui, &resp, snap, st, actions);
    } else if framing {
        // The frame tool owns the pointer: a drag draws the frame, a
        // click takes the suggestion; the view still pans and zooms.
        let (wheels, zoom, hover) = ui.input(|i| {
            (
                wheel_events(&i.raw.events),
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        scroll(&resp, &mut st.view, wheels, zoom, hover);
        auto_group::tool_pointer(ui, &resp, snap, st, actions);
    } else if picking {
        // The keep picker owns the pointer: a click on a part sets Keep and
        // ends picking, any drag pans, and nothing is selected, moved or
        // offered a menu.
        navigate(ui, &resp, &mut st.view);
        let hover = resp.hover_pos();
        let clicked = resp.clicked_by(egui::PointerButton::Primary);
        let modifiers = ui.input(|i| i.modifiers);
        let job = cut.job();
        let mut picked = None;
        if let Some(pick) = &mut st.keep_pick {
            let none = kurbo::Rect::ZERO;
            let plan = job
                .as_ref()
                .map_or(st.view, |j| plan_in_layout(j, &st.view, none).0);
            picked = pick.pointer(ui.ctx(), job.as_ref(), &plan, hover, modifiers, clicked);
            if pick.hover.is_some() {
                ui.ctx().set_cursor_icon(egui::CursorIcon::PointingHand);
            }
        }
        if let Some(mode) = picked
            && let Some(pick) = st.keep_pick.take()
        {
            actions.extend(pick.set_keep_action(snap, mode));
        }
    } else if super::text_edit::pointer(ui, &resp, snap, st, actions) {
        // A press on the words being typed moves the caret; the view
        // still pans and zooms.
        let (wheels, zoom, hover) = ui.input(|i| {
            (
                wheel_events(&i.raw.events),
                i.zoom_delta(),
                i.pointer.hover_pos(),
            )
        });
        scroll(&resp, &mut st.view, wheels, zoom, hover);
        ui.ctx().set_cursor_icon(egui::CursorIcon::Text);
    } else {
        pointer(ui, &resp, snap, st, actions);
        // What a click under the pointer would do inside an object: the
        // banner says it, the canvas outlines it.
        st.under = match resp.hover_pos() {
            Some(at) if st.drag.is_none() => under_inside(snap, st, at),
            _ => None,
        };
        handle_card(ui, &resp, snap, st);
    }
    if !picking
        && resp.secondary_clicked()
        && let Some(p) = resp.interact_pointer_pos()
    {
        // Inside an object the shape under the pointer is picked first
        // (alone, unless it is picked already), so the menu works on it;
        // another object leaves, as a click does; the empty mat only
        // clears the pick (its menu's Select all picks every shape).
        let mut hit = hit_test_memo(snap, &st.view, &st.hit_memo, p);
        let mut on_shape = false;
        // A handle of the picked shapes keeps them, as a click does.
        let on_handle = matches!(
            hit,
            Hit::Handle(_) | Hit::Rotate(_) | Hit::Point(_) | Hit::End(_)
        );
        match under_inside(snap, st, p).filter(|_| !on_handle) {
            Some(inside::Under::Shape(r)) => {
                if !snap.inside.as_ref().is_some_and(|v| v.picked.contains(&r)) {
                    inside::click_shape(st, snap, r, false);
                }
                on_shape = true;
            }
            Some(inside::Under::Other { leaf, .. }) => {
                inside::leave(st);
                hit = Hit::Object(leaf);
            }
            Some(inside::Under::Mat) => {
                inside::clear_pick(st);
                hit = Hit::Nothing;
            }
            None => {}
        }
        // Paste here pastes at the click.
        let at = st.view.screen_to_mm(p);
        st.context_at_mm = Some([at.x, at.y]);
        // The same hit test as the left click.
        st.context = Some(match hit {
            _ if on_shape => snap.selection.iter().copied().collect(),
            Hit::Nothing if st.inside.is_some() => Vec::new(),
            Hit::Object(id) => {
                let (ids, inside) = pick(snap, st, id, false);
                if !ids.iter().any(|i| snap.selection.contains(i)) {
                    st.entered = inside.map(|g| (snap.doc_id, g));
                }
                activate_step_of(snap, id, actions);
                context_menu::target(snap, Some(ids), actions)
            }
            Hit::Handle(_) | Hit::Rotate(_) | Hit::Point(_) | Hit::End(_) => {
                snap.selection.iter().copied().collect()
            }
            Hit::Nothing => context_menu::target(snap, None, actions),
        });
    }
    if !picking {
        resp.context_menu(|ui| context_menu::show(ui, snap, st, actions));
    }

    let painter = ui.painter_at(rect);
    let view = st.view;
    // Here the roll always goes on below: there is room to drop things.
    let roll = layout_media(snap).roll;
    let (mat_rgb, contrast) = draw_mat(&painter, rect, snap, roll, &view, st.show_grid, t);
    // The finished lines of the handwriting being written stand in for the
    // old writing and its outline.
    let writing = st.handwriting.preview(snap);
    // The keep picker shows what a click under the pointer would keep,
    // whatever the View toggle says.
    if let (Some(pick), Some(job), Some(area)) = (&mut st.keep_pick, cut.job(), snap.area) {
        let (plan, area) = plan_in_layout(&job, &view, area);
        pick.draw(
            ui.ctx(),
            &painter,
            &plan,
            &job,
            area,
            &mut cut.kept,
            mat_rgb,
            t,
        );
    } else if !picking
        // The plan is rebuilt only without a drag or a nudge burst, so the
        // overlay waits for them to end, and it is that of the old writing
        // while handwriting is written. Without a plan the picker's bar
        // says why.
        && st.show_kept_waste
        && super::cut::kept_why(snap).is_none()
        && writing.is_none()
        && st.drag.is_none()
        && st.nudge.is_none()
        && let (Some(job), Some(area)) = (cut.job(), snap.area)
    {
        let (plan, area) = plan_in_layout(&job, &view, area);
        let sheet = on_the_roll(&painter, &view, snap);
        cut.kept
            .draw(ui.ctx(), &sheet, &plan, &job, area, mat_rgb, t);
    } else if !picking
        && st.show_kept_waste
        && super::cut::kept_why(snap).is_none()
        && matches!(cut.plan, Some(Err(_)))
        // The frame tool's prompt and the Text tool's hint take the
        // same corner: only one shows.
        && st.frame_tool.is_none()
        && !st.text_tool
        && !st.handwriting_tool
    {
        draw_note(&painter, rect, super::kept::NO_PLAN, t);
    }
    // Under the design and everything that is picked or snapped to.
    earlier.paint(&painter, &view, mat_rgb, &snap.earlier);
    let mut uncut = st.panel.as_ref().map_or_else(Vec::new, |p| {
        super::offset_preview::greyed(snap, p, &st.offset_preview)
    });
    // The copies a frame resize will remove, faint while it lasts.
    uncut.extend(auto_group::copies_going(snap));
    let layer = ObjectLayer::Prepare(snap.cut.as_deref());
    let mut hidden = writing.as_ref().map_or_else(Vec::new, |w| w.hidden.clone());
    let strengths = Strengths::new(snap, t, layer, &uncut, |id| {
        // An outline left out takes no weld with it, as one that is
        // dragged alone.
        hidden_or_dragged(writing.as_ref(), st.drag.as_ref(), snap, id)
    });
    // The steps' material colours, over the mat and the overlay and under
    // every line. Not while the keep picker shows which part stays: a
    // fill would hide it.
    let sized = match &st.drag {
        Some(Drag::PatternSize { id, .. }) => Some(*id),
        _ => None,
    };
    hidden.extend(sized);
    if st.show_material_colours && st.keep_pick.is_none() {
        let fills = material_fills_of(snap, &strengths, &hidden, &mut st.fills, |id| {
            drag_preview(st.drag.as_ref(), snap, id)
        });
        draw_material_fills(&painter, &view, &fills, &mut st.fills.painted);
    }
    // The Offset card's last preview for this document and selection.
    let offset_rings = st
        .panel
        .as_ref()
        .and_then(|p| super::offset_preview::key(snap, p))
        .and_then(|k| {
            // An older result only while the next one is made: never for
            // values that make none (out of range, or the worker died).
            let busy = st.offset_preview.busy();
            st.offset_preview
                .shown(&k)
                .filter(|(_, exact)| *exact || busy)
                .map(|(o, _)| o.to_vec())
        });
    inside::draw_ghosts(&painter, &view, snap, mat_rgb);
    // Behind the objects: the faint letters of a selected Centre line
    // text and the boxes of missing letters.
    super::text_edit::draw_selected(&painter, snap, st, &view, t);
    let shape_drag = inside::shape_drag_preview(st.drag.as_ref(), snap);
    st.canvas_drawn = draw_objects(
        &painter,
        snap,
        &view,
        t,
        mat_rgb,
        1.0,
        layer,
        &strengths,
        &hidden,
        |id| drag_preview(st.drag.as_ref(), snap, id),
        shape_drag.as_ref(),
    );
    if let Some(w) = &writing {
        super::handwriting::preview::draw(&painter, snap, &view, t, mat_rgb, w, |id| {
            drag_preview(st.drag.as_ref(), snap, id)
        });
    }
    // The Auto bridges card's last plan for this document and selection
    // (an older one only while the next is made).
    let auto_plan = st.panel.as_ref().and_then(|p| {
        let (k, params) = super::bridge_preview::request(snap, p)?;
        Some((st.bridge_preview.shown(&k)?.clone(), params.width_mm))
    });
    let replaced: Vec<u64> = auto_plan
        .as_ref()
        .map_or_else(Vec::new, |(p, _)| p.replaced.iter().map(|i| i.0).collect());
    super::bridge_tool::draw_bridges(
        &painter,
        snap,
        &view,
        st.drag.as_ref(),
        |id| drag_preview(st.drag.as_ref(), snap, id),
        &replaced,
        t,
    );
    if let Some((plan, width_mm)) = &auto_plan {
        super::bridge_tool::draw_auto_preview(&painter, snap, &view, plan, *width_mm, t);
    }
    draw_pattern_numbers(
        &painter,
        snap,
        &view,
        false,
        match &st.drag {
            Some(Drag::PatternSize { id, .. }) => Some(*id),
            _ => None,
        },
        |id| drag_preview(st.drag.as_ref(), snap, id),
    );
    if let Some(d @ Drag::PatternSize { id, .. }) = &st.drag {
        draw_pattern_drag(&painter, snap, &view, mat_rgb, t, *id, d);
    }
    inside::draw(
        &painter,
        &view,
        snap,
        st.under,
        shape_drag.as_ref(),
        mat_rgb,
        t,
    );
    let mut did_not_fit = Vec::new();
    if let Some(p) = st.panel.as_ref() {
        // By shape, once it is worked out and still holds. Until then, and when
        // it is not better, by boxes.
        let by_shape = super::arrange::shape_ask(&mut st.auto_plan, snap, p)
            .and_then(|ask| st.shape_preview.shown_for(&ask))
            .filter(|shown| shown.saved().is_some());
        // Packed once per change, for the ghosts, the fixed objects and
        // the ones that do not fit alike.
        let preview = st.auto_plan.preview(snap, p);
        if let Some(shown) = by_shape {
            // Pieces go into the bays of what stays: its box says nothing here.
            did_not_fit = shown.did_not_fit();
        } else if let Some((plan, _)) = preview {
            draw_fixed(
                &painter,
                snap,
                &view,
                contrast,
                &plan.fixed,
                p.spacing_mm(snap),
            );
            did_not_fit.clone_from(&plan.did_not_fit);
        }
        let ghosts = match by_shape {
            Some(shown) => shown.ghosts().to_vec(),
            None => super::arrange::ghosts_with(snap, p, preview),
        };
        draw_ghosts(&painter, snap, &view, mat_rgb, &ghosts);
    }
    if let Some(rings) = &offset_rings {
        draw_outline_ghosts(&painter, &view, rings, t.accent_layout);
    }
    // A frame resize: the members where the new frame puts them.
    draw_ghosts(
        &painter,
        snap,
        &view,
        mat_rgb,
        &auto_group::preview_ghosts(snap),
    );
    canvas_snap::draw(&painter, &view, snap, st, mat_rgb, contrast);
    draw_area(&painter, snap, snap.area, &view, t, contrast);
    // The frames of the Auto-arrange groups the selection or the pointer
    // is on.
    let hover = resp.hover_pos().filter(|_| !framing).map(|p| {
        let leaf = match hit_test_memo(snap, &view, &st.hit_memo, p) {
            Hit::Object(id) => Some(id),
            _ => None,
        };
        (leaf, view.screen_to_mm(p))
    });
    auto_group::draw_frames(
        &painter,
        snap,
        &view,
        &auto_group::shown_frames(snap, hover),
        st.drag.as_ref().and_then(auto_group::live_frame),
        t,
    );
    auto_group::draw_drop_target(&painter, snap, &view, st.drag.as_ref(), t);
    st.related_outlined = draw_related(
        &painter,
        snap,
        &view,
        rgb(selection_colour(mat_rgb)),
        &hidden,
    );
    // The handles of the selection would look draggable while picking.
    if !picking && let Some(r) = draw_selection(&painter, snap, st, rgb(selection_colour(mat_rgb)))
    {
        link_badge(ui, r, snap, contrast);
    }
    // Over the selection box, which would hide the outline otherwise.
    draw_did_not_fit(&painter, snap, &view, t.danger, &did_not_fit);
    auto_group::draw_overflow(&painter, snap, &view, t.warn);
    // The boxes are those of before a drag.
    if st.drag.is_none() {
        super::earlier::mark_too_near(&painter, snap, &view, t.warn, |_| None);
    }
    if let Some(tool) = &st.frame_tool {
        auto_group::draw_tool(&painter, rect, &view, tool, t);
    } else if st.text_tool {
        super::text_edit::draw_hint(&painter, rect, t);
    } else if st.handwriting_tool {
        super::handwriting::tool::draw_hint(&painter, rect, t);
    } else if st.bridge_tool.is_some() {
        let hover = super::bridge_tool::pointer_mm(ui, snap, st, &view);
        if let Some(d) = &st.bridge_tool {
            let waste = st.bridge_preview.waste(snap.doc_id, snap.doc_rev);
            super::bridge_tool::draw(&painter, snap, &view, d, hover, waste.as_deref(), t);
            super::bridge_tool::draw_hint(&painter, rect, d, t);
        }
    } else if st.shape_tool.is_some() {
        let end = super::shape_tool::pointer_end(ui, snap, st, &view);
        let mods = ui.input(|i| i.modifiers);
        if let Some(d) = &st.shape_tool {
            if let Some(end) = end {
                super::shape_tool::draw(
                    &painter, snap, st, &view, d, end, mods, mat_rgb, contrast, t,
                );
            }
            super::shape_tool::draw_hint(&painter, rect, d.kind, t);
        }
    } else if snap.inside.is_none()
        && let Some(text) = super::earlier::lies_elsewhere(snap)
    {
        draw_note(&painter, rect, text, t);
    }
    // The first line of a new handwriting takes the place of its marker.
    if writing.is_none() || !st.handwriting.writes_new(snap.doc_id) {
        super::handwriting::tool::draw_marker(&painter, snap, st, &view, t, mat_rgb);
    } else {
        st.handwriting.marker = None;
    }
    // The words being typed: caret, selection and composition, over the
    // objects.
    super::text_edit::show(ui, st, snap, &view, t, actions);
    // The live copy count of an Auto-copy frame, next to the pointer.
    if let Some(text) = &snap.copy_badge
        && let Some(p) = ui.input(|i| i.pointer.hover_pos())
    {
        // Inside the canvas, off the rulers.
        let room = Rect::from_min_max(rect.min + vec2(RULER, RULER), rect.max);
        auto_group::draw_copy_badge(&painter, p, room, text, t);
    }
    // Inside an object a drag on the empty mat picks nothing: no frame.
    match st.drag.as_ref().filter(|_| st.inside.is_none()) {
        Some(Drag::Frame {
            start,
            current,
            lasso: None,
            ..
        }) => {
            let r = view.rect_to_screen(kurbo::Rect::from_points(*start, *current));
            let pick = rgb(selection_colour(mat_rgb));
            painter.rect_filled(r, 0.0, pick.gamma_multiply(0.12));
            painter.rect_stroke(r, 0.0, Stroke::new(1.0, pick), egui::StrokeKind::Middle);
        }
        // The lasso's path as a dashed line that closes back to its start.
        Some(Drag::Frame {
            current,
            lasso: Some(points),
            ..
        }) => {
            let pick = rgb(selection_colour(mat_rgb));
            let mut path: Vec<Pos2> = points.iter().map(|p| view.mm_to_screen(*p)).collect();
            path.push(view.mm_to_screen(*current));
            path.push(path[0]);
            painter.extend(egui::Shape::dashed_line(
                &path,
                Stroke::new(1.5, pick),
                6.0,
                4.0,
            ));
        }
        _ => {}
    }
    if st.show_rulers {
        draw_rulers(&painter, rect, &view, snap.unreached().as_ref(), t);
    }
    if let Some(at) = st.rotate_cursor {
        rotate_cursor(ui, at, t);
    }
}

/// The room between the text of a note on the canvas and its edge.
const NOTE_PAD: Vec2 = vec2(metrics::SPACE_8, metrics::SPACE_4);

/// The text of a note on the canvas `rect`, wrapped where the canvas ends.
pub fn note_galley(
    painter: &egui::Painter,
    rect: Rect,
    text: &str,
    t: &Tokens,
) -> std::sync::Arc<egui::Galley> {
    let room = rect.width() - RULER - 2.0 * (metrics::SPACE_8 + NOTE_PAD.x);
    painter.layout(
        text.to_owned(),
        super::fonts::medium(metrics::TEXT_SECONDARY),
        t.text,
        room.max(0.0),
    )
}

/// The size a note with `galley` takes on the canvas.
pub fn note_size(galley: &egui::Galley) -> Vec2 {
    galley.size() + 2.0 * NOTE_PAD
}

/// A note with its top left corner at `at`. It has a ground of its own:
/// the mat keeps its colour in both themes, so the text of the dark theme
/// cannot be read on it.
pub fn note_at(
    painter: &egui::Painter,
    at: Pos2,
    galley: std::sync::Arc<egui::Galley>,
    t: &Tokens,
) {
    painter.rect(
        Rect::from_min_size(at, note_size(&galley)),
        t.radius,
        t.surface,
        Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    painter.galley(at + NOTE_PAD, galley, t.text);
}

/// What a tool or a view has to say, at the top left of the canvas `rect`.
/// Every hint on a canvas is drawn with it.
pub fn draw_note(painter: &egui::Painter, rect: Rect, text: &str, t: &Tokens) {
    let galley = note_galley(painter, rect, text, t);
    let at = rect.left_top() + Vec2::splat(RULER + metrics::SPACE_8);
    note_at(painter, at, galley, t);
}

/// egui has no rotate cursor: it hides the pointer and paints a turning
/// arrow at `at`, on top of everything.
fn rotate_cursor(ui: &Ui, at: Pos2, t: &Tokens) {
    ui.ctx().set_cursor_icon(egui::CursorIcon::None);
    let painter = ui.ctx().layer_painter(egui::LayerId::new(
        egui::Order::Tooltip,
        egui::Id::unique("flatcraft-rotate-cursor"),
    ));
    let size = 16.0;
    painter.circle(
        at,
        size * 0.5 + 3.0,
        t.panel.gamma_multiply(0.9),
        Stroke::new(1.0, t.border),
    );
    let tex = super::icons::texture_colored(ui.ctx(), super::icons::Icon::Rotate, size, t.text);
    painter.image(
        tex.id(),
        Rect::from_center_size(at, Vec2::splat(size)),
        Rect::from_min_max(pos2(0.0, 0.0), pos2(1.0, 1.0)),
        Color32::WHITE,
    );
}

/// The colour the mat is drawn in (its own, else the Settings default of
/// the theme).
pub fn mat_rgb(snap: &Snapshot) -> [u8; 3] {
    snap.mat_colour
}

/// Fills the canvas, draws the mat (the margin in a darker shade of its
/// colour, the cutting area in the mat colour itself) and the printed grid.
/// `roll` is the snapshot's, going on where this canvas shows it. Returns the
/// mat colour and its contrast colour.
pub(crate) fn draw_mat(
    painter: &egui::Painter,
    rect: Rect,
    snap: &Snapshot,
    roll: Option<RollExtent>,
    view: &CanvasView,
    show_grid: bool,
    t: &Tokens,
) -> ([u8; 3], Color32) {
    let m = MediaDraw {
        roll,
        ..media_of(snap)
    };
    draw_media(painter, rect, view, m, show_grid, t)
}

/// The media of `snap`.
pub(crate) fn media_of(snap: &Snapshot) -> MediaDraw {
    MediaDraw {
        mat_rect: snap
            .mat
            .as_ref()
            .map_or(kurbo::Rect::ZERO, |m| snap.mat_rect(m)),
        area: snap
            .mat
            .as_ref()
            .map(|m| snap.area.unwrap_or_else(|| snap.mat_rect(m))),
        grid: snap
            .mat
            .as_ref()
            .map(|m| (m.grid.width_mm, m.grid.height_mm)),
        unreached: snap.unreached(),
        roll: snap.roll,
        guide: snap.roll_is_guide(),
        mat_rgb: mat_rgb(snap),
    }
}

/// [`media_of`] as Layout draws it: there the roll always goes on below.
fn layout_media(snap: &Snapshot) -> MediaDraw {
    let m = media_of(snap);
    let roll = m.roll.map(|r| RollExtent {
        edge: Edge::Top,
        ..r
    });
    MediaDraw { roll, ..m }
}

/// What [`draw_media`] draws: a mat (its rect, the cutting area and the
/// printed grid) or a roll, in the mat colour. All in mat mm.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) struct MediaDraw {
    /// The physical mat, the grid's 0,0 the origin.
    pub mat_rect: kurbo::Rect,
    /// The cutting area; `None` draws no mat at all (no media known).
    pub area: Option<kurbo::Rect>,
    /// The printed grid's width and height.
    pub grid: Option<(f64, f64)>,
    /// Where the mat or the roll lies in the plotter, when that is known.
    pub unreached: Option<Unreached>,
    /// The roll, when the media is one: drawn instead of the mat.
    pub roll: Option<RollExtent>,
    /// The roll only shows how wide the material is: the design may lie
    /// anywhere, so it has no band to keep free and no end of the cut.
    pub guide: bool,
    pub mat_rgb: [u8; 3],
}

/// Fills the canvas and draws the media `m`: a roll, or a mat with its
/// margin in a darker shade of its colour, its cutting area in the
/// colour itself and the printed grid. Returns the mat colour and its
/// contrast colour. The Layout and Prepare canvases draw their snapshot's
/// mat through [`draw_mat`], the Jobs preview a frozen job's.
pub(crate) fn draw_media(
    painter: &egui::Painter,
    rect: Rect,
    view: &CanvasView,
    m: MediaDraw,
    show_grid: bool,
    t: &Tokens,
) -> ([u8; 3], Color32) {
    painter.rect_filled(rect, 0.0, t.bg);
    let mat_rgb = m.mat_rgb;
    let contrast = rgb(contrast_colour(mat_rgb));
    if let Some(r) = m.roll {
        draw_roll(painter, rect, view, r, &m, contrast);
        draw_strips(painter, rect, view, &m, contrast);
        return (mat_rgb, contrast);
    }
    if let Some(area) = m.area {
        painter.rect_filled(
            view.rect_to_screen(m.mat_rect),
            0.0,
            rgb(margin_colour(mat_rgb)),
        );
        painter.rect_filled(view.rect_to_screen(area), 0.0, rgb(mat_rgb));
        if show_grid && let Some((w, h)) = m.grid {
            draw_grid(painter, view, w, h, contrast);
        }
        draw_strips(painter, rect, view, &m, contrast);
    }
    (mat_rgb, contrast)
}

// ---------------------------------------------------- what the blade misses

/// A strip narrower than this on the screen, about 1 mm, gets no hatch.
const THIN: f32 = metrics::SPACE_4;
/// The least room a strip has on a ruler for the pointer.
const STRIP_PICK: f32 = metrics::SPACE_8;

/// The title of the card over what the blade cannot reach.
pub const UNREACHED_TITLE: &str = "Out of reach";
/// What the card says above and left of the way of the plotter on a mat.
pub const UNREACHED_START: &str = "The plotter cannot get here. It starts further in than the mat.";
/// What it says right of it and below it.
pub const UNREACHED_END: &str = "The plotter does not reach this far.";

/// What the card says on the roll `u`: how much of it can be used.
pub fn unreached_roll(u: &Unreached) -> String {
    let across = u.across().unwrap_or_default();
    format!(
        "The plotter cannot get here. It starts {across}.\nThis counts for a roll that lies at the same mark as a mat."
    )
}

impl MediaDraw {
    /// The used part of the roll `r`: its whole width where it lies in the
    /// plotter, from the origin on when nobody knows that.
    fn roll_sheet(&self, r: &RollExtent) -> kurbo::Rect {
        let (x0, x1) = (self.unreached).map_or((0.0, r.width_mm), |u| (u.body.x0, u.body.x1));
        kurbo::Rect::new(x0, 0.0, x1, r.length_mm)
    }

    /// The strips the blade cannot reach, in mat mm. Those of a roll go on
    /// with it as far as the canvas `rect` shows it.
    fn strips(&self, rect: Rect, view: &CanvasView) -> Vec<kurbo::Rect> {
        let Some(u) = &self.unreached else {
            return Vec::new();
        };
        let mut all = u.strips();
        if let Some(r) = self.roll {
            let (y0, y1) = roll_shown(&r, rect, view);
            for s in &mut all {
                (s.y0, s.y1) = (y0, y1);
            }
        }
        all
    }

    /// The side of the strip under the pointer at `at` on the canvas `rect`,
    /// or of the one beside it on a ruler. A thin strip only has the ruler.
    fn strip_at(&self, rect: Rect, view: &CanvasView, rulers: bool, at: Pos2) -> Option<Lost> {
        let u = self.unreached.as_ref()?;
        let on = |spans: Vec<(Lost, f32, f32)>, at: f32| {
            let near = |(_, from, to): &(Lost, f32, f32)| {
                let half = (to - from).max(STRIP_PICK) / 2.0;
                (at - (from + to) / 2.0).abs() <= half
            };
            spans.into_iter().find(near).map(|(side, ..)| side)
        };
        let inner = Rect::from_min_max(rect.min + Vec2::splat(RULER), rect.max);
        if rulers && !inner.contains(at) {
            let [across, down] = ruler_spans(u, view);
            return if at.x > inner.left() {
                on(across, at.x)
            } else {
                on(down, at.y).filter(|_| at.y > inner.top())
            };
        }
        let there = |s: &Rect| !is_thin(*s) && s.contains(at);
        (self.strips(rect, view).into_iter())
            .map(|s| view.rect_to_screen(s))
            .find(there)?;
        let mm = view.screen_to_mm(at);
        let first = mm.x < u.reached.x0 || mm.y < u.reached.y0;
        Some(if first { Lost::Start } else { Lost::End })
    }

    /// Whether a strip is hatched on the canvas `rect`.
    pub(crate) fn hatched(&self, rect: Rect, view: &CanvasView) -> bool {
        let strips = self.strips(rect, view).into_iter();
        strips.map(|s| view.rect_to_screen(s)).any(|s| !is_thin(s))
    }
}

/// The side of the way of the plotter a strip lies at.
#[derive(Clone, Copy, PartialEq)]
enum Lost {
    /// Above or left of it.
    Start,
    /// Right of it or below it.
    End,
}

/// `painter` for what is kept and what is waste: beside the roll there is no
/// material. Where the roll is only a guide the picture stays whole.
pub(crate) fn on_the_roll(
    painter: &egui::Painter,
    view: &CanvasView,
    snap: &Snapshot,
) -> egui::Painter {
    match snap.unreached() {
        Some(u) if snap.roll.is_some() && !snap.roll_is_guide() => {
            let b = view.rect_to_screen(u.body);
            let clip = painter.clip_rect();
            let across = Rect::from_x_y_ranges(b.x_range(), clip.y_range());
            painter.with_clip_rect(clip.intersect(across))
        }
        _ => painter.clone(),
    }
}

fn is_thin(strip: Rect) -> bool {
    strip.width().min(strip.height()) < THIN
}

/// From where to where the strips of `u` go on the top ruler and on the left
/// one, on the screen.
fn ruler_spans(u: &Unreached, view: &CanvasView) -> [Vec<(Lost, f32, f32)>; 2] {
    let (b, r) = (view.rect_to_screen(u.body), view.rect_to_screen(u.reached));
    let there = |spans: [(Lost, f32, f32); 2]| {
        let some = spans.into_iter().filter(|(_, from, to)| to - from > 0.05);
        some.collect()
    };
    [
        there([
            (Lost::Start, b.left(), r.left()),
            (Lost::End, r.right(), b.right()),
        ]),
        there([
            (Lost::Start, b.top(), r.top()),
            (Lost::End, r.bottom(), b.bottom()),
        ]),
    ]
}

/// The hatch over what the blade cannot reach: thin lines that fall to the
/// right. The waste has lines that rise, and closer ones.
fn draw_strips(
    painter: &egui::Painter,
    rect: Rect,
    view: &CanvasView,
    m: &MediaDraw,
    contrast: Color32,
) {
    let ink = strip_ink(contrast);
    for s in m.strips(rect, view) {
        let s = view.rect_to_screen(s);
        if !is_thin(s) {
            hatch_strip(painter, s, view.mm_to_screen(kurbo::Point::ZERO), ink);
        }
    }
}

/// The colour of the hatch on a mat with the contrast colour `contrast`.
pub(crate) fn strip_ink(contrast: Color32) -> Color32 {
    contrast.gamma_multiply_u8(reach::HATCH_ALPHA)
}

/// Hatches `r` on the screen, with lines counted from `from`.
pub(crate) fn hatch_strip(painter: &egui::Painter, r: Rect, from: Pos2, ink: Color32) {
    let r = r.intersect(painter.clip_rect());
    let r = kurbo::Rect::new(
        r.left().into(),
        r.top().into(),
        r.right().into(),
        r.bottom().into(),
    );
    let from = kurbo::Point::new(from.x.into(), from.y.into());
    let stroke = Stroke::new(metrics::HAIRLINE, ink);
    for line in reach::hatch(r, from, reach::HATCH_PX) {
        painter.line_segment(line.map(|p| pos2(p.x as f32, p.y as f32)), stroke);
    }
}

/// The card of what the blade cannot reach, with the pointer of `resp` on
/// such a strip of `m` or on its place on the rulers. Whether it is there.
pub(crate) fn strip_card(
    resp: &egui::Response,
    rect: Rect,
    view: &CanvasView,
    m: &MediaDraw,
    rulers: bool,
) -> bool {
    let (Some(u), Some(at)) = (&m.unreached, resp.hover_pos()) else {
        return false;
    };
    let Some(side) = m.strip_at(rect, view, rulers, at) else {
        return false;
    };
    let text = match (m.roll, side) {
        (Some(_), _) => unreached_roll(u),
        (None, Lost::Start) => UNREACHED_START.to_string(),
        (None, Lost::End) => UNREACHED_END.to_string(),
    };
    super::groups::card_at_pointer(resp, UNREACHED_TITLE, &text, None, false);
    true
}

// ---------------------------------------------------------------- fills

/// One object's material colour fill (D24): `mesh` covers its closed
/// shapes in the object's own mm, in white; `place` maps it onto the mat.
/// [`draw_material_fills`] colours it `rgb` at `alpha`. The mesh is
/// shared, so a fill kept from frame to frame costs no new triangles.
#[derive(Debug, Clone)]
pub struct MaterialFill {
    pub rgb: [u8; 3],
    pub alpha: f32,
    pub mesh: std::sync::Arc<egui::Mesh>,
    /// The box of `mesh`, in its own mm: a fill outside the canvas is
    /// left out by it, without a look at the mesh.
    pub bounds: kurbo::Rect,
    pub place: kurbo::Affine,
}

/// The box of `mesh` as [`MaterialFill::bounds`] takes it.
pub(crate) fn mesh_bounds(mesh: &egui::Mesh) -> kurbo::Rect {
    let r = mesh.calc_bounds();
    if !r.is_finite() {
        return kurbo::Rect::ZERO;
    }
    kurbo::Rect::new(
        f64::from(r.min.x),
        f64::from(r.min.y),
        f64::from(r.max.x),
        f64::from(r.max.y),
    )
}

/// The fills of a canvas as they were painted last, on screen. A fill
/// whose mesh, colour, place and view did not change is painted from
/// here, so an idle canvas (a hover, a blinking cursor) maps no vertex.
#[derive(Debug, Clone, Default)]
pub struct PaintedFills {
    /// By place in the list of fills; `None` for one outside the canvas.
    kept: Vec<Option<PaintedFill>>,
}

#[derive(Debug, Clone)]
struct PaintedFill {
    /// The fill it was painted from. It holds the mesh, so the mesh's
    /// address is never another one's.
    of: MaterialFill,
    view: CanvasView,
    screen: std::sync::Arc<egui::Mesh>,
}

impl PaintedFill {
    fn fits(&self, f: &MaterialFill, view: &CanvasView) -> bool {
        std::sync::Arc::ptr_eq(&self.of.mesh, &f.mesh)
            && self.of.rgb == f.rgb
            && self.of.alpha == f.alpha
            && self.of.place == f.place
            && self.view == *view
    }
}

/// Draws `fills` in slice order (step order: a later step lies on top,
/// like vinyl layers), each vertex mapped by its `place` and the view
/// and coloured in its `rgb` at its `alpha`. Draw them over the mat and
/// under every line. A fill outside the painter's clip is left out, and
/// `painted` keeps the others for the next frame.
pub(crate) fn draw_material_fills(
    painter: &egui::Painter,
    view: &CanvasView,
    fills: &[MaterialFill],
    painted: &mut PaintedFills,
) {
    painted.kept.resize_with(fills.len(), || None);
    for (f, kept) in fills.iter().zip(&mut painted.kept) {
        let on_screen = view.rect_to_screen(f.place.transform_rect_bbox(f.bounds));
        if f.mesh.vertices.is_empty() || !painter.clip_rect().intersects(on_screen) {
            *kept = None;
            continue;
        }
        let screen = match kept {
            Some(k) if k.fits(f, view) => std::sync::Arc::clone(&k.screen),
            _ => {
                let colour = rgb(f.rgb).gamma_multiply(f.alpha);
                let mut mesh = (*f.mesh).clone();
                for v in &mut mesh.vertices {
                    let mm = f.place * kurbo::Point::new(f64::from(v.pos.x), f64::from(v.pos.y));
                    v.pos = view.mm_to_screen(mm);
                    v.color = colour;
                }
                let screen = std::sync::Arc::new(mesh);
                *kept = Some(PaintedFill {
                    of: f.clone(),
                    view: *view,
                    screen: std::sync::Arc::clone(&screen),
                });
                screen
            }
        };
        painter.add(egui::Shape::Mesh(screen));
    }
}

/// The material colour meshes of a canvas: one per object, in the
/// object's own mm, kept while its shape stays the same one and is cut the
/// same way ([`super::covered`]). A move, the
/// mirror, the active step, "All steps" and a hidden step change no
/// shape, so they build no mesh. Not kept by the document's revision: a
/// big shape lands from its worker without a new one.
#[derive(Debug, Clone, Default)]
pub struct FillMeshes {
    /// The document and revision whose gone objects were dropped last.
    rev: Option<(u64, u64)>,
    by_object: std::collections::HashMap<u64, ObjectMesh>,
    built: usize,
    /// The fills as painted last.
    pub(crate) painted: PaintedFills,
}

#[derive(Debug, Clone)]
struct ObjectMesh {
    /// The shape it fills, held so its address is never another's.
    shape: std::sync::Arc<super::prepare::Shape>,
    mode: flatcraft_core::document::CutMode,
    styles: Option<std::sync::Arc<RingStyles>>,
    mesh: std::sync::Arc<egui::Mesh>,
    bounds: kurbo::Rect,
}

impl ObjectMesh {
    fn fits(&self, o: &ObjView) -> bool {
        let same = |a: &std::sync::Arc<RingStyles>, b| std::sync::Arc::ptr_eq(a, b) || a == b;
        std::sync::Arc::ptr_eq(&self.shape, &o.shape)
            && self.mode == o.cut.mode
            && match (&self.styles, &o.line_styles) {
                (Some(a), Some(b)) => same(a, b),
                (a, b) => a.is_none() && b.is_none(),
            }
    }
}

impl FillMeshes {
    /// How many meshes were built so far.
    pub fn built(&self) -> usize {
        self.built
    }

    fn of(&mut self, o: &ObjView) -> &ObjectMesh {
        if !self.by_object.get(&o.id).is_some_and(|m| m.fits(o)) {
            let cut = CutAs::of(o.cut.mode, o.line_styles.as_deref());
            let mesh = colour_mesh(&o.shape.lines, &cut, &mut FillBudget::unlimited());
            let mesh = mesh.unwrap_or_default();
            self.built += 1;
            self.by_object.insert(
                o.id,
                ObjectMesh {
                    shape: std::sync::Arc::clone(&o.shape),
                    mode: o.cut.mode,
                    styles: o.line_styles.clone(),
                    bounds: mesh_bounds(&mesh),
                    mesh: std::sync::Arc::new(mesh),
                },
            );
        }
        &self.by_object[&o.id]
    }
}

/// The material colour fills of the design: every visible object that is
/// cut, in a step with a material colour, one fill each. In step order
/// whichever step is active, so a later step lies on top like the
/// finished piece; in document order within a step. `extra` places them
/// like [`draw_objects`] does, and each is as strong as its lines there
/// ([`Strengths`]). In Layout a hidden step is left out; Prepare fills
/// every step. `hidden` are left out, as there.
pub(crate) fn material_fills_of(
    snap: &Snapshot,
    strengths: &Strengths<'_>,
    hidden: &[u64],
    meshes: &mut FillMeshes,
    extra: impl Fn(u64) -> Option<kurbo::Affine>,
) -> Vec<MaterialFill> {
    let rev = Some((snap.doc_id, snap.doc_rev));
    if meshes.rev != rev {
        meshes.rev = rev;
        let ids: std::collections::HashSet<u64> = snap.objects.iter().map(|o| o.id).collect();
        meshes.by_object.retain(|id, _| ids.contains(id));
    }
    let mut out = Vec::new();
    for step in &snap.steps {
        let Some(rgb) = snap.step_material_colour(step.id) else {
            continue;
        };
        for o in snap
            .objects
            .iter()
            .filter(|o| o.step == step.id && o.is_cut() && !o.is_bridge())
            .filter(|o| !hidden.contains(&o.id) && !(strengths.layout && o.step_hidden))
        {
            let m = meshes.of(o);
            if m.mesh.vertices.is_empty() {
                continue;
            }
            let base = kurbo::Affine::translate(o.transform.center_mm.to_vec2());
            out.push(MaterialFill {
                rgb,
                alpha: strengths.of(o).alpha,
                mesh: std::sync::Arc::clone(&m.mesh),
                bounds: m.bounds,
                place: extra(o.id).map_or(base, |p| p * base),
            });
        }
    }
    out
}

/// How much work fills may still be. A design's own shapes have no limit;
/// those of a job read back from disk do: somebody can edit the file so
/// that its fill never ends or takes all memory.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) struct FillBudget {
    /// Points of the flattened shapes.
    pub points: u64,
    /// Edges looked at, over all slabs.
    pub looks: u64,
    /// Trapezoids made.
    pub quads: u64,
}

impl FillBudget {
    pub fn unlimited() -> Self {
        Self {
            points: u64::MAX,
            looks: u64::MAX,
            quads: u64::MAX,
        }
    }

    /// Takes `n` from `left`; `None` when there is not that much.
    pub fn take(left: &mut u64, n: usize) -> Option<()> {
        *left = left.checked_sub(n as u64)?;
        Some(())
    }
}

/// One mesh, in white, of what a material colour covers of an object: its
/// closed `lines`, in mm, without its holes ([`covered::areas`]). `None` when
/// `budget` is used up.
pub(crate) fn colour_mesh(
    lines: &[super::prepare::Line],
    cut: &CutAs,
    budget: &mut FillBudget,
) -> Option<egui::Mesh> {
    let mut mesh = egui::Mesh::default();
    for area in covered::areas(lines, cut, budget)? {
        let shapes: Vec<_> = std::iter::once(&area.shape).chain(&area.holes).collect();
        mesh.append(area_mesh(&shapes, budget)?);
    }
    Some(mesh)
}

/// The mesh, in white, of one shape in mm. `None` when `budget` is used up.
pub(crate) fn mm_fill_mesh(
    shape: &covered::Filled<'_>,
    budget: &mut FillBudget,
) -> Option<egui::Mesh> {
    area_mesh(&[shape], budget)
}

fn area_mesh(shapes: &[&covered::Filled<'_>], budget: &mut FillBudget) -> Option<egui::Mesh> {
    let shapes: Vec<(FillRule, Vec<Vec<Pos2>>)> = shapes
        .iter()
        .map(|(rule, rings)| {
            let point = |p: &kurbo::Point| pos2(p.x as f32, p.y as f32);
            let rings = rings.iter().map(|r| r.iter().map(point).collect());
            (*rule, rings.collect())
        })
        .collect();
    let shapes: Vec<_> = shapes.iter().map(|(rule, r)| (*rule, &r[..])).collect();
    fill_mesh_within(&shapes, Color32::WHITE, budget)
}

/// A mesh that fills `rings` by `rule`: the area cut in horizontal slabs
/// at every corner's height, each slab in trapezoids between the edges
/// where the inside starts and ends. egui fills only convex polygons,
/// and a shape can bend around a letter. The slabs are swept top down
/// with the edges sorted by their top: only the edges that span a slab
/// are looked at. A trapezoid goes on through the slabs below while its
/// two edges stay the same, so a corner elsewhere does not split it and
/// a big trace gives about as many trapezoids as it has points. A slab in
/// which two edges cross is cut there, so a path that crosses itself is
/// filled up to the crossing.
pub(crate) fn fill_mesh(
    rings: &[Vec<Pos2>],
    rule: flatcraft_core::geometry::FillRule,
    colour: Color32,
) -> egui::Mesh {
    fill_mesh_within(&[(rule, rings)], colour, &mut FillBudget::unlimited()).unwrap_or_default()
}

/// [`fill_mesh`] of the first of `shapes`, each filled by its own rule and
/// turned around where one of the others lies ([`covered::Area`]), within
/// `budget`; `None` when that is used up.
fn fill_mesh_within(
    shapes: &[(FillRule, &[Vec<Pos2>])],
    colour: Color32,
    budget: &mut FillBudget,
) -> Option<egui::Mesh> {
    // Each edge top down, with its direction and its shape.
    let mut edges: Vec<(Pos2, Pos2, i32, usize)> = Vec::new();
    let rings = || {
        let all = shapes.iter().enumerate();
        all.flat_map(|(n, (_, rings))| rings.iter().map(move |r| (n, r)))
    };
    for (n, r) in rings() {
        for (i, a) in r.iter().enumerate() {
            let b = r[(i + 1) % r.len()];
            if a.y < b.y {
                edges.push((*a, b, 1, n));
            } else if a.y > b.y {
                edges.push((b, *a, -1, n));
            }
        }
    }
    edges.sort_by(|a, b| a.0.y.total_cmp(&b.0.y));
    let mut ys: Vec<f32> = rings().flat_map(|(_, r)| r).map(|p| p.y).collect();
    ys.sort_by(f32::total_cmp);
    ys.dedup();
    let inside = |n: usize, w: i32| match shapes[n].0 {
        FillRule::NonZero => w != 0,
        FillRule::EvenOdd => w % 2 != 0,
    };
    let x_at =
        |(a, b, ..): &(Pos2, Pos2, i32, usize), y: f32| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
    let mut mesh = egui::Mesh::default();
    let mut next = 0;
    let mut active: Vec<usize> = Vec::new();
    let mut cross: Vec<(f32, usize)> = Vec::new();
    // The trapezoids still growing, left to right: their left and right
    // edge and their top. `spans` are the ones of the slab at hand.
    let mut open: Vec<(usize, usize, f32)> = Vec::new();
    let mut spans: Vec<(usize, usize, f32)> = Vec::new();
    let mut winding = vec![0; shapes.len()];
    let mut quads = budget.quads;
    let mut close = |(s, e, y0): (usize, usize, f32), y1: f32| {
        FillBudget::take(&mut quads, 1)?;
        let (s, e) = (&edges[s], &edges[e]);
        let base = mesh.vertices.len() as u32;
        for p in [
            Pos2::new(x_at(s, y0), y0),
            Pos2::new(x_at(e, y0), y0),
            Pos2::new(x_at(e, y1), y1),
            Pos2::new(x_at(s, y1), y1),
        ] {
            mesh.colored_vertex(p, colour);
        }
        mesh.add_triangle(base, base + 1, base + 2);
        mesh.add_triangle(base, base + 2, base + 3);
        Some(())
    };
    // Two edges cross in a slab when they swap sides by more than this;
    // closer to an end of the slab a crossing does not show.
    const APART: f32 = 1e-3;
    let crossing = |a: usize, b: usize, y0: f32, y1: f32| -> Option<f32> {
        let gap = |y| x_at(&edges[b], y) - x_at(&edges[a], y);
        let (top, bottom) = (gap(y0), gap(y1));
        if top >= -APART && bottom >= -APART {
            return None;
        }
        let y = y0 + (y1 - y0) * top / (top - bottom);
        (y > y0 + APART && y < y1 - APART).then_some(y)
    };
    // The slabs still to sweep, the next one last.
    let mut slabs: Vec<(f32, f32)> = ys.windows(2).rev().map(|y| (y[0], y[1])).collect();
    while let Some((y0, y1)) = slabs.pop() {
        let mid = (y0 + y1) / 2.0;
        while next < edges.len() && edges[next].0.y <= mid {
            active.push(next);
            next += 1;
        }
        FillBudget::take(&mut budget.looks, active.len() + 1)?;
        active.retain(|&i| mid < edges[i].1.y);
        cross.clear();
        cross.extend(active.iter().map(|&i| (x_at(&edges[i], mid), i)));
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        // Kept left to right, so the next slab is nearly sorted already.
        active.clear();
        active.extend(cross.iter().map(|&(_, i)| i));
        let first = active
            .windows(2)
            .filter_map(|w| crossing(w[0], w[1], y0, y1))
            .min_by(f32::total_cmp);
        if let Some(y) = first {
            slabs.push((y, y1));
            slabs.push((y0, y));
            continue;
        }
        spans.clear();
        // The winding of each shape, and how many of the others lie here.
        winding.fill(0);
        let (mut own, mut over) = (false, 0usize);
        let mut start: Option<usize> = None;
        for &(_, i) in &cross {
            let (.., by, n) = edges[i];
            let before = own != (over > 0);
            let was = inside(n, winding[n]);
            winding[n] += by;
            let is = inside(n, winding[n]);
            match (n, was, is) {
                (0, ..) => own = is,
                (_, false, true) => over += 1,
                (_, true, false) => over -= 1,
                _ => {}
            }
            let now = own != (over > 0);
            if !before && now {
                start = Some(i);
            } else if before
                && !now
                && let Some(s) = start.take()
            {
                spans.push((s, i, y0));
            }
        }
        // Both lists run left to right: a span of the slab above with the
        // same edges goes on, any other ends here.
        let mut above = open.as_slice();
        for span in &mut spans {
            let same = above
                .iter()
                .position(|(s, e, _)| (*s, *e) == (span.0, span.1));
            FillBudget::take(&mut budget.looks, same.unwrap_or(above.len()))?;
            if let Some(n) = same {
                above[..n].iter().try_for_each(|gone| close(*gone, y0))?;
                span.2 = above[n].2;
                above = &above[n + 1..];
            }
        }
        above.iter().try_for_each(|gone| close(*gone, y0))?;
        std::mem::swap(&mut open, &mut spans);
    }
    if let Some(&bottom) = ys.last() {
        for rest in open {
            close(rest, bottom)?;
        }
    }
    budget.quads = quads;
    Some(mesh)
}

/// From where to where the roll `r` is drawn along the feed: its used length
/// and one view more, to show that it goes on.
fn roll_shown(r: &RollExtent, rect: Rect, view: &CanvasView) -> (f64, f64) {
    let view_mm = f64::from(rect.height() / view.px_per_mm.max(f32::EPSILON));
    let more = view_mm.min(r.limit.y0 + r.limit.y1 - r.length_mm).max(0.0);
    match r.edge {
        Edge::Top => (0.0, r.length_mm + more),
        Edge::Bottom => (-more, r.length_mm),
    }
}

/// A roll: no printed grid. The part the design uses in the mat colour
/// (its uncalibrated band around it in the margin colour), a faded strip one
/// view high to show the roll goes on, away from the edge where the cut
/// begins, and a dashed line where the cut ends. As a `guide` it has neither
/// the band nor the line.
fn draw_roll(
    painter: &egui::Painter,
    rect: Rect,
    view: &CanvasView,
    r: RollExtent,
    m: &MediaDraw,
    contrast: Color32,
) {
    let (guide, mat_rgb) = (m.guide, m.mat_rgb);
    let margin = rgb(margin_colour(mat_rgb));
    let sheet = m.roll_sheet(&r);
    if guide {
        painter.rect_filled(view.rect_to_screen(sheet), 0.0, rgb(mat_rgb));
    } else {
        painter.rect_filled(view.rect_to_screen(sheet), 0.0, margin);
        // The area may go on where the material ends.
        let used = r.used.intersect(sheet);
        painter.rect_filled(view.rect_to_screen(used), 0.0, rgb(mat_rgb));
    }
    let (y0, y1) = roll_shown(&r, rect, view);
    if y1 - y0 > r.length_mm {
        let (from, to) = match r.edge {
            Edge::Top => (sheet.y1, y1),
            Edge::Bottom => (y0, 0.0),
        };
        let strip = kurbo::Rect::new(sheet.x0, from, sheet.x1, to);
        painter.rect_filled(view.rect_to_screen(strip), 0.0, margin.gamma_multiply(0.5));
    }
    if guide {
        return;
    }
    let y = match r.edge {
        Edge::Top => r.used.y1,
        Edge::Bottom => r.used.y0,
    };
    let pts = [
        view.mm_to_screen(kurbo::Point::new(sheet.x0, y)),
        view.mm_to_screen(kurbo::Point::new(sheet.x1, y)),
    ];
    painter.extend(egui::Shape::dashed_line(
        &pts,
        Stroke::new(1.0, contrast),
        6.0,
        4.0,
    ));
}

/// The colours under an object, which its lines contrast with.
#[derive(Clone, Copy)]
pub(crate) struct Ground {
    mat_rgb: [u8; 3],
    beside: Option<[u8; 3]>,
}

/// The tints of colours that have to read on two grounds, each worked out
/// once for all objects of a frame.
#[derive(Default)]
pub(crate) struct Tints(std::cell::RefCell<Vec<([[u8; 3]; 3], Color32)>>);

impl Ground {
    /// The ground of `o`, moved by `drag`: the mat. Around a roll that is
    /// only a guide the canvas background when it lies wholly beside it, and
    /// both when it sticks out.
    pub(crate) fn of(
        snap: &Snapshot,
        o: &ObjView,
        drag: Option<kurbo::Affine>,
        t: &Tokens,
        mat_rgb: [u8; 3],
    ) -> Self {
        let on = |mat_rgb, beside| Self { mat_rgb, beside };
        let (Some(roll), Some(b)) = (snap.roll.filter(|_| snap.roll_is_guide()), o.bounds()) else {
            return on(mat_rgb, None);
        };
        let b = drag.map_or(b, |a| a.transform_rect_bbox(b));
        let [red, green, blue, _] = t.bg.to_array();
        let canvas = [red, green, blue];
        let sheet = media_of(snap).roll_sheet(&roll);
        if b.x1 <= sheet.x0 || b.x0 >= sheet.x1 || b.y1 <= 0.0 {
            on(canvas, None)
        } else if b.x0 < sheet.x0 || b.x1 > sheet.x1 || b.y0 < 0.0 {
            on(mat_rgb, Some(canvas))
        } else {
            on(mat_rgb, None)
        }
    }

    /// `c` so that it reads here: a line that leaves the roll reads on both
    /// sides of its edge.
    fn reads(&self, c: [u8; 3], tints: &Tints) -> Color32 {
        let Some(canvas) = self.beside else {
            return rgb(c);
        };
        let key = [c, self.mat_rgb, canvas];
        let mut tints = tints.0.borrow_mut();
        if let Some((_, tint)) = tints.iter().find(|(k, _)| *k == key) {
            return *tint;
        }
        let tint = rgb(reads_on_all(c, &[self.mat_rgb, canvas]));
        tints.push((key, tint));
        tint
    }

    /// The colour of a line of `o`, the one rule for [`draw_objects`] and
    /// for handwriting while it is written: its step's when it is `cut`,
    /// else the line's `own`.
    pub(crate) fn line_colour(
        &self,
        snap: &Snapshot,
        o: &ObjView,
        t: &Tokens,
        tints: &Tints,
        cut: bool,
        own: Option<[u8; 3]>,
    ) -> Color32 {
        let colour = if cut {
            let step = step_rgb(t, snap.step_colour(o.step), self.mat_rgb);
            let [red, green, blue, _] = step.to_array();
            [red, green, blue]
        } else {
            object_colour(own, self.mat_rgb)
        };
        self.reads(colour, tints)
    }
}

/// An open line of an object that is not cut: dashed.
pub(crate) fn uncut_line(pts: &[Pos2], stroke: Stroke) -> Vec<egui::Shape> {
    egui::Shape::dashed_line(pts, stroke, 5.0, 4.0)
}

/// Whether object `id` is not drawn with the others now: a drag moves it,
/// or the lines of `writing` stand in for it.
fn hidden_or_dragged(
    writing: Option<&super::handwriting::Preview>,
    drag: Option<&Drag>,
    snap: &Snapshot,
    id: u64,
) -> bool {
    writing.is_some_and(|w| w.hidden.contains(&id)) || drag_preview(drag, snap, id).is_some()
}

/// Where [`draw_objects`] draws.
#[derive(Debug, Clone, Copy)]
pub(crate) enum ObjectLayer<'a> {
    /// Layout: the objects as they will be cut, in the cut colour, from
    /// the cut geometry shown (see `cutview::Look`); their own shapes while
    /// there is none.
    Prepare(Option<&'a super::cutview::Shown>),
    /// Prepare: the objects as drawn, under the toolpaths; skipped ones are
    /// left out.
    UnderToolpaths,
}

/// Draws the visible objects, each placed by its centre and an optional
/// extra affine (a drag preview). `alpha` fades them (the Prepare workspace
/// draws toolpaths on top). An object that is skipped (not cut) is drawn
/// dimmed with a dashed outline in its own colour (contrast rule), or not
/// at all under the toolpaths. `hidden` are left out (a test pattern being
/// sized: its tests are drawn where they go; handwriting while its new
/// lines are drawn in its place). `strengths` says how strong
/// each is, made for the same `layer`.
/// `shape_drag` moves the lines of the given base rings of the object
/// inside by its affine (a drag of picked shapes, see
/// [`inside::shape_drag_preview`]). Returns what was drawn.
///
/// What is cut is drawn in its step's colour ([`step_rgb`]); the active
/// step is drawn last, on top. On the Layout canvas the other steps are
/// dimmed to `Tokens::other_step_alpha` unless "All steps" is on, and a
/// hidden step is left out; under the toolpaths every step is drawn, since
/// a hidden step is still cut.
#[allow(
    clippy::too_many_arguments,
    reason = "each is one input of the drawing"
)]
pub(crate) fn draw_objects(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    t: &Tokens,
    mat_rgb: [u8; 3],
    alpha: f32,
    layer: ObjectLayer<'_>,
    strengths: &Strengths<'_>,
    hidden: &[u64],
    extra: impl Fn(u64) -> Option<kurbo::Affine>,
    shape_drag: Option<&(Vec<usize>, kurbo::Affine)>,
) -> super::cutview::Drawn {
    use super::cutview::Look;
    let (cut_preview, cut) = match layer {
        ObjectLayer::Prepare(shown) => (false, Some(shown)),
        ObjectLayer::UnderToolpaths => (true, None),
    };
    let as_cut = cut.is_some();
    let cut = cut.flatten();
    let cut_rgb = rgb(cut_colour(mat_rgb));
    let mut drawn = super::cutview::Drawn {
        cut_colour: cut_rgb,
        ..Default::default()
    };
    let tints = Tints::default();
    // A bridge cuts nothing of its own: the Layout canvas draws its band
    // (`bridge_tool::draw_bridges`), the cut view the bridged cuts.
    for o in in_step_order(snap)
        .filter(|o| o.visible && (cut_preview || !o.step_hidden))
        .filter(|o| !hidden.contains(&o.id) && !o.is_bridge())
    {
        if cut_preview && !o.is_cut() {
            continue;
        }
        let drag = extra(o.id);
        let ground = Ground::of(snap, o, drag, t, mat_rgb);
        let cut_rgb = ground.line_colour(snap, o, t, &tints, true, None);
        // The colour of the last line: most lines of an object share one.
        let mut own: Option<(Option<[u8; 3]>, Color32)> = None;
        let strength = strengths.of(o);
        let (look, faint) = (strength.look, strength.faint);
        let alpha = alpha * strength.alpha;
        match look {
            Some(Look::Nothing) => continue,
            Some(Look::Pieces(moved, lines, n, none)) => {
                drawn.pieces += n;
                let place = drag.unwrap_or(kurbo::Affine::IDENTITY) * *moved;
                let stroke = Stroke::new(1.25, cut_rgb.gamma_multiply(alpha));
                for line in lines.iter() {
                    let pts: Vec<Pos2> = line
                        .points
                        .iter()
                        .map(|p| view.mm_to_screen(place * *p))
                        .collect();
                    painter.add(super::lines::line(pts, line.closed, stroke));
                }
                // Its lines not cut: in the step's colour, as faint as
                // the other steps, and dotted, so they read as "not cut
                // here".
                let faint = cut_rgb.gamma_multiply(alpha * t.other_step_alpha);
                for l in none.iter().flat_map(|n| n.iter()) {
                    drawn.uncut += 1;
                    let pts: Vec<Pos2> = l
                        .line
                        .points
                        .iter()
                        .map(|p| view.mm_to_screen(place * *p))
                        .collect();
                    dotted(painter, pts, l.line.closed, faint);
                }
                continue;
            }
            Some(Look::Faint) => drawn.faint += 1,
            _ if faint => drawn.faint += 1,
            Some(Look::Plain) | None => drawn.plain += usize::from(o.is_cut()),
        }
        let base = kurbo::Affine::translate(o.transform.center_mm.to_vec2());
        let place = drag.map_or(base, |p| p * base);
        // The picked shapes being dragged inside this object, and the
        // base ring of each line.
        let shapes = shape_drag
            .filter(|_| snap.inside.as_ref().is_some_and(|v| v.id == o.id))
            .zip(o.shape.ring_map.as_ref());
        // Inside an object, its lines are drawn in their styles as soon as
        // they change: a None line dotted, a fold, tear-off or dashed line
        // as its dashes from the cut geometry once that is built for its
        // style (till then, and while shapes are dragged, as drawn).
        let styles = (as_cut && o.is_cut() && !faint)
            .then_some(())
            .filter(|()| snap.inside.as_ref().is_some_and(|v| v.id == o.id))
            .and(o.line_styles.as_deref());
        let style_of = |line: &super::prepare::Line| {
            let rs = styles?;
            Some(
                rs.per_path
                    .get(line.path)
                    .and_then(|p| p.get(line.ring))
                    .map_or(&rs.object, |(_, style)| style),
            )
        };
        let dashes = cut
            .filter(|_| styles.is_some() && shapes.is_none())
            .and_then(|c| c.dash_lines(o));
        // The rings too short for one dash: not cut, so drawn dotted.
        let short: Vec<usize> = cut
            .filter(|_| styles.is_some())
            .and_then(|c| c.none_lines(o))
            .map(|(_, lines)| {
                lines
                    .iter()
                    .filter(|l| l.short)
                    .filter_map(|l| l.ring)
                    .collect()
            })
            .unwrap_or_default();
        let ring_of = |line: &super::prepare::Line| {
            styles?
                .per_path
                .get(line.path)
                .and_then(|p| p.get(line.ring))
                .map(|(r, _)| *r)
        };
        for line in &o.shape.lines {
            let place = match shapes {
                Some(((rings, a), map))
                    if map
                        .get(line.path)
                        .and_then(|r| r.get(line.ring))
                        .is_some_and(|ring| rings.binary_search(ring).is_ok()) =>
                {
                    *a * place
                }
                _ => place,
            };
            // As cut: what is cut is in the cut colour, the rest keeps
            // its own.
            let colour = if as_cut && o.is_cut() && !faint {
                cut_rgb
            } else {
                match own {
                    Some((of, c)) if of == line.colour => c,
                    _ => {
                        let c = ground.line_colour(snap, o, t, &tints, false, line.colour);
                        own = Some((line.colour, c));
                        c
                    }
                }
            }
            .gamma_multiply(alpha);
            let pts: Vec<Pos2> = line
                .points
                .iter()
                .map(|p| view.mm_to_screen(place * *p))
                .collect();
            let not_cut = match style_of(line) {
                Some(LineStyle::None) => true,
                Some(
                    LineStyle::Fold { .. } | LineStyle::TearOff { .. } | LineStyle::Dashed { .. },
                ) => ring_of(line).is_some_and(|r| short.contains(&r)),
                _ => false,
            };
            if not_cut {
                drawn.uncut += 1;
                let faint = cut_rgb.gamma_multiply(alpha * t.other_step_alpha);
                dotted(painter, pts, line.closed, faint);
                continue;
            }
            if matches!(
                style_of(line),
                Some(LineStyle::Fold { .. } | LineStyle::TearOff { .. } | LineStyle::Dashed { .. })
            ) && dashes.is_some()
            {
                continue;
            }
            let stroke = Stroke::new(1.25, colour);
            if !o.is_cut() || faint {
                let mut pts = pts;
                if line.closed
                    && let Some(first) = pts.first().copied()
                {
                    pts.push(first);
                }
                painter.extend(uncut_line(&pts, stroke));
            } else {
                painter.add(super::lines::line(pts, line.closed, stroke));
            }
        }
        // The dashes of the lines left out above.
        if let Some((moved, lines)) = dashes {
            let place = drag.unwrap_or(kurbo::Affine::IDENTITY) * moved;
            let stroke = Stroke::new(1.25, cut_rgb.gamma_multiply(alpha));
            for line in lines.iter() {
                let pts: Vec<Pos2> = line
                    .points
                    .iter()
                    .map(|p| view.mm_to_screen(place * *p))
                    .collect();
                painter.add(super::lines::line(pts, false, stroke));
            }
        }
    }
    drawn
}

/// Draws the line `pts` (closed back to its start when `closed`) dotted
/// in `colour`: a line that is not cut in its step.
fn dotted(painter: &egui::Painter, mut pts: Vec<Pos2>, closed: bool, colour: Color32) {
    if closed && let Some(first) = pts.first().copied() {
        pts.push(first);
    }
    painter.extend(egui::Shape::dotted_line(
        &pts,
        colour,
        metrics::NONE_DOT_SPACING,
        metrics::NONE_DOT_RADIUS,
    ));
}

/// The colour cut lines of the step colour `colour` are drawn in on the
/// mat `mat_rgb`: colour 0 is the cut colour that reads on the mat
/// (`colour::cut_colour`), as before steps; the others are the theme's
/// `step_colours`.
pub(crate) fn step_rgb(t: &Tokens, colour: u8, mat_rgb: [u8; 3]) -> Color32 {
    match t.step_colours.get(usize::from(colour)) {
        Some(c) if colour != 0 => *c,
        _ => rgb(cut_colour(mat_rgb)),
    }
}

/// How strong each object is drawn on a canvas this frame: the one rule
/// for its lines ([`draw_objects`]) and its material colour
/// ([`material_fills_of`]).
pub(crate) struct Strengths<'a> {
    snap: &'a Snapshot,
    t: &'a Tokens,
    /// Layout: it dims the other steps and shows what is cut. Prepare
    /// draws every step in full under its toolpaths.
    layout: bool,
    looks: Option<std::collections::HashMap<u64, super::cutview::Look>>,
    uncut: &'a [u64],
}

/// The strength of one object ([`Strengths::of`]).
struct Strength<'a> {
    alpha: f32,
    /// Drawn as an object that is not cut, or not worked on now.
    faint: bool,
    /// What is cut of it, where the canvas shows that.
    look: Option<&'a super::cutview::Look>,
}

impl<'a> Strengths<'a> {
    /// `uncut` are drawn faint as they will be (the originals an open
    /// Offset card leaves uncut); `dragged` tells the objects a drag moves
    /// right now.
    pub(crate) fn new(
        snap: &'a Snapshot,
        t: &'a Tokens,
        layer: ObjectLayer<'_>,
        uncut: &'a [u64],
        dragged: impl Fn(u64) -> bool,
    ) -> Self {
        let (layout, looks) = match layer {
            ObjectLayer::Prepare(cut) => (true, cut.map(|c| c.looks(&snap.objects, dragged))),
            ObjectLayer::UnderToolpaths => (false, None),
        };
        Strengths {
            snap,
            t,
            layout,
            looks,
            uncut,
        }
    }

    fn of(&self, o: &ObjView) -> Strength<'_> {
        use super::cutview::Look;
        let snap = self.snap;
        let step = if self.layout {
            step_alpha(snap, self.t, o)
        } else {
            1.0
        };
        let will_be_uncut = self.uncut.contains(&o.id);
        // Inside an object, every other object waits outside, faint, and
        // the object inside shows its own shapes, not what is cut of it
        // (a weld it is part of draws nothing for it).
        let waits = snap.inside.as_ref().is_some_and(|v| v.id != o.id);
        let look = self
            .looks
            .as_ref()
            .and_then(|l| l.get(&o.id))
            .filter(|_| !will_be_uncut && snap.inside.is_none());
        // A greyed original is drawn faint, with or without a cut
        // geometry: its outline is cut instead.
        // The overflow look wins over the greyed one.
        let faint = !o.overflow
            && (matches!(look, Some(Look::Faint)) || o.is_greyed() || will_be_uncut || waits);
        let own = if faint {
            0.35
        } else if o.is_cut() {
            1.0
        } else {
            0.6
        };
        Strength {
            alpha: step * own,
            faint,
            look,
        }
    }
}

/// How strong object `o` is drawn on the Layout canvas: in full in the
/// active step, with one step, or with "All steps" on; else at
/// `Tokens::other_step_alpha`.
pub(crate) fn step_alpha(snap: &Snapshot, t: &Tokens, o: &ObjView) -> f32 {
    if !snap.several_steps() || snap.all_steps_shown || snap.in_active_step(o) {
        1.0
    } else {
        t.other_step_alpha
    }
}

/// The objects in the order the canvas draws them: those of the other
/// steps first, then the active step's on top, each in document order.
/// With one step, document order.
pub(crate) fn in_step_order(snap: &Snapshot) -> impl Iterator<Item = &ObjView> {
    let several = snap.several_steps();
    let others = snap
        .objects
        .iter()
        .filter(move |o| several && !snap.in_active_step(o));
    let active = snap
        .objects
        .iter()
        .filter(move |o| !several || snap.in_active_step(o));
    others.chain(active)
}

/// The tests of a pattern being sized, each at its place on the live
/// page, in the colour the pattern is drawn in, with their numbers. Their
/// outlines are cached per item; a frame only moves them.
fn draw_pattern_drag(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    mat_rgb: [u8; 3],
    t: &Tokens,
    id: u64,
    d: &Drag,
) {
    let (Some(o), Some((page, layout))) = (snap.object(id), pattern_drag_layout(snap, d)) else {
        return;
    };
    let Some(tp) = &o.test_pattern else { return };
    let colour = if o.is_cut() {
        step_rgb(t, snap.step_colour(o.step), mat_rgb)
    } else {
        rgb(object_colour(None, mat_rgb)).gamma_multiply(0.6)
    };
    let stroke = Stroke::new(1.25, colour);
    let labelled = flatcraft_engine::patterns::labelled(&tp.tests);
    for place in &layout.places {
        let paths = flatcraft_engine::patterns::item_paths(
            place.test,
            place.index,
            &tp.ladder,
            place.turned,
            labelled,
        );
        let at = page.origin().to_vec2() + place.origin.to_vec2();
        for line in item_outline(&paths).iter() {
            let pts: Vec<Pos2> = line.iter().map(|p| view.mm_to_screen(*p + at)).collect();
            painter.add(super::lines::line(pts, false, stroke));
        }
    }
    let labels = flatcraft_engine::patterns::number_labels(tp, &layout);
    let at = kurbo::Affine::translate(page.origin().to_vec2());
    let colour = mat_dim(snap.mat_colour).gamma_multiply(number_fade(snap, o));
    paint_numbers(painter, view, colour, &labels, at);
}

/// How much a test pattern's numbers fade, the way [`draw_objects`]
/// fades the pattern itself: faint (0.35) while it waits outside the
/// object being edited or is greyed, dimmed (0.6) while it is not cut
/// (skipped, or left out after Send selected only), else not at all.
/// Bright numbers on a dimmed pattern would read as "this is cut".
pub(crate) fn number_fade(snap: &Snapshot, o: &super::prepare::ObjView) -> f32 {
    let waits = snap.inside.as_ref().is_some_and(|v| v.id != o.id);
    if waits || o.is_greyed() {
        0.35
    } else if o.is_cut() {
        1.0
    } else {
        0.6
    }
}

/// The number of each test of the test patterns shown, next to its test
/// where the pattern keeps room for it (`patterns::number_labels`). The
/// numbers are never cut: they are only painted, in the mat's dim ink
/// ([`mat_dim`], faded with the pattern, [`number_fade`]), about `patterns::NUMBER_MM` high at any zoom (part of the drawing, like
/// the mat), so nothing picks them and no job or simulation holds them.
/// `only_cut` leaves out patterns that are not cut (the Prepare view draws
/// only what is cut). `hidden` is a pattern being sized: its numbers
/// follow its live page in `draw_pattern_drag`. `extra` moves an object
/// being dragged, as in [`draw_objects`].
pub(crate) fn draw_pattern_numbers(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    only_cut: bool,
    hidden: Option<u64>,
    extra: impl Fn(u64) -> Option<kurbo::Affine>,
) {
    for o in snap
        .objects
        .iter()
        .filter(|o| o.shown() && Some(o.id) != hidden && (!only_cut || o.is_cut()))
    {
        let (Some(tp), Some(page)) = (&o.test_pattern, o.page) else {
            continue;
        };
        let labels =
            flatcraft_engine::patterns::number_labels(tp, &flatcraft_engine::patterns::layout(tp));
        let at = extra(o.id).unwrap_or(kurbo::Affine::IDENTITY)
            * kurbo::Affine::translate(page.origin().to_vec2());
        let colour = mat_dim(snap.mat_colour).gamma_multiply(number_fade(snap, o));
        paint_numbers(painter, view, colour, &labels, at);
    }
}

/// The dim ink of what is written on a mat of the colour `mat`: that of the
/// theme the mat would fit in, whatever theme the window has, and black or
/// white on a mat in between, where neither reads.
pub fn mat_dim(mat: [u8; 3]) -> Color32 {
    let contrast = contrast_colour(mat);
    let theme = if contrast[0] < 0x80 {
        Tokens::light()
    } else {
        Tokens::dark()
    };
    let ink = theme.text_dim;
    if flatcraft_core::colour::contrast_ratio([ink.r(), ink.g(), ink.b()], mat) >= 4.5 {
        ink
    } else {
        rgb(contrast)
    }
}

/// Paints `labels` (test number, box in page mm) moved by `at` onto the
/// mat: each number's digits fill its box's height, at its top-left.
/// Below [`metrics::CANVAS_LABEL_MIN`] (zoomed far out) they are left
/// out; above [`metrics::CANVAS_LABEL_MAX`] they stay at that size.
fn paint_numbers(
    painter: &egui::Painter,
    view: &CanvasView,
    colour: Color32,
    labels: &[(u8, kurbo::Rect)],
    at: kurbo::Affine,
) {
    for (number, rect) in labels {
        let top_left = view.mm_to_screen(at * rect.origin());
        let height = rect.height() as f32 * view.px_per_mm;
        // Whole points, so a zoom makes only a few font sizes.
        let size = (height / metrics::PLEX_CAP_HEIGHT)
            .round()
            .min(metrics::CANVAS_LABEL_MAX);
        if size < metrics::CANVAS_LABEL_MIN {
            continue;
        }
        let font = fonts::medium(size);
        let galley = painter.layout_no_wrap(number.to_string(), font, colour);
        // A line's top lies above the digits: lift the text so the
        // digits' top (the baseline less the cap height) sits on the box's.
        let above = galley.rows.first().map_or(0.0, |r| {
            r.row
                .glyphs
                .first()
                .map_or(0.0, |g| r.pos.y + g.pos.y - size * metrics::PLEX_CAP_HEIGHT)
        });
        painter.galley(top_left - vec2(0.0, above), galley, colour);
    }
}

/// The flattened lines of one item's paths (see `patterns::item_paths`,
/// whose `Arc` is cached for the process), cached by that `Arc`.
fn item_outline(
    paths: &std::sync::Arc<Vec<flatcraft_core::geometry::CutPath>>,
) -> std::sync::Arc<Vec<Vec<kurbo::Point>>> {
    type Outlines = std::collections::HashMap<
        usize,
        (
            std::sync::Arc<Vec<flatcraft_core::geometry::CutPath>>,
            std::sync::Arc<Vec<Vec<kurbo::Point>>>,
        ),
    >;
    static CACHE: std::sync::OnceLock<std::sync::Mutex<Outlines>> = std::sync::OnceLock::new();
    let key = std::sync::Arc::as_ptr(paths) as usize;
    let mut cache = CACHE
        .get_or_init(Default::default)
        .lock()
        .unwrap_or_else(|e| e.into_inner());
    // The entry holds the `Arc`, so its address is never reused.
    if let Some((_, lines)) = cache.get(&key) {
        return lines.clone();
    }
    let mut lines: Vec<Vec<kurbo::Point>> = Vec::new();
    for p in paths.iter() {
        let mut start = kurbo::Point::ZERO;
        flatcraft_path::flatten::lines(p.path.iter(), OUTLINE_TOLERANCE_MM, |el| match el {
            kurbo::PathEl::MoveTo(q) => {
                start = q;
                lines.push(vec![q]);
            }
            kurbo::PathEl::LineTo(q) => {
                if let Some(l) = lines.last_mut() {
                    l.push(q);
                }
            }
            kurbo::PathEl::ClosePath => {
                if let Some(l) = lines.last_mut() {
                    l.push(start);
                }
            }
            _ => {}
        });
    }
    let lines = std::sync::Arc::new(lines);
    cache.insert(key, (paths.clone(), lines.clone()));
    lines
}

/// How closely a sized pattern's tests are drawn, in mm.
const OUTLINE_TOLERANCE_MM: f64 = 0.05;

/// The colour of the ghost preview's dashes.
pub fn ghost_colour(mat: [u8; 3]) -> Color32 {
    rgb(selection_colour(mat)).gamma_multiply(0.8)
}

/// The Arrange once box of an object, or of a whole group (its visible
/// members).
fn unit_arrange_box(snap: &Snapshot, id: u64) -> Option<kurbo::Rect> {
    if let Some(o) = snap.object(id) {
        return o.arrange_bounds();
    }
    snap.leaves_of(id)
        .iter()
        .filter_map(|l| snap.object(*l))
        .filter(|o| o.visible)
        .filter_map(ObjView::arrange_bounds)
        .reduce(|a, b| a.union(b))
}

/// Marks the objects an open Arrange once card packs around (see
/// [`super::arrange::fixed`]): their box, and faintly the band of
/// `spacing_mm` around it that the packed objects keep clear of.
pub(crate) fn draw_fixed(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    contrast: Color32,
    fixed: &[u64],
    spacing_mm: f64,
) {
    let stroke = Stroke::new(1.0, contrast.gamma_multiply(0.7));
    for id in fixed {
        let Some(b) = unit_arrange_box(snap, *id) else {
            continue;
        };
        let zone = view.rect_to_screen(b.inflate(spacing_mm, spacing_mm));
        painter.rect_filled(zone, 0.0, contrast.gamma_multiply(0.08));
        painter.rect_stroke(
            view.rect_to_screen(b),
            0.0,
            stroke,
            egui::StrokeKind::Middle,
        );
    }
}

/// Marks the chosen objects an open Arrange once card cannot place (see
/// [`super::arrange::did_not_fit_note`]): a faint red fill and a red
/// outline of their box.
pub(crate) fn draw_did_not_fit(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    danger: Color32,
    ids: &[u64],
) {
    for id in ids {
        if let Some(b) = unit_arrange_box(snap, *id) {
            mark_box(painter, view.rect_to_screen(b), danger);
        }
    }
}

/// Marks the box `r` on screen as a problem in `colour`: a faint fill and an
/// outline.
pub(crate) fn mark_box(painter: &egui::Painter, r: Rect, colour: Color32) {
    painter.rect_filled(r, 0.0, colour.gamma_multiply(0.12));
    painter.rect_stroke(r, 0.0, Stroke::new(2.0, colour), egui::StrokeKind::Outside);
}

/// Draws the would-be outlines of the Offset card: each ring a closed
/// line in `colour`, as wide as the cut lines. Their points are mat mm.
pub(crate) fn draw_outline_ghosts(
    painter: &egui::Painter,
    view: &CanvasView,
    outlines: &[std::sync::Arc<flatcraft_engine::offset::Outline>],
    colour: Color32,
) {
    let stroke = Stroke::new(1.25, colour);
    for ring in outlines.iter().flat_map(|o| o.rings.iter()) {
        let pts: Vec<Pos2> = ring
            .iter()
            .map(|p| view.mm_to_screen(kurbo::Point::new(p[0], p[1])))
            .collect();
        painter.add(super::lines::line(pts, true, stroke));
    }
}

/// Draws the would-be objects of an open tool card faintly: each
/// ghost is an object's shape placed by its affine (see
/// [`super::arrange::ghosts`]). Nothing in the document changes.
pub(crate) fn draw_ghosts(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    mat: [u8; 3],
    ghosts: &[(u64, kurbo::Affine)],
) {
    let stroke = Stroke::new(1.0, ghost_colour(mat));
    for (id, place) in ghosts {
        let Some(o) = snap.object(*id) else {
            continue;
        };
        for line in &o.shape.lines {
            let mut pts: Vec<Pos2> = line
                .points
                .iter()
                .map(|p| view.mm_to_screen(*place * *p))
                .collect();
            if line.closed
                && let Some(first) = pts.first().copied()
            {
                pts.push(first);
            }
            painter.extend(egui::Shape::dashed_line(&pts, stroke, 4.0, 3.0));
        }
        // A picture that is not traced yet has no lines: its image box.
        if o.shape.lines.is_empty()
            && let Some(f) = o.shape.arrange
        {
            let pts: Vec<Pos2> = [
                (f.x0, f.y0),
                (f.x1, f.y0),
                (f.x1, f.y1),
                (f.x0, f.y1),
                (f.x0, f.y0),
            ]
            .into_iter()
            .map(|(x, y)| view.mm_to_screen(*place * kurbo::Point::new(x, y)))
            .collect();
            painter.extend(egui::Shape::dashed_line(&pts, stroke, 4.0, 3.0));
        }
    }
}

/// Shows the band of an uncalibrated mat and outlines the cutting area
/// `area`, the snapshot's, as far as there is a roll under it.
pub(crate) fn draw_area(
    painter: &egui::Painter,
    snap: &Snapshot,
    area: Option<kurbo::Rect>,
    view: &CanvasView,
    t: &Tokens,
    contrast: Color32,
) {
    if let Some(area) = area.filter(|_| !snap.roll_is_guide()) {
        let a = view.rect_to_screen(area);
        let uncalibrated = snap
            .mat
            .as_ref()
            .is_some_and(|m| m.kind == MediaKind::Mat && !m.calibrated);
        // The band shows only as a warning: while something reaches into it.
        if uncalibrated
            && snap.in_inset_band() > 0
            && let Some(m) = &snap.mat
        {
            let grid = view.rect_to_screen(kurbo::Rect::new(
                0.0,
                0.0,
                m.grid.width_mm,
                m.grid.height_mm,
            ));
            let band = t.warn.gamma_multiply(0.22);
            for r in outside(grid, a) {
                painter.rect_filled(r, 0.0, band);
            }
        }
        let a = match snap.unreached().filter(|_| snap.roll.is_some()) {
            Some(u) => {
                let b = view.rect_to_screen(u.body);
                a.intersect(Rect::from_x_y_ranges(b.x_range(), a.y_range()))
            }
            None => a,
        };
        if a.is_positive() {
            painter.rect_stroke(a, 0.0, Stroke::new(1.0, contrast), egui::StrokeKind::Middle);
        }
    }
}

/// The view that draws the plan `job` over the objects of Layout, and the
/// area it is of. A job that starts at the origin of a roll is planned there,
/// and the objects stay where they are.
fn plan_in_layout(
    job: &flatcraft_engine::job::JobResult,
    view: &CanvasView,
    area: kurbo::Rect,
) -> (CanvasView, kurbo::Rect) {
    let Some(start) = job.start else {
        return (*view, area);
    };
    let by = start.by * f64::from(view.px_per_mm);
    let mut there = *view;
    there.offset -= vec2(by.x as f32, by.y as f32);
    (there, start.area)
}

/// The rect the view fits the mat into: the canvas minus rulers and a margin.
pub fn fit_rect(rect: Rect) -> Rect {
    Rect::from_min_max(rect.min + vec2(RULER, RULER), rect.max).shrink(24.0)
}

/// The parts of `outer` that are not inside `inner`.
fn outside(outer: Rect, inner: Rect) -> Vec<Rect> {
    let inner = inner.intersect(outer);
    if !inner.is_positive() {
        return vec![outer];
    }
    [
        Rect::from_min_max(outer.min, pos2(outer.max.x, inner.min.y)),
        Rect::from_min_max(pos2(outer.min.x, inner.max.y), outer.max),
        Rect::from_min_max(
            pos2(outer.min.x, inner.min.y),
            pos2(inner.min.x, inner.max.y),
        ),
        Rect::from_min_max(
            pos2(inner.max.x, inner.min.y),
            pos2(outer.max.x, inner.max.y),
        ),
    ]
    .into_iter()
    .filter(|r| r.is_positive())
    .collect()
}

fn draw_grid(painter: &egui::Painter, view: &CanvasView, w: f64, h: f64, contrast: Color32) {
    if f64::from(view.px_per_mm) * GRID_MM < 4.0 {
        return;
    }
    let minor = Stroke::new(0.5, contrast.gamma_multiply(0.25));
    let major = Stroke::new(0.75, contrast.gamma_multiply(0.45));
    let mut i = 0;
    while f64::from(i) * GRID_MM <= w + 1e-9 {
        let x = f64::from(i) * GRID_MM;
        let s = if i % 5 == 0 { major } else { minor };
        painter.line_segment(
            [
                view.mm_to_screen(kurbo::Point::new(x, 0.0)),
                view.mm_to_screen(kurbo::Point::new(x, h)),
            ],
            s,
        );
        i += 1;
    }
    let mut j = 0;
    while f64::from(j) * GRID_MM <= h + 1e-9 {
        let y = f64::from(j) * GRID_MM;
        let s = if j % 5 == 0 { major } else { minor };
        painter.line_segment(
            [
                view.mm_to_screen(kurbo::Point::new(0.0, y)),
                view.mm_to_screen(kurbo::Point::new(w, y)),
            ],
            s,
        );
        j += 1;
    }
}

/// A link mark just outside the top-right corner of the selection box
/// `r` (screen) when the selection holds linked copies.
fn link_badge(ui: &mut Ui, r: Rect, snap: &Snapshot, contrast: Color32) {
    let Some(n) = snap.linked_reach() else {
        return;
    };
    let size = super::ICON_SIZE * 0.8;
    let at = Rect::from_min_size(
        // Past the rotate zone of the corner, so it never covers it.
        r.right_top() + Vec2::new(ROTATE_REACH + 2.0, -size - ROTATE_REACH - 2.0),
        Vec2::splat(size),
    );
    if !ui.clip_rect().intersects(at) {
        return;
    }
    let tex = super::icons::texture_colored(ui.ctx(), super::icons::Icon::Linked, size, contrast);
    ui.put(
        at,
        egui::Image::from_texture(egui::load::SizedTexture::new(tex.id(), Vec2::splat(size)))
            .alt_text("Linked copies selected"),
    )
    .on_hover_text(format!(
        "{n} linked copies share the source, the cut options, the keep mode and the scale"
    ));
}

/// Draws the selection box and its handles. Returns the box on screen.
fn draw_selection(
    painter: &egui::Painter,
    snap: &Snapshot,
    st: &PrepareState,
    pick: Color32,
) -> Option<Rect> {
    // Inside a group: its box, dashed, around the picked member.
    if let Some(g) = entered(snap, st)
        && let Some(gb) = snap.box_of(&snap.leaves_of(g))
    {
        let r = st.view.rect_to_screen(gb).expand(4.0);
        dashed_rect(painter, r, Stroke::new(1.0, pick.gamma_multiply(0.8)));
    }
    // Inside an object: its box dashed, and the picked shapes' box (where
    // a drag has it) with the handles.
    if snap.inside.is_some() {
        let ids: Vec<u64> = snap.selection.iter().copied().collect();
        let r = st.view.rect_to_screen(snap.box_of(&ids)?);
        dashed_rect(painter, r, Stroke::new(1.0, pick.gamma_multiply(0.8)));
        if inside::picks(snap).is_some()
            && let Some(b) = live_box(snap, st)
        {
            draw_handles(painter, snap, st, b, pick);
        }
        return Some(r);
    }
    let b = live_box(snap, st)?;
    let r = st.view.rect_to_screen(b);
    if selection_look(snap) == SelectionLook::Hidden {
        // Hidden: a dashed box to find it by, nothing to grab.
        let r = hidden_box(r);
        dashed_rect(painter, r, Stroke::new(1.5, pick));
        return Some(r);
    }
    draw_handles(painter, snap, st, b, pick);
    Some(r)
}

/// The projections and sources of the selected objects that are shown
/// and not selected themselves: the projections of a selected source and
/// the source of a selected projection, in document order.
pub fn related(snap: &Snapshot) -> Vec<u64> {
    let sources: std::collections::BTreeSet<u64> = snap
        .selection
        .iter()
        .filter_map(|id| snap.object(*id)?.projection)
        .collect();
    snap.objects
        .iter()
        .filter(|o| o.shown() && !snap.selection.contains(&o.id))
        .filter(|o| {
            sources.contains(&o.id)
                || o.projection
                    .is_some_and(|src| snap.selection.contains(&src))
        })
        .map(|o| o.id)
        .collect()
}

/// Outlines the [`related`] objects of the selection faintly and dashed
/// in the selection colour `pick`, so the person sees what follows what
/// across steps, but for the `hidden` ones. Returns their ids.
fn draw_related(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    pick: Color32,
    hidden: &[u64],
) -> Vec<u64> {
    let mut ids = related(snap);
    ids.retain(|id| !hidden.contains(id));
    let stroke = Stroke::new(1.0, pick.gamma_multiply(0.5));
    for o in ids.iter().filter_map(|id| snap.object(*id)) {
        let place = kurbo::Affine::translate(o.transform.center_mm.to_vec2());
        for line in &o.shape.lines {
            let mut pts: Vec<Pos2> = line
                .points
                .iter()
                .map(|p| view.mm_to_screen(place * *p))
                .collect();
            if line.closed
                && let Some(first) = pts.first().copied()
            {
                pts.push(first);
            }
            painter.extend(egui::Shape::dashed_line(&pts, stroke, 4.0, 4.0));
        }
    }
    ids
}

/// The selection box `b` (mm), solid, with the handles it has.
fn draw_handles(
    painter: &egui::Painter,
    snap: &Snapshot,
    st: &PrepareState,
    b: kurbo::Rect,
    pick: Color32,
) {
    let r = st.view.rect_to_screen(b);
    painter.rect_stroke(
        r,
        0.0,
        Stroke::new(SELECTION_STROKE, pick),
        egui::StrokeKind::Outside,
    );
    // A hidden object inside has no handles for its shapes either.
    if selection_look(snap) != SelectionLook::Handles {
        return;
    }
    let grips = grips(snap);
    // Dimmed handles only say why they do not scale.
    let fill = if grips == Grips::Refused {
        pick.gamma_multiply(0.35)
    } else {
        pick
    };
    for (i, c) in handle_points(b).into_iter().enumerate() {
        if grip_shown(grips, i, r) {
            let h = Rect::from_center_size(st.view.mm_to_screen(c), Vec2::splat(HANDLE * 2.0));
            painter.rect_filled(h, 1.0, fill);
        }
    }
    // A bridge selected on its own: a round handle on every point, where
    // a drag has it.
    if let Some(o) = snap.lone_bridge() {
        let moved = drag_preview(st.drag.as_ref(), snap, o.id);
        for p in super::bridge_tool::points_now(o, st.drag.as_ref()) {
            let p = moved.map_or(p, |a| a * p);
            painter.circle_filled(st.view.mm_to_screen(p), HANDLE, fill);
        }
    }
    // A line selected on its own: a round handle on each end, where a
    // drag has it.
    if let Some(o) = snap.lone_line() {
        let moved = drag_preview(st.drag.as_ref(), snap, o.id);
        for p in super::shape_tool::line_ends(o) {
            let p = moved.map_or(p, |a| a * p);
            painter.circle_filled(st.view.mm_to_screen(p), HANDLE, fill);
        }
    }
}

/// A rectangle drawn dashed, side by side, each side starting with a
/// dash: the box of an entered group and of a hidden selection.
pub(crate) fn dashed_rect(painter: &egui::Painter, r: Rect, stroke: Stroke) {
    let corners = [
        r.left_top(),
        r.right_top(),
        r.right_bottom(),
        r.left_bottom(),
    ];
    for i in 0..4 {
        painter.extend(egui::Shape::dashed_line(
            &[corners[i], corners[(i + 1) % 4]],
            stroke,
            5.0,
            4.0,
        ));
    }
}

/// The dashed box of a hidden selection around its box `r` on screen.
fn hidden_box(r: Rect) -> Rect {
    r.expand(1.0)
}

/// The title of the card over a hidden selection's box.
pub const HIDDEN_TITLE: &str = "Hidden";
/// What the card over a hidden selection's box says.
pub const HIDDEN_CARD: &str = "This selection is hidden, so its box has no handles and a drag does not move it.\nShow it again with the eye on its row in Objects to move or resize it on the mat, or type its position and size in the fields.";

/// Over a handle or the rotate zone (and not dragging): its cursor and
/// its card. Over the box of a hidden selection: why it has no handles.
fn handle_card(ui: &Ui, resp: &egui::Response, snap: &Snapshot, st: &mut PrepareState) {
    // A lasso being drawn, or the Lasso tool ready: the cross aims.
    let lassoing = matches!(st.drag, Some(Drag::Frame { lasso: Some(_), .. }));
    if lassoing {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    if st.drag.is_some() {
        return;
    }
    let Some(at) = resp.hover_pos() else { return };
    // A ruler lies over all else.
    let strips = |on_ruler: bool| {
        let (rect, view) = (st.canvas_rect, &st.view);
        let inner = Rect::from_min_max(rect.min + Vec2::splat(RULER), rect.max);
        (st.show_rulers && !inner.contains(at)) == on_ruler
            && strip_card(resp, rect, view, &layout_media(snap), st.show_rulers)
    };
    if strips(true) {
        return;
    }
    let hit = hit_test_memo(snap, &st.view, &st.hit_memo, at);
    // Inside an object, over a hidden shape: how to bring it back. The
    // handles of the picked shapes come first.
    if let (Some(inside::Under::Shape(r)), Some(v)) = (st.under, &snap.inside)
        && !matches!(hit, Hit::Handle(_) | Hit::Rotate(_))
    {
        if v.view
            .index
            .ring_of(r)
            .is_some_and(|ring| v.view.rings[ring].hidden)
        {
            super::groups::card_at_pointer(resp, HIDDEN_TITLE, inside::HIDDEN_HOVER, None, false);
        }
        return;
    }
    let no_turn = turn_refusal(snap);
    let looks = match (look(hit, ui.input(|i| i.modifiers)), hit) {
        // A group that does not turn shows no rotate cursor.
        (Look::Rotate, Hit::Handle(i)) if no_turn.is_some() => Look::Resize(i),
        (Look::Rotate, _) if no_turn.is_some() => Look::Plain,
        (l, _) => l,
    };
    match looks {
        Look::Resize(_) if grips(snap) == Grips::Refused => {}
        Look::Resize(i) => ui.ctx().set_cursor_icon(handle_cursor(i)),
        Look::Rotate => st.rotate_cursor = Some(at),
        Look::Plain if st.select_tool == SelectTool::Lasso => {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair)
        }
        Look::Plain => {}
    }
    if matches!(hit, Hit::Nothing)
        && selection_look(snap) == SelectionLook::Hidden
        && let Some(b) = selection_box(snap)
        && hidden_box(st.view.rect_to_screen(b)).contains(at)
    {
        super::groups::card_at_pointer(resp, HIDDEN_TITLE, HIDDEN_CARD, None, false);
        return;
    }
    let corner = |i: usize| {
        if i < 4 {
            "Corner handle"
        } else {
            "Side handle"
        }
    };
    let (title, card, why) = match hit {
        // These handles snap like a resize: their cards say how not to.
        Hit::Handle(i) if matches!(grips(snap), Grips::Sides | Grips::Frame) => {
            let (title, card) = if grips(snap) == Grips::Sides {
                ("Side handle", PATTERN_HANDLE_CARD)
            } else {
                let ids: Vec<u64> = snap.selection.iter().copied().collect();
                let card = auto_group::whole_alone(snap, &ids)
                    .map_or(auto_group::FRAME_HANDLE_CARD, |g| {
                        auto_group::group_texts(snap, g).2
                    });
                (corner(i), card)
            };
            let card = super::groups::with_more(card, &SNAPPING_HANDLE_NOTE);
            let above = matches!(i, 0 | 1 | 4);
            super::groups::card_at_pointer(resp, title, &card, None, above);
            return;
        }
        Hit::Handle(i) if grips(snap) == Grips::Refused => (
            corner(i),
            super::tools::Setting::ScaleHandle.card(),
            inside::fixed_why(snap).or_else(|| auto_group::scale_refusal(snap)),
        ),
        Hit::Rotate(_) if no_turn.is_some() => {
            ("Rotate", super::tools::Setting::RotateZone.card(), no_turn)
        }
        Hit::Handle(i) => {
            let ids: Vec<u64> = snap.selection.iter().copied().collect();
            let title = if i < 4 {
                "Corner handle"
            } else {
                "Side handle"
            };
            let card = super::tools::Setting::ScaleHandle.card();
            if auto_group::scales_about_centre(snap, &ids) {
                let card = crate::ui::groups::with_note(
                    card,
                    &format!(" {}", auto_group::COPY_CENTRE_NOTE),
                );
                let above = matches!(i, 0 | 1 | 4);
                super::groups::card_at_pointer(resp, title, &card, aspect_lock(snap, &ids), above);
                return;
            }
            (title, card, aspect_lock(snap, &ids))
        }
        Hit::Rotate(_) => ("Rotate", super::tools::Setting::RotateZone.card(), None),
        Hit::Point(_) => {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            (
                super::bridge_tool::POINT_TITLE,
                super::bridge_tool::POINT_CARD,
                None,
            )
        }
        Hit::End(_) => {
            ui.ctx().set_cursor_icon(egui::CursorIcon::Grab);
            (
                super::shape_tool::END_TITLE,
                super::shape_tool::END_CARD,
                None,
            )
        }
        // An object of which nothing is cut says why, and what to do.
        Hit::Object(id) => {
            if let Some((g, why)) = auto_group_card(snap, id) {
                let (title, card, _) = auto_group::group_texts(snap, g);
                super::groups::card_at_pointer(resp, title, card, Some(&why), false);
            } else if let Some(why) = snap.nothing_cut.get(&id) {
                super::groups::card_at_pointer(
                    resp,
                    super::cutview::FAINT_TITLE,
                    super::cutview::FAINT_CARD,
                    Some(why),
                    false,
                );
            } else if let Some((title, card, why)) = none_line_why(snap, &st.view, id, at) {
                super::groups::card_at_pointer(resp, title, card, why.as_deref(), false);
            }
            return;
        }
        // Over a frame: the overflow note of its group.
        Hit::Nothing => {
            if let Some((g, why)) = auto_group::frame_at(snap, st.view.screen_to_mm(at))
                .and_then(|g| Some((g, auto_group::overflow_why(snap, g)?)))
            {
                let (title, card, _) = auto_group::group_texts(snap, g);
                super::groups::card_at_pointer(resp, title, card, Some(&why), false);
            } else {
                strips(false);
            }
            return;
        }
    };
    // At a top corner the card opens above the pointer, away from the
    // selection.
    let above = matches!(hit, Hit::Rotate(0 | 1) | Hit::Handle(0 | 1 | 4));
    super::groups::card_at_pointer(resp, title, card, why, above);
}

/// Over a line of object `id` drawn faint and dotted (not cut in its
/// step), the title, card and reason of its hover card: for a None line
/// where it is cut, from `ObjView::cut_elsewhere`, or that no step cuts
/// it; for a line too short for one dash, that it is too short. `None`
/// away from those lines.
fn none_line_why(
    snap: &Snapshot,
    view: &CanvasView,
    id: u64,
    at: Pos2,
) -> Option<(&'static str, &'static str, Option<String>)> {
    if snap.inside.is_some() {
        return None;
    }
    let o = snap.object(id)?;
    let (moved, lines) = snap.cut.as_ref()?.none_lines(o)?;
    let mm = view.screen_to_mm(at);
    let reach = f64::from(LINE_PICK / view.px_per_mm);
    let distance = |l: &super::cutview::NoneLine| {
        let pts: Vec<kurbo::Point> = l.line.points.iter().map(|p| moved * *p).collect();
        let closing = (l.line.closed && pts.len() > 2).then(|| (pts[pts.len() - 1], pts[0]));
        pts.windows(2)
            .map(|w| (w[0], w[1]))
            .chain(closing)
            .map(|(a, b)| segment_distance(mm, a, b))
            .fold(f64::INFINITY, f64::min)
    };
    let (d, line) = lines
        .iter()
        .map(|l| (distance(l), l))
        .min_by(|a, b| a.0.total_cmp(&b.0))?;
    if d > reach {
        return None;
    }
    if line.short {
        return Some((
            super::line_style::TOO_SHORT_TITLE,
            super::line_style::TOO_SHORT_CARD,
            None,
        ));
    }
    let elsewhere = line
        .ring
        .and_then(|r| o.cut_elsewhere.iter().find(|(c, _)| *c == r))
        .and_then(|(_, step)| snap.steps.iter().enumerate().find(|(_, s)| s.id == *step));
    let why = match elsewhere {
        Some((i, step)) => super::line_style::cut_in_step(i + 1, &step.name),
        None => super::line_style::CUT_NOWHERE.to_string(),
    };
    Some((
        super::line_style::NONE_LINE_TITLE,
        super::line_style::NONE_CARD,
        Some(why),
    ))
}

/// Why the selection does not turn with the rotate zone: an auto group
/// refuses it, or the picked lines are of a basic shape.
fn turn_refusal(snap: &Snapshot) -> Option<&'static str> {
    inside::fixed_why(snap).or_else(|| auto_group::auto_refusal(snap, super::tools::Act::Rotate))
}

/// The group of object `id` of an auto group and what its hover card
/// says: that the group places it (a member picked inside the group), or
/// how many members do not fit, in the words of the group's kind. `None`
/// for any other object.
fn auto_group_card(snap: &Snapshot, id: u64) -> Option<(u64, String)> {
    let g = snap.tree.auto_of(ObjectId(id))?.0;
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    if ids.contains(&id)
        && let Some(why) = auto_group::auto_refusal_for(snap, super::tools::Act::MoveCopy, &ids)
    {
        return Some((g, why.to_string()));
    }
    Some((g, auto_group::overflow_why(snap, g)?))
}

/// The resize cursor of a handle.
fn handle_cursor(i: usize) -> egui::CursorIcon {
    match i {
        0 | 2 => egui::CursorIcon::ResizeNwSe,
        1 | 3 => egui::CursorIcon::ResizeNeSw,
        4 | 6 => egui::CursorIcon::ResizeVertical,
        _ => egui::CursorIcon::ResizeHorizontal,
    }
}

/// A tick step in mm that keeps ticks at least `min_px` apart.
fn step_mm(px_per_mm: f32, min_px: f32) -> f64 {
    for s in [1.0, 2.0, 5.0, 10.0, 20.0, 50.0, 100.0, 200.0, 500.0, 1000.0] {
        if s as f32 * px_per_mm >= min_px {
            return s;
        }
    }
    1000.0
}

/// Tick indices `k` with `k * step` between `from` and `to`. Integer
/// indices keep the ticks free of accumulated float error.
fn ticks(from: f64, to: f64, step: f64) -> std::ops::RangeInclusive<i64> {
    (from / step).ceil() as i64..=(to / step).floor() as i64
}

/// True if `v` is a multiple of `step`.
fn on_step(v: f64, step: f64) -> bool {
    ((v / step).round() * step - v).abs() < 1e-6
}

/// The rulers. The strips of `unreached` show on them too.
pub(crate) fn draw_rulers(
    painter: &egui::Painter,
    rect: Rect,
    view: &CanvasView,
    unreached: Option<&Unreached>,
    t: &Tokens,
) {
    let top = Rect::from_min_max(rect.min, pos2(rect.max.x, rect.min.y + RULER));
    let left = Rect::from_min_max(rect.min, pos2(rect.min.x + RULER, rect.max.y));
    painter.rect_filled(top, 0.0, t.panel);
    painter.rect_filled(left, 0.0, t.panel);
    if let Some(u) = unreached {
        let [across, down] = ruler_spans(u, view);
        let from = view.mm_to_screen(kurbo::Point::ZERO);
        let ink = t.text_dim.gamma_multiply_u8(reach::HATCH_ALPHA);
        // Not in the corner, where the two rulers meet.
        let across = across.into_iter().map(|(_, a, b)| {
            Rect::from_min_max(pos2(a.max(left.right()), top.top()), pos2(b, top.bottom()))
        });
        let down = down.into_iter().map(|(_, a, b)| {
            Rect::from_min_max(
                pos2(left.left(), a.max(top.bottom())),
                pos2(left.right(), b),
            )
        });
        for strip in across.chain(down).filter(|s| !is_thin(*s)) {
            hatch_strip(painter, strip, from, ink);
        }
    }
    let minor = step_mm(view.px_per_mm, 6.0);
    let label = step_mm(view.px_per_mm, 44.0).max(10.0);
    let font = fonts::medium(9.0);
    let stroke = Stroke::new(1.0, t.text_dim);
    // Along x.
    let x0 = view.screen_to_mm(pos2(top.min.x + RULER, 0.0)).x;
    let x1 = view.screen_to_mm(pos2(top.max.x, 0.0)).x;
    for k in ticks(x0, x1, minor) {
        let x = k as f64 * minor;
        let sx = view.mm_to_screen(kurbo::Point::new(x, 0.0)).x;
        let is_label = on_step(x, label);
        let len = if is_label { RULER * 0.6 } else { RULER * 0.25 };
        painter.line_segment([pos2(sx, top.max.y - len), pos2(sx, top.max.y)], stroke);
        if is_label {
            painter.text(
                pos2(sx + 2.0, top.min.y + 1.0),
                Align2::LEFT_TOP,
                format!("{x:.0}"),
                font.clone(),
                t.text_dim,
            );
        }
    }
    // Along y.
    let y0 = view.screen_to_mm(pos2(0.0, left.min.y + RULER)).y;
    let y1 = view.screen_to_mm(pos2(0.0, left.max.y)).y;
    for k in ticks(y0, y1, minor) {
        let y = k as f64 * minor;
        let sy = view.mm_to_screen(kurbo::Point::new(0.0, y)).y;
        let is_label = on_step(y, label);
        let len = if is_label { RULER * 0.6 } else { RULER * 0.25 };
        painter.line_segment([pos2(left.max.x - len, sy), pos2(left.max.x, sy)], stroke);
        if is_label {
            painter.text(
                pos2(left.min.x + 1.0, sy + 2.0),
                Align2::LEFT_TOP,
                format!("{y:.0}"),
                font.clone(),
                t.text_dim,
            );
        }
    }
    painter.rect_filled(
        Rect::from_min_size(rect.min, Vec2::splat(RULER)),
        0.0,
        t.panel,
    );
}

// ---------------------------------------------------------------- keys

/// How far one arrow-key press moves the selection: 10 mm with Shift,
/// 0.1 mm with Alt (Option), else 1 mm. `None` for keys that are not
/// arrows and for Cmd or Ctrl with an arrow, which are left to others.
fn nudge_step(key: egui::Key, modifiers: egui::Modifiers) -> Option<kurbo::Vec2> {
    if modifiers.command || modifiers.ctrl || modifiers.mac_cmd || !super::help::is_nudge_key(key) {
        return None;
    }
    let mm = if modifiers.shift {
        10.0
    } else if modifiers.alt {
        0.1
    } else {
        1.0
    };
    Some(match key {
        egui::Key::ArrowLeft => kurbo::Vec2::new(-mm, 0.0),
        egui::Key::ArrowRight => kurbo::Vec2::new(mm, 0.0),
        egui::Key::ArrowUp => kurbo::Vec2::new(0.0, -mm),
        egui::Key::ArrowDown => kurbo::Vec2::new(0.0, mm),
        _ => return None,
    })
}

/// The arrow keys move the selection through `object.move`. The presses
/// of one frame add up to one move. A held key (key repeat) and presses
/// less than [`NUDGE_BURST`] apart on the same objects share one
/// `coalesce_key`, so the engine keeps the burst as one undo step. Inside
/// an object they move the picked shapes (`shape.move`, whose coalesce
/// also compares the shapes), and nothing while none is picked. The
/// caller checks that no text field has the keyboard.
pub(crate) fn nudge_keys(
    ctx: &egui::Context,
    snap: &Snapshot,
    st: &mut PrepareState,
    now: std::time::Instant,
    actions: &mut Vec<Action>,
) {
    if st.drag.is_some() {
        return;
    }
    let mut delta = kurbo::Vec2::ZERO;
    let mut first_repeat = None;
    ctx.input_mut(|i| {
        i.events.retain(|e| match e {
            egui::Event::Key {
                key,
                pressed,
                modifiers,
                repeat,
                ..
            } => match nudge_step(*key, *modifiers) {
                Some(step) => {
                    if *pressed {
                        delta += step;
                        first_repeat.get_or_insert(*repeat);
                    }
                    false
                }
                None => true,
            },
            _ => true,
        });
    });
    let Some(repeat) = first_repeat else {
        return;
    };
    let shapes = inside::picks(snap);
    if snap.inside.is_some() && shapes.is_none() {
        return;
    }
    // The lines of a basic shape stay put: a press says why.
    if shapes.is_some()
        && let Some(why) = inside::fixed_why(snap)
    {
        if !repeat {
            actions.push(Action::Error(why.into()));
        }
        return;
    }
    let ids: Vec<u64> = snap.selection.iter().copied().collect();
    // The group places its members: an arrow key moves none of them, and
    // a press (not its repeats) says why.
    if shapes.is_none()
        && let Some(why) = auto_group::auto_refusal_for(snap, super::tools::Act::MoveCopy, &ids)
    {
        if !repeat {
            actions.push(Action::Error(why.into()));
        }
        return;
    }
    let burst = match &st.nudge {
        Some(n)
            if n.doc_id == snap.doc_id
                && n.ids == ids
                && (repeat || now.saturating_duration_since(n.last) < NUDGE_BURST) =>
        {
            n.burst
        }
        _ => {
            st.nudges += 1;
            st.nudges
        }
    };
    st.nudge = Some(Nudge {
        doc_id: snap.doc_id,
        ids: ids.clone(),
        burst,
        last: now,
    });
    if delta.hypot() <= 1e-12 {
        return;
    }
    let by = json!({
        "dx_mm": delta.x,
        "dy_mm": delta.y,
        "coalesce_key": format!("nudge-{burst}"),
    });
    actions.push(match shapes {
        Some((v, refs)) => Action::run(
            snap.doc_id,
            "shape.move",
            inside::shape_params(v.id, refs, by),
        ),
        None => {
            let mut p = by;
            p["ids"] = json!(auto_group::named_ids(snap, &ids));
            Action::run(snap.doc_id, "object.move", p)
        }
    });
}

// ---------------------------------------------------------------- pointer

/// Zoom factor per mouse wheel line. A first guess: Jordi tunes it on a
/// real mouse. Too small feels sticky, too large jumps past the detail.
const WHEEL_ZOOM_PER_LINE: f32 = 1.15;
/// Lines in one page step (a wheel set to scroll a page at a time). Also a
/// guess, tuned together with `WHEEL_ZOOM_PER_LINE`.
const WHEEL_LINES_PER_PAGE: f32 = 10.0;

/// What one scroll event does to the canvas.
#[derive(Debug, Clone, Copy, PartialEq)]
pub(crate) enum Wheel {
    Pan(Vec2),
    Zoom(f32),
}

/// Scroll events without the zoom modifier: smooth (point) scrolling pans,
/// line and page steps of a mouse wheel zoom. Events with Cmd or Ctrl are
/// left to egui's `zoom_delta`.
pub(crate) fn wheel_events(events: &[egui::Event]) -> Vec<Wheel> {
    events
        .iter()
        .filter_map(|e| match e {
            egui::Event::MouseWheel {
                unit,
                delta,
                modifiers,
                ..
            } if !modifiers.command && !modifiers.ctrl => Some(match unit {
                egui::MouseWheelUnit::Point => Wheel::Pan(*delta),
                egui::MouseWheelUnit::Line => Wheel::Zoom(WHEEL_ZOOM_PER_LINE.powf(delta.y)),
                egui::MouseWheelUnit::Page => {
                    Wheel::Zoom(WHEEL_ZOOM_PER_LINE.powf(delta.y * WHEEL_LINES_PER_PAGE))
                }
            }),
            _ => None,
        })
        .collect()
}

/// Trackpad scrolling pans; a mouse wheel, Cmd/Ctrl+scroll
/// and pinch zoom around the pointer. egui turns Cmd/Ctrl+scroll and
/// pinch into `zoom_delta`.
fn scroll(
    resp: &egui::Response,
    view: &mut CanvasView,
    wheels: Vec<Wheel>,
    zoom: f32,
    hover: Option<Pos2>,
) {
    if resp.hovered()
        && let Some(at) = hover
    {
        let mut factor = zoom;
        for w in wheels {
            match w {
                Wheel::Pan(d) => view.offset += d,
                Wheel::Zoom(f) => factor *= f,
            }
        }
        if (factor - 1.0).abs() > 1e-6 {
            view.zoom_about(at, factor);
        }
    }
}

/// Pan and zoom only, for a canvas that edits nothing (Prepare): scrolling as
/// in Layout, and any drag pans.
pub(crate) fn navigate(ui: &Ui, resp: &egui::Response, view: &mut CanvasView) {
    scroll_over(ui, resp, view);
    if resp.dragged() {
        view.offset += resp.drag_delta();
    }
}

/// The scrolling of [`navigate`] over `resp`: the canvas, or something on it
/// that takes the pointer.
pub(crate) fn scroll_over(ui: &Ui, resp: &egui::Response, view: &mut CanvasView) {
    let (wheels, zoom, hover) = ui.input(|i| {
        (
            wheel_events(&i.raw.events),
            i.zoom_delta(),
            i.pointer.hover_pos(),
        )
    });
    scroll(resp, view, wheels, zoom, hover);
}

fn pointer(
    ui: &Ui,
    resp: &egui::Response,
    snap: &Snapshot,
    st: &mut PrepareState,
    actions: &mut Vec<Action>,
) {
    let (space, mods, wheels, zoom, hover) = ui.input(|i| {
        (
            i.key_down(help::pan_key()),
            i.modifiers,
            wheel_events(&i.raw.events),
            i.zoom_delta(),
            i.pointer.hover_pos(),
        )
    });
    let space = space && !ui.ctx().egui_wants_keyboard_input();

    scroll(resp, &mut st.view, wheels, zoom, hover);

    // Middle drag or space drag pans.
    if resp.dragged_by(egui::PointerButton::Middle)
        || (space && resp.dragged_by(egui::PointerButton::Primary))
        || matches!(st.drag, Some(Drag::Pan))
    {
        if resp.drag_started() {
            st.drag = Some(Drag::Pan);
        }
        st.view.offset += resp.drag_delta();
        if resp.drag_stopped() {
            st.drag = None;
        }
        return;
    }

    let doc_id = snap.doc_id;
    if resp.drag_started_by(egui::PointerButton::Primary) {
        let origin = ui
            .input(|i| i.pointer.press_origin())
            .or(resp.interact_pointer_pos())
            .unwrap_or_default();
        let mm = st.view.screen_to_mm(origin);
        let mut hit = hit_test_memo(snap, &st.view, &st.hit_memo, origin);
        // Inside an object a press picks what a click there picks (see
        // `click_at`); the handles and the rotate zone of the picked
        // shapes come first.
        let mut inside_drag = None;
        if st.inside.is_some()
            && snap.inside.is_some()
            && !matches!(hit, Hit::Handle(_) | Hit::Rotate(_))
        {
            match under_inside(snap, st, origin) {
                // On the banner: nothing drags.
                None => inside_drag = Some(None),
                Some(inside::Under::Shape(r)) => {
                    let toggle = help::held(mods, PrepareKey::ToggleInSelection);
                    inside_drag = Some(shape_move_drag(snap, st, r, toggle, mm));
                }
                // A drag from the empty mat picks nothing (see the drop).
                Some(inside::Under::Mat) => hit = Hit::Nothing,
                // Over another object: leave, and drag it as outside.
                Some(inside::Under::Other { leaf, .. }) => {
                    inside::leave(st);
                    hit = Hit::Object(leaf);
                }
            }
        }
        let lasso_tool = st.select_tool == SelectTool::Lasso;
        let no_turn = turn_refusal(snap).is_some();
        // The box or lasso: Option (Alt) at the start draws a lasso; Shift
        // flips what it picks.
        let frame = |lasso: bool| {
            Some(Drag::Frame {
                doc_id,
                start: mm,
                current: mm,
                toggle: help::held(mods, PrepareKey::ToggleInSelection),
                lasso: lasso.then(|| vec![mm]),
            })
        };
        st.drag = match inside_drag {
            Some(d) => d,
            None => match hit {
                // The Lasso tool lassos from over objects too, so a packed
                // layout can be picked from; handles and the rotate zone keep
                // their meaning.
                Hit::Object(_) if lasso_tool => frame(true),
                // The rotate zone, or a corner with Cmd (macOS) or Ctrl held.
                // A selection with an Auto-arrange group does not turn.
                Hit::Rotate(_) | Hit::Handle(_) if look(hit, mods) == Look::Rotate && !no_turn => {
                    rotate_drag(snap, mm)
                }
                Hit::Rotate(_) => None,
                Hit::Point(index) => snap.lone_bridge().and_then(|o| {
                    let p = *o.bridge_points().get(index)?;
                    Some(Drag::BridgePoint {
                        doc_id,
                        id: o.id,
                        index,
                        start: p,
                        current: p,
                    })
                }),
                Hit::End(which) => snap.lone_line().and_then(|o| {
                    let p = *super::shape_tool::line_ends(o).get(which)?;
                    Some(Drag::LineEnd {
                        doc_id,
                        id: o.id,
                        which,
                        start: p,
                        current: p,
                    })
                }),
                // Dimmed handles: their card says why.
                Hit::Handle(_) if grips(snap) == Grips::Refused => None,
                Hit::Handle(i) if grips(snap) == Grips::Frame => {
                    let ids: Vec<u64> = snap.selection.iter().copied().collect();
                    let group = auto_group::whole_alone(snap, &ids).expect("a frame grip");
                    let b = snap.frame_of(group).expect("an Auto-arrange group");
                    Some(Drag::FrameSize {
                        doc_id,
                        group,
                        handle: i,
                        start: b,
                        current: handle_points(b)[i],
                        snapped: None,
                    })
                }
                Hit::Handle(i) if grips(snap) == Grips::Sides => {
                    let b = selection_box(snap).expect("a handle needs a selection");
                    let id = *snap.selection.iter().next().expect("one pattern");
                    let d = Drag::PatternSize {
                        doc_id,
                        id,
                        handle: i,
                        start: b,
                        current: handle_points(b)[i],
                        snapped: None,
                    };
                    // Builds the width table if no command has yet (once per
                    // test set); every later frame only looks it up.
                    pattern_drag_layout(snap, &d);
                    Some(d)
                }
                Hit::Handle(i) => {
                    let b = selection_box(snap).expect("a handle needs a selection");
                    let ids: Vec<u64> = snap.selection.iter().copied().collect();
                    Some(Drag::Scale {
                        doc_id,
                        free: free_aspect(snap, &ids),
                        limits: text_limits(snap, &ids),
                        ids,
                        handle: i,
                        start: b,
                        current: handle_points(b)[i],
                        keep: st.fields.keep_aspect,
                        flip: false,
                        centre: false,
                        snapped: None,
                        shapes: inside::picks_now(snap),
                    })
                }
                Hit::Object(id) => {
                    // Cmd (Ctrl) picks one member and drags it alone, even out
                    // of a selected group.
                    let ids: Vec<u64> = if snap.selection.contains(&id) && !deep_click(mods) {
                        // A selection an agent made in another step.
                        activate_step_of(snap, id, actions);
                        snap.selection.iter().copied().collect()
                    } else {
                        let (ids, inside) = pick(snap, st, id, deep_click(mods));
                        st.entered = inside.map(|g| (doc_id, g));
                        activate_step_of(snap, id, actions);
                        actions.push(Action::run(doc_id, "object.select", json!({ "ids": ids })));
                        ids
                    };
                    Some(Drag::Move {
                        doc_id,
                        join: auto_group::drag_join(snap, &ids),
                        ids,
                        start: mm,
                        current: mm,
                        offset: kurbo::Vec2::ZERO,
                        shapes: None,
                    })
                }
                // Option (Alt) alone: AltGr on Windows and Linux keyboards
                // reports Ctrl+Alt and must not start a lasso.
                Hit::Nothing => frame(
                    lasso_tool
                        || (help::held(mods, PrepareKey::Lasso) && !mods.ctrl && !mods.command),
                ),
            },
        };
    }
    if let Some(p) = resp.interact_pointer_pos() {
        let mm = st.view.screen_to_mm(p);
        if let Some(
            Drag::Move { current, .. }
            | Drag::Scale { current, .. }
            | Drag::FrameSize { current, .. }
            | Drag::PatternSize { current, .. }
            | Drag::Rotate { current, .. }
            | Drag::Frame { current, .. },
        ) = &mut st.drag
        {
            *current = mm;
        }
        if let Some(Drag::Frame {
            lasso: Some(points),
            ..
        }) = &mut st.drag
            && points
                .last()
                .is_none_or(|l| st.view.mm_to_screen(*l).distance(p) >= LASSO_STEP)
        {
            points.push(mm);
        }
    }
    // A bridge's point follows the pointer, snapped as the Bridge tool
    // snaps.
    if matches!(st.drag, Some(Drag::BridgePoint { .. }))
        && let Some(p) = resp.interact_pointer_pos()
    {
        let raw = st.view.screen_to_mm(p);
        if let Some(at) = super::bridge_tool::drag_point(snap, st, raw, mods)
            && let Some(Drag::BridgePoint { current, .. }) = &mut st.drag
        {
            *current = at;
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    // A line's end follows the pointer, snapped as a drawn line's end.
    if matches!(st.drag, Some(Drag::LineEnd { .. }))
        && let Some(p) = resp.interact_pointer_pos()
    {
        let raw = st.view.screen_to_mm(p);
        if let Some(at) = super::shape_tool::drag_end(snap, st, raw, mods)
            && let Some(Drag::LineEnd { current, .. }) = &mut st.drag
        {
            *current = at;
        }
        ui.ctx().set_cursor_icon(egui::CursorIcon::Grabbing);
    }
    // Before the drop below, so the drop sends what the preview shows.
    canvas_snap::snap_move_drag(snap, st, mods);
    // Shift and Option count while the handle is dragged, up to the drop.
    if let Some(Drag::Scale {
        flip,
        centre,
        ids,
        shapes,
        ..
    }) = &mut st.drag
    {
        *flip = help::held(mods, PrepareKey::FlipKeepAspect);
        // One object inside a copy always scales about its own centre.
        *centre = help::held(mods, PrepareKey::ScaleFromCentre)
            || (shapes.is_none() && auto_group::scales_about_centre(snap, ids));
    }
    // After Shift and Option, so the snap sees this frame's stretch.
    canvas_snap::snap_scale_drag(snap, st, mods);
    canvas_snap::snap_pattern_drag(snap, st, mods);
    canvas_snap::snap_frame_drag(snap, st, mods);
    if let Some(
        Drag::Scale { handle, .. }
        | Drag::PatternSize { handle, .. }
        | Drag::FrameSize { handle, .. },
    ) = &st.drag
    {
        ui.ctx().set_cursor_icon(handle_cursor(*handle));
    }
    // Shift snaps the turn while rotating, up to the drop.
    if let Some(Drag::Rotate { snap, .. }) = &mut st.drag {
        *snap = help::held(mods, PrepareKey::SnapAngle);
        st.rotate_cursor = resp.interact_pointer_pos().or(hover);
    }
    if resp.drag_stopped() {
        match st.drag.take() {
            Some(
                d @ Drag::Move {
                    shapes: Some(_), ..
                },
            ) => {
                if let Some(a) = inside::release_action(&d) {
                    actions.push(a);
                }
            }
            Some(Drag::Move {
                doc_id,
                ids,
                start,
                current,
                offset,
                shapes: None,
                join,
            }) => {
                let by = current - start + offset;
                if let Some(a) = auto_group::move_release(snap, doc_id, &ids, &join, current, by) {
                    actions.push(a);
                }
            }
            Some(d @ Drag::Scale { .. }) => {
                if let Some(a) = scale_action(&d) {
                    actions.push(a);
                }
            }
            Some(d @ Drag::PatternSize { .. }) => {
                if let Some(a) = pattern_size_action(snap, &d) {
                    actions.push(a);
                }
            }
            Some(d @ Drag::FrameSize { .. }) => {
                if let Some(a) = auto_group::frame_size_action(snap, &d) {
                    actions.push(a);
                }
            }
            Some(d @ Drag::Rotate { .. }) => {
                if let Some(a) = rotate_action(&d) {
                    actions.push(a);
                }
            }
            Some(d @ Drag::BridgePoint { .. }) => {
                if let Some(a) = super::bridge_tool::point_action(snap, &d) {
                    actions.push(a);
                }
            }
            Some(Drag::LineEnd {
                doc_id,
                id,
                which,
                start,
                current,
            }) => {
                if doc_id == snap.doc_id && start.distance(current) > 1e-9 {
                    actions.push(super::shape_tool::end_drag_action(
                        snap, id, which, current, mods,
                    ));
                }
            }
            Some(Drag::Frame {
                doc_id,
                start,
                current,
                toggle,
                lasso,
            }) => {
                let mut points = lasso.clone().unwrap_or_else(|| vec![start]);
                points.push(current);
                let screen = points.iter().fold(Rect::NOTHING, |r, p| {
                    r.union(Rect::from_min_size(st.view.mm_to_screen(*p), Vec2::ZERO))
                });
                if screen.width() < TINY_LASSO && screen.height() < TINY_LASSO {
                    // Hardly moved: a click where it began.
                    let at = st.view.mm_to_screen(start);
                    click_at(snap, st, at, false, false, toggle, actions);
                    return;
                }
                // Inside an object there is no box or lasso pick.
                if st.inside.is_some() {
                    return;
                }
                let shape = match &lasso {
                    Some(_) => Lasso::new(points),
                    None => Lasso::rect(kurbo::Rect::from_points(start, current)),
                };
                let units = shape.map_or_else(Vec::new, |l| {
                    lasso_pick(snap, st, &l, lasso.is_some()).units
                });
                let ids = combined(snap, &units, toggle);
                actions.push(Action::run(doc_id, "object.select", json!({ "ids": ids })));
            }
            _ => {}
        }
        // The next drag builds its targets from what is on screen then.
        canvas_snap::forget(st);
    }

    // A double-click goes one level deeper: into the group (the object
    // alone; the first click of it already picked the whole group), then
    // inside the object. Cmd-click only goes into the group.
    let double = resp.double_clicked();
    let deep = deep_click(mods) || double;
    if (resp.clicked() || double)
        && let Some(p) = resp.interact_pointer_pos()
    {
        let toggle = help::held(mods, PrepareKey::ToggleInSelection);
        click_at(snap, st, p, deep, double, toggle, actions);
    }
}

/// A drag inside an object that starts on its shape `r` at `mm`: it moves
/// the picked shapes when `r` is one of them; else `r` is picked first
/// (with `toggle`, Shift, added to the pick) and moves with the pick.
fn shape_move_drag(
    snap: &Snapshot,
    st: &mut PrepareState,
    r: flatcraft_core::shapes::ShapeRef,
    toggle: bool,
    mm: kurbo::Point,
) -> Option<Drag> {
    let v = snap.inside.as_ref()?;
    let refs = if v.picked.contains(&r) {
        v.picked.clone()
    } else {
        inside::click_shape(st, snap, r, toggle);
        if toggle {
            v.picked.iter().copied().chain([r]).collect()
        } else {
            vec![r]
        }
    };
    // The lines of a basic shape are picked, never moved.
    if inside::fixed_why(snap).is_some() {
        return None;
    }
    Some(Drag::Move {
        doc_id: snap.doc_id,
        ids: vec![v.id],
        start: mm,
        current: mm,
        offset: kurbo::Vec2::ZERO,
        shapes: Some(refs),
        join: Default::default(),
    })
}

/// A click at `p`: picks what is under it (`deep` goes into its group),
/// or clears the selection on the empty mat. With `toggle` (Shift) the
/// picked object or group flips in or out of the selection instead, and
/// the empty mat changes nothing. A `double` click on an object not in a
/// group, or whose group is entered, goes inside it.
///
/// Inside an object (see [`under_inside`]) a click picks a shape or a
/// hole of it, Shift adds or removes one; on the empty mat it only
/// clears the pick, a double-click there leaves. A click on another
/// object, Shift or not, leaves and picks that object alone as a click
/// outside does.
fn click_at(
    snap: &Snapshot,
    st: &mut PrepareState,
    p: Pos2,
    deep: bool,
    double: bool,
    mut toggle: bool,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let mut hit = None;
    if st.inside.is_some() && snap.inside.is_some() {
        // A click on a handle or the rotate zone of the picked shapes
        // changes nothing, as outside.
        if matches!(
            hit_test_memo(snap, &st.view, &st.hit_memo, p),
            Hit::Handle(_) | Hit::Rotate(_)
        ) && !deep
        {
            return;
        }
        match under_inside(snap, st, p) {
            // On the banner.
            None => return,
            Some(inside::Under::Shape(r)) => {
                // The second click of a Shift double-click changes nothing.
                if !(double && toggle) {
                    inside::click_shape(st, snap, r, toggle);
                }
                return;
            }
            Some(inside::Under::Mat) => {
                if double && !toggle {
                    inside::leave(st);
                } else if !toggle {
                    inside::clear_pick(st);
                }
                return;
            }
            Some(inside::Under::Other { leaf, .. }) => {
                inside::leave(st);
                toggle = false;
                hit = Some(Hit::Object(leaf));
            }
        }
    }
    let hit = hit.unwrap_or_else(|| match hit_test_memo(snap, &st.view, &st.hit_memo, p) {
        // Inside the selection box a double-click still reaches the
        // object under the pointer.
        Hit::Handle(_) | Hit::Rotate(_) if deep => {
            object_at(snap, &st.view, p).map_or(Hit::Nothing, Hit::Object)
        }
        other => other,
    });
    if double && !toggle {
        // A double-click on a text, also between its letters, types in
        // it with the caret there.
        let at = st.view.screen_to_mm(p);
        let text = match hit {
            Hit::Object(id) => Some(id),
            _ => super::text_edit::text_under(snap, at),
        }
        .filter(|id| edits_words(snap, st, *id));
        if let Some(id) = text {
            actions.push(Action::run(doc_id, "object.select", json!({ "ids": [id] })));
            super::text_edit::start_on(st, snap, id, [at.x, at.y], actions);
            return;
        }
        // One on handwriting goes to its words in the inspector.
        let written = match hit {
            Hit::Object(id) => Some(id),
            _ => super::handwriting::under(snap, at),
        }
        .filter(|id| edits_handwriting(snap, st, *id));
        if let Some(id) = written {
            actions.push(Action::run(doc_id, "object.select", json!({ "ids": [id] })));
            activate_step_of(snap, id, actions);
            super::handwriting::open_words(st, id);
            return;
        }
        if hit == Hit::Nothing && super::handwriting::tool::double_click(st, snap, p) {
            return;
        }
        match hit {
            Hit::Object(id) if goes_inside(snap, st, id) => {
                actions.push(Action::run(doc_id, "object.select", json!({ "ids": [id] })));
                actions.push(Action::GoInside {
                    doc_id,
                    id,
                    at_mm: st.view.screen_to_mm(p),
                    reach_mm: f64::from(LINE_PICK / st.view.px_per_mm),
                });
                return;
            }
            _ => {}
        }
    }
    let ids: Vec<u64> = match hit {
        Hit::Object(id) => {
            let (picked, inside) = pick(snap, st, id, deep);
            st.entered = inside.map(|g| (doc_id, g));
            activate_step_of(snap, id, actions);
            // The Objects panel's Shift range starts at the row clicked
            // here (the object, or its group as one row).
            if let [row] = snap.units_of(&picked).as_slice() {
                st.list_anchor = Some((doc_id, *row));
            }
            // The selection never spans steps: Shift on an object of
            // another step starts a new selection there.
            if toggle && same_step_as_selection(snap, id) {
                let unit: Vec<ObjectId> = picked.into_iter().map(ObjectId).collect();
                combined(snap, &[unit], true)
            } else {
                picked
            }
        }
        Hit::Handle(_) | Hit::Rotate(_) | Hit::Point(_) | Hit::End(_) => return,
        Hit::Nothing if toggle => return,
        Hit::Nothing => {
            st.entered = None;
            Vec::new()
        }
    };
    actions.push(Action::run(doc_id, "object.select", json!({ "ids": ids })));
}

/// A click with Cmd (macOS) or Ctrl held picks one member of a group.
fn deep_click(mods: egui::Modifiers) -> bool {
    mods.command
}

/// A double-click on object `id` edits its words: it is a text in no
/// group, or in the group entered.
fn edits_words(snap: &Snapshot, st: &PrepareState, id: u64) -> bool {
    let parent = snap.tree.parent(ObjectId(id)).map(|g| g.0);
    (parent.is_none() || parent == entered(snap, st))
        && snap.object(id).is_some_and(|o| o.text.is_some())
}

/// A double-click on object `id` goes to its words in the inspector: it is
/// handwriting in no group, or in the group entered.
fn edits_handwriting(snap: &Snapshot, st: &PrepareState, id: u64) -> bool {
    let parent = snap.tree.parent(ObjectId(id)).map(|g| g.0);
    (parent.is_none() || parent == entered(snap, st))
        && snap.object(id).is_some_and(|o| o.handwriting.is_some())
}

/// A double-click on object `id` goes inside it: it is in no group, or
/// its group is the one entered, and it has shapes to edit.
fn goes_inside(snap: &Snapshot, st: &PrepareState, id: u64) -> bool {
    let parent = snap.tree.parent(ObjectId(id)).map(|g| g.0);
    (parent.is_none() || parent == entered(snap, st)) && inside::can_enter(snap, &[id]).is_ok()
}

/// The `object.scale` a handle drag sends when it ends, if it changed
/// anything: one factor when it keeps the shape (several objects as one
/// group), else the new width and height of the one object.
fn scale_action(d: &Drag) -> Option<Action> {
    if inside::drag_shapes(d).is_some() {
        return inside::release_action(d);
    }
    let Drag::Scale {
        doc_id, ids, start, ..
    } = d
    else {
        return None;
    };
    let s = drag_stretch(d)?;
    if (s.fx - 1.0).abs() <= 1e-9 && (s.fy - 1.0).abs() <= 1e-9 {
        return None;
    }
    let params = if s.uniform() {
        json!({
            "ids": ids,
            "factor": s.fx,
            "anchor": s.anchor_name,
            "group": ids.len() > 1,
        })
    } else {
        let mut p = json!({
            "ids": ids,
            "keep_aspect": false,
            "anchor": s.anchor_name,
            "group": ids.len() > 1,
        });
        if (s.fx - 1.0).abs() > 1e-9 {
            p["width_mm"] = json!(start.width() * s.fx);
        }
        if (s.fy - 1.0).abs() > 1e-9 {
            p["height_mm"] = json!(start.height() * s.fy);
        }
        p
    };
    Some(Action::run(*doc_id, "object.scale", params))
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_core::geometry::FillRule;

    /// A fill ends as soon as one of its limits is reached, and makes the
    /// same mesh as without limits when none is.
    #[test]
    fn a_fill_stops_at_its_budget() {
        // A comb: every tooth is a quad of its own, and all its edges span
        // the middle.
        let ring: Vec<Pos2> = (0..40)
            .map(|i| Pos2::new(i as f32, if i % 2 == 0 { 0.0 } else { 10.0 + i as f32 }))
            .collect();
        let fill = |looks, quads| {
            let mut budget = FillBudget {
                looks,
                quads,
                ..FillBudget::unlimited()
            };
            let rings = std::slice::from_ref(&ring);
            fill_mesh_within(&[(FillRule::NonZero, rings)], Color32::RED, &mut budget)
        };
        let whole = fill(u64::MAX, u64::MAX).expect("no limit");
        assert!(whole.vertices.len() / 4 > 20, "{}", whole.vertices.len());
        assert_eq!(fill(100_000, 100_000).as_ref(), Some(&whole));
        assert!(fill(100, u64::MAX).is_none(), "too many looks");
        assert!(fill(u64::MAX, 20).is_none(), "too many quads");
    }

    #[test]
    fn a_square_fills_as_one_slab() {
        let ring = vec![
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(0.0, 10.0),
        ];
        let m = fill_mesh(&[ring], FillRule::NonZero, Color32::RED);
        assert_eq!(m.vertices.len(), 4);
        assert_eq!(m.indices.len(), 6);
    }

    #[test]
    fn a_hole_is_left_out() {
        let outer = vec![
            Pos2::new(0.0, 0.0),
            Pos2::new(30.0, 0.0),
            Pos2::new(30.0, 30.0),
            Pos2::new(0.0, 30.0),
        ];
        // The other way round: a hole.
        let hole = vec![
            Pos2::new(10.0, 10.0),
            Pos2::new(10.0, 20.0),
            Pos2::new(20.0, 20.0),
            Pos2::new(20.0, 10.0),
        ];
        let m = fill_mesh(&[outer, hole], FillRule::NonZero, Color32::RED);
        // Above, beside the hole on both sides, below.
        assert_eq!(m.vertices.len(), 16);
        let area: f32 = m
            .indices
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
                ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0
            })
            .sum();
        assert!((area - 800.0).abs() < 1e-3, "{area}");
    }

    fn tri_area(m: &egui::Mesh) -> f32 {
        m.indices
            .chunks(3)
            .map(|t| {
                let [a, b, c] = [0, 1, 2].map(|k| m.vertices[t[k] as usize].pos);
                ((b - a).x * (c - a).y - (b - a).y * (c - a).x).abs() / 2.0
            })
            .sum()
    }

    fn square(x: f32, y: f32, side: f32) -> Vec<Pos2> {
        vec![
            Pos2::new(x, y),
            Pos2::new(x + side, y),
            Pos2::new(x + side, y + side),
            Pos2::new(x, y + side),
        ]
    }

    #[test]
    fn even_odd_leaves_a_ring_inside_a_ring_out_whichever_way_it_runs() {
        // Both the same way round: non-zero fills the hole, even-odd not.
        let rings = [square(0.0, 0.0, 30.0), square(10.0, 10.0, 10.0)];
        let even = fill_mesh(&rings, FillRule::EvenOdd, Color32::RED);
        assert!((tri_area(&even) - 800.0).abs() < 1e-3);
        let nonzero = fill_mesh(&rings, FillRule::NonZero, Color32::RED);
        assert!((tri_area(&nonzero) - 900.0).abs() < 1e-3);
    }

    /// A corner beside a shape does not cut the shape in two: the number
    /// of trapezoids grows with the corners, not with corners times
    /// shapes.
    #[test]
    fn a_corner_elsewhere_does_not_split_a_trapezoid() {
        // Side by side, each a little lower than the one before.
        let rings: Vec<Vec<Pos2>> = (0..20u8)
            .map(|i| square(f32::from(i) * 20.0, f32::from(i) * 0.1, 10.0))
            .collect();
        let m = fill_mesh(&rings, FillRule::EvenOdd, Color32::RED);
        assert_eq!(m.vertices.len(), 20 * 4);
        assert!((tri_area(&m) - 2000.0).abs() < 1e-2, "{}", tri_area(&m));
    }

    /// Edges that cross between two corners: the shape is filled up to
    /// the crossing, as its line is drawn.
    #[test]
    fn a_path_that_crosses_itself_fills_by_its_rule() {
        // A bow tie: two triangles of 25 that meet in the middle.
        let bow = vec![
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(10.0, 0.0),
            Pos2::new(0.0, 10.0),
        ];
        for rule in [FillRule::EvenOdd, FillRule::NonZero] {
            let m = fill_mesh(std::slice::from_ref(&bow), rule, Color32::RED);
            assert!((tri_area(&m) - 50.0).abs() < 1e-2, "{}", tri_area(&m));
        }
        // A star drawn in one line: its middle is a hole under even-odd
        // only.
        let star: Vec<Pos2> = (0..5u8)
            .map(|i| {
                let a = f32::from(i) * 0.8 * std::f32::consts::PI;
                Pos2::new(50.0 + 40.0 * a.sin(), 50.0 - 40.0 * a.cos())
            })
            .collect();
        let area = |rule| tri_area(&fill_mesh(std::slice::from_ref(&star), rule, Color32::RED));
        // The five points and the pentagon between them, for a radius of 1.
        let (all, middle) = (1.122_57 * 1600.0, 0.346_89 * 1600.0);
        assert!(
            (area(FillRule::NonZero) - all).abs() < 0.5,
            "{}",
            area(FillRule::NonZero)
        );
        let even = area(FillRule::EvenOdd);
        assert!((even - (all - middle)).abs() < 0.5, "{even}");
    }

    #[test]
    fn a_fill_is_mapped_again_only_when_something_changed() {
        let mesh = fill_mesh(&[square(0.0, 0.0, 10.0)], FillRule::NonZero, Color32::WHITE);
        let fill = MaterialFill {
            rgb: [1, 2, 3],
            alpha: 1.0,
            bounds: mesh_bounds(&mesh),
            mesh: std::sync::Arc::new(mesh),
            place: kurbo::Affine::IDENTITY,
        };
        let view = CanvasView {
            offset: vec2(100.0, 50.0),
            px_per_mm: 2.0,
        };
        let mut painted = PaintedFills::default();
        let mut draw = |f: &MaterialFill, view: CanvasView| {
            let ctx = egui::Context::default();
            let input = egui::RawInput {
                screen_rect: Some(Rect::from_min_size(Pos2::ZERO, vec2(400.0, 300.0))),
                ..Default::default()
            };
            let mut out = ctx.run_ui(input, |ui| {
                draw_material_fills(ui.painter(), &view, std::slice::from_ref(f), &mut painted);
            });
            out.textures_delta.clear();
            painted.kept[0].as_ref().map(|k| k.screen.clone())
        };
        let first = draw(&fill, view).expect("on the canvas");
        let again = draw(&fill, view).expect("on the canvas");
        assert!(std::sync::Arc::ptr_eq(&first, &again), "kept");
        // Another colour, place or view maps it again.
        let mut last = first;
        for (f, v) in [
            (
                MaterialFill {
                    rgb: [9, 2, 3],
                    ..fill.clone()
                },
                view,
            ),
            (
                MaterialFill {
                    alpha: 0.5,
                    ..fill.clone()
                },
                view,
            ),
            (
                MaterialFill {
                    place: kurbo::Affine::translate((1.0, 0.0)),
                    ..fill.clone()
                },
                view,
            ),
            (
                fill.clone(),
                CanvasView {
                    px_per_mm: 3.0,
                    ..view
                },
            ),
        ] {
            let now = draw(&f, v).expect("on the canvas");
            assert_ne!(*now, *last);
            last = now;
        }
        // Outside the canvas nothing is mapped or kept.
        let away = CanvasView {
            offset: vec2(5000.0, 0.0),
            ..view
        };
        assert!(draw(&fill, away).is_none());
    }

    #[test]
    fn a_mm_mesh_fills_by_its_rule_and_leaves_its_holes_out() {
        let pt = |p: &Pos2| kurbo::Point::new(f64::from(p.x), f64::from(p.y));
        let ring = |r: Vec<Pos2>| r.iter().map(pt).collect::<Vec<_>>();
        let frame = [ring(square(0.0, 0.0, 30.0)), ring(square(10.0, 10.0, 10.0))];
        let frame: Vec<&[kurbo::Point]> = frame.iter().map(|r| &r[..]).collect();
        for (rule, want) in [(FillRule::EvenOdd, 800.0), (FillRule::NonZero, 900.0)] {
            let shape = (rule, frame.clone());
            let m = mm_fill_mesh(&shape, &mut FillBudget::unlimited()).unwrap();
            assert!((tri_area(&m) - want).abs() < 1e-3);
            assert!(m.vertices.iter().all(|v| v.color == Color32::WHITE));
        }
        // A hole beside the shape's own, and one across that: turned around.
        let shape = (FillRule::EvenOdd, frame);
        let holes = [square(2.0, 2.0, 5.0), square(5.0, 12.0, 10.0)];
        let holes = holes.map(ring);
        let holes = [0, 1].map(|i: usize| (FillRule::EvenOdd, vec![&holes[i][..]]));
        let m = area_mesh(
            &[&shape, &holes[0], &holes[1]],
            &mut FillBudget::unlimited(),
        )
        .unwrap();
        assert!((tri_area(&m) - (800.0 - 25.0 - 60.0 + 40.0)).abs() < 1e-3);
        assert!(m.vertices.iter().all(|v| v.color == Color32::WHITE));
    }

    #[test]
    fn a_fill_is_drawn_where_its_place_and_the_view_put_it() {
        let ctx = egui::Context::default();
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let view = CanvasView {
                offset: vec2(100.0, 50.0),
                px_per_mm: 2.0,
            };
            let mesh = fill_mesh(&[square(0.0, 0.0, 10.0)], FillRule::NonZero, Color32::WHITE);
            draw_material_fills(
                ui.painter(),
                &view,
                &[MaterialFill {
                    rgb: [0xD6, 0x28, 0x28],
                    alpha: 1.0,
                    bounds: mesh_bounds(&mesh),
                    mesh: std::sync::Arc::new(mesh),
                    place: kurbo::Affine::translate((5.0, 0.0)),
                }],
                &mut PaintedFills::default(),
            );
        });
        out.textures_delta.clear();
        let red = Color32::from_rgb(0xD6, 0x28, 0x28);
        let mesh = out
            .shapes
            .iter()
            .find_map(|c| match &c.shape {
                egui::Shape::Mesh(m) => Some(m.clone()),
                _ => None,
            })
            .expect("a mesh");
        assert!(mesh.vertices.iter().all(|v| v.color == red));
        let r = Rect::from_points(&mesh.vertices.iter().map(|v| v.pos).collect::<Vec<_>>());
        assert_eq!(r, Rect::from_min_max(pos2(110.0, 50.0), pos2(130.0, 70.0)));
    }

    #[test]
    fn a_wheel_page_zooms_like_its_lines() {
        let event = |unit| egui::Event::MouseWheel {
            unit,
            delta: vec2(0.0, 1.0),
            phase: egui::TouchPhase::Move,
            source: egui::MouseWheelSource::Wheel,
            modifiers: egui::Modifiers::NONE,
        };
        let zoom = |unit| match wheel_events(&[event(unit)])[0] {
            Wheel::Zoom(f) => f,
            Wheel::Pan(_) => panic!("panned"),
        };
        assert_eq!(zoom(egui::MouseWheelUnit::Line), WHEEL_ZOOM_PER_LINE);
        let page = WHEEL_ZOOM_PER_LINE.powf(WHEEL_LINES_PER_PAGE);
        assert!((zoom(egui::MouseWheelUnit::Page) - page).abs() < 1e-4);
    }

    #[test]
    fn zoom_keeps_the_point_under_the_pointer() {
        let mut v = CanvasView {
            offset: vec2(10.0, 20.0),
            px_per_mm: 2.0,
        };
        let at = pos2(300.0, 200.0);
        let before = v.screen_to_mm(at);
        v.zoom_about(at, 1.7);
        assert!((v.screen_to_mm(at) - before).hypot() < 1e-3);
        assert!((v.px_per_mm - 3.4).abs() < 1e-6);
    }

    #[test]
    fn fit_centres_the_rect() {
        let v = CanvasView::fit(
            kurbo::Rect::new(0.0, 0.0, 100.0, 50.0),
            Rect::from_min_size(pos2(0.0, 0.0), vec2(400.0, 400.0)),
        );
        assert_eq!(v.px_per_mm, 4.0);
        assert_eq!(
            v.mm_to_screen(kurbo::Point::new(50.0, 25.0)),
            pos2(200.0, 200.0)
        );
    }

    #[test]
    fn corner_factor_projects_on_the_diagonal() {
        let a = kurbo::Point::new(0.0, 0.0);
        let c = kurbo::Point::new(50.0, 50.0);
        assert!((corner_factor(a, c, kurbo::Point::new(75.0, 75.0)) - 1.5).abs() < 1e-12);
        assert!((corner_factor(a, c, kurbo::Point::new(-10.0, -10.0)) - 0.01).abs() < 1e-12);
    }

    #[test]
    fn handles_face_their_opposites() {
        assert_eq!(
            (0..8).map(opposite).collect::<Vec<_>>(),
            [2, 3, 0, 1, 6, 7, 4, 5]
        );
        for i in 0..8 {
            assert!(!ANCHORS[opposite(i)].is_empty());
        }
    }

    #[test]
    fn a_stretch_follows_keep_aspect_and_the_handle() {
        let b = kurbo::Rect::new(0.0, 0.0, 40.0, 20.0);
        let p = kurbo::Point::new(60.0, 30.0);
        // Bottom-right corner, free: both sides follow the pointer.
        let s = stretch(b, 2, p, false, false);
        assert_eq!((s.fx, s.fy, s.anchor_name), (1.5, 1.5, "top_left"));
        let s = stretch(b, 2, kurbo::Point::new(60.0, 20.0), false, false);
        assert_eq!((s.fx, s.fy), (1.5, 1.0));
        // The right side, free: only the width.
        let s = stretch(b, 5, kurbo::Point::new(80.0, 99.0), false, false);
        assert_eq!((s.fx, s.fy, s.anchor_name), (2.0, 1.0, "left"));
        // The right side, kept: both, about the middle of the left side.
        let s = stretch(b, 5, kurbo::Point::new(80.0, 99.0), true, false);
        assert_eq!((s.fx, s.fy), (2.0, 2.0));
        assert_eq!(s.apply(b), kurbo::Rect::new(0.0, -10.0, 80.0, 30.0));
        // From the centre: the half-size grows to the pointer.
        let s = stretch(b, 5, kurbo::Point::new(40.0, 10.0), false, true);
        assert_eq!((s.fx, s.anchor_name), (1.0, "center"));
        let s = stretch(b, 5, kurbo::Point::new(60.0, 10.0), false, true);
        assert_eq!(s.apply(b), kurbo::Rect::new(-20.0, 0.0, 60.0, 20.0));
        // Past the fixed side it does not mirror.
        let s = stretch(b, 5, kurbo::Point::new(-30.0, 10.0), false, false);
        assert_eq!(s.fx, MIN_FACTOR);
    }

    #[test]
    fn the_distance_to_a_segment_is_to_its_nearest_point() {
        let a = kurbo::Point::new(0.0, 0.0);
        let b = kurbo::Point::new(10.0, 0.0);
        assert_eq!(segment_distance(kurbo::Point::new(5.0, 3.0), a, b), 3.0);
        assert_eq!(segment_distance(kurbo::Point::new(13.0, 4.0), a, b), 5.0);
        assert_eq!(segment_distance(kurbo::Point::new(3.0, 4.0), a, a), 5.0);
    }

    #[test]
    fn a_turn_grows_clockwise_on_screen() {
        let o = kurbo::Point::new(0.0, 0.0);
        let right = kurbo::Point::new(10.0, 0.0);
        let below = kurbo::Point::new(0.0, 10.0);
        // From the right of the pivot to below it is a quarter turn
        // clockwise with y down.
        assert!((rotate_delta(o, right, below, None, false) - 90.0).abs() < 1e-9);
        assert!((rotate_delta(o, below, right, None, false) + 90.0).abs() < 1e-9);
        // Past half a turn it goes the short way.
        let up_left = kurbo::Point::new(-10.0, -1.0);
        assert!(rotate_delta(o, right, up_left, None, false) < 0.0);
    }

    #[test]
    fn shift_snaps_the_angle_of_one_and_the_turn_of_several() {
        let o = kurbo::Point::new(0.0, 0.0);
        let at = |deg: f64| {
            let r = deg.to_radians();
            kurbo::Point::new(r.cos() * 10.0, r.sin() * 10.0)
        };
        let start = at(0.0);
        // One object at 10 degrees, turned 52: 62 snaps to 60.
        assert!((rotate_delta(o, start, at(52.0), Some(10.0), true) - 50.0).abs() < 1e-9);
        // Several: the turn itself snaps, 52 to 45.
        assert!((rotate_delta(o, start, at(52.0), None, true) - 45.0).abs() < 1e-9);
        // Without Shift nothing snaps.
        assert!((rotate_delta(o, start, at(52.0), Some(10.0), false) - 52.0).abs() < 1e-9);
    }

    #[test]
    fn angles_are_shown_in_0_to_360() {
        assert_eq!(normalise_deg(-30.0), 330.0);
        assert_eq!(normalise_deg(360.0), 0.0);
        assert_eq!(normalise_deg(359.999), 0.0);
        assert_eq!(normalise_deg(-0.0).to_string(), "0");
        assert_eq!(common_angle([10.0, 10.0].into_iter()), Some(10.0));
        assert_eq!(common_angle([0.0, 359.999_999_9].into_iter()), Some(0.0));
        assert_eq!(common_angle([10.0, 20.0].into_iter()), None);
        assert_eq!(common_angle(std::iter::empty()), None);
    }

    #[test]
    fn the_pointer_looks_like_what_a_drag_does() {
        let cmd = help::drag_modifiers(help::Os::CURRENT, PrepareKey::RotateOnCorner);
        let none = egui::Modifiers::NONE;
        assert_eq!(look(Hit::Rotate(2), none), Look::Rotate);
        assert_eq!(look(Hit::Handle(2), none), Look::Resize(2));
        assert_eq!(look(Hit::Handle(2), cmd), Look::Rotate);
        // A side handle never rotates.
        assert_eq!(look(Hit::Handle(5), cmd), Look::Resize(5));
        assert_eq!(look(Hit::Object(1), cmd), Look::Plain);
    }
}
