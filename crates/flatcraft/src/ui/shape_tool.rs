//! The shape tools: Line, Rectangle, Ellipse, Polygon, Star and Heart.
//! The Shapes split button starts the one used last; its chevron lists
//! all six. The last one is kept in the preferences (`tool_cards`, under
//! [`LAST_KEY`]), so the button shows it again after a restart.
//!
//! With a tool on, a drag on the mat draws the shape's box from the press
//! point (Shift keeps it regular, Alt grows it from the centre) and a
//! click drops a 50 mm one. The free corner snaps as a drawn box does
//! (`flatcraft_engine::snapping::snap_corner`), a line's free end as a
//! point. A selected line on its own has a handle on each end.

use std::collections::BTreeMap;

use egui::{Color32, Pos2, Stroke, Ui};
use flatcraft_core::basic_shape::{
    BasicKind, BasicShape, DEFAULT_DEPTH, DEFAULT_POINTS, DEFAULT_SIDES, regular_aspect,
};
use kurbo::{Point, Rect, Vec2};
use serde_json::json;

use super::Action;
use super::canvas::CanvasView;
use super::help::{self, PrepareKey};
use super::icons::Icon;
use super::inspector::tool_card::Values;
use super::prepare::{Drag, ObjView, PrepareState, Snapshot};
use super::theme::Tokens;

/// A press that moves farther than this, in points, is a drag: it draws
/// the shape's box. Less is a click, which drops a 50 mm shape.
pub const DRAG_PX: f32 = 4.0;

/// The steps Shift turns a line in, in degrees.
pub const LINE_SNAP_DEG: f64 = 45.0;

/// The hover card of an end handle of a selected line.
pub const END_TITLE: &str = "End handle";
pub const END_CARD: &str = "Drag to move this end of the line. Its length and angle follow. Shift keeps it in 45 degree steps.";

/// How closely the outline of a shape being drawn follows its curves, mm.
const PREVIEW_TOLERANCE_MM: f64 = 0.05;

/// The key of the last used shape in `Preferences::tool_cards`.
pub const LAST_KEY: &str = "shapes last";

/// The hover card of the Shapes button.
pub const SHAPES_CARD: &str = "Draw a shape: a line, rectangle, ellipse, polygon, star or heart. The button starts the one you used last, the arrow shows all six. Shapes stay editable: change their size, corners or points any time.";

/// The hover card of the chevron of the Shapes button.
pub const SHAPES_MENU_CARD: &str = "All six shapes, with their keys. Pick one to draw it.";

pub const LINE_CARD: &str = "Draw a straight line. It starts as a fold line: short cuts with gaps, so the paper bends right there, like the crease of a card. To cut it through, set its Line style to Solid in the Lines section. Shift keeps it in 45 degree steps.";
pub const RECTANGLE_CARD: &str = "Draw a rectangle. Shift makes a square, Alt draws it from the centre. Corner radius rounds it off.";
pub const ELLIPSE_CARD: &str =
    "Draw an ellipse. Shift makes a circle, Alt draws it from the centre.";
pub const POLYGON_CARD: &str = "Draw a polygon with 3 to 12 sides: a triangle, a hexagon, a stop sign. Shift keeps it regular.";
pub const STAR_CARD: &str = "Draw a star with 3 to 20 points. Depth sets how far the points reach in. Shift keeps it regular. Twinkle, twinkle.";
pub const HEART_CARD: &str =
    "Draw a heart. Shift keeps it in a square box. Made with love, cut with a blade.";

/// The icon of a shape kind.
pub const fn icon(kind: BasicKind) -> Icon {
    match kind {
        BasicKind::Line => Icon::Line,
        BasicKind::Rectangle => Icon::Rectangle,
        BasicKind::Ellipse => Icon::Ellipse,
        BasicKind::Polygon => Icon::Polygon,
        BasicKind::Star => Icon::Star,
        BasicKind::Heart => Icon::Heart,
    }
}

/// The accessible name of the main part of the Shapes split button, which
/// shows the shape `last`: "Shapes: Rectangle".
pub fn main_name(last: BasicKind) -> String {
    format!("Shapes: {}", last.name())
}

/// A shape being drawn with a shape tool.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The document it is drawn in.
    pub doc_id: u64,
    /// The kind of shape the tool draws.
    pub kind: BasicKind,
    /// Where the primary button went down on the mat, as pressed (not
    /// snapped), while it is held: the anchor of the box being drawn.
    pub press: Option<Point>,
}

/// The name of a shape of `kind` in a sentence, with its article: "a
/// rectangle", "an ellipse".
fn a_name(kind: BasicKind) -> &'static str {
    match kind {
        BasicKind::Line => "a line",
        BasicKind::Rectangle => "a rectangle",
        BasicKind::Ellipse => "an ellipse",
        BasicKind::Polygon => "a polygon",
        BasicKind::Star => "a star",
        BasicKind::Heart => "a heart",
    }
}

/// The one line the canvas shows while the tool of `kind` is on.
pub fn hint(kind: BasicKind) -> String {
    if kind == BasicKind::Line {
        return "Drag to draw a line. Shift: 45 degree steps. A click drops a 50 mm one. Esc: back to selecting.".to_string();
    }
    let regular = match kind {
        BasicKind::Rectangle => "a square",
        BasicKind::Ellipse => "a circle",
        BasicKind::Heart => "a square box",
        _ => "regular",
    };
    format!(
        "Drag to draw {}. Shift: {regular}. Alt: from the centre. A click drops a 50 mm one. Esc: back to selecting.",
        a_name(kind)
    )
}

/// Width divided by height of the regular shape a new `kind` gets: a
/// polygon and a star with their default sides, points and depth.
fn aspect(kind: BasicKind) -> f64 {
    let n = match kind {
        BasicKind::Star => DEFAULT_POINTS,
        _ => DEFAULT_SIDES,
    };
    regular_aspect(kind, n, DEFAULT_DEPTH)
}

/// The box a drag from `anchor` to `end` draws for a closed `kind`, in mat
/// mm. With `regular` the box has the regular shape's aspect: its width
/// is `max(|dx|, |dy| * aspect)`, its height `width / aspect`, on the
/// drag's side of the anchor. With `centre` the anchor is the box's
/// centre and `end` one of its corners.
pub fn box_of(kind: BasicKind, anchor: Point, end: Point, regular: bool, centre: bool) -> Rect {
    let d = end - anchor;
    let (mut w, mut h) = (d.x.abs(), d.y.abs());
    if regular {
        let a = aspect(kind);
        w = w.max(h * a);
        h = w / a;
    }
    let side = |v: f64| if v < 0.0 { -1.0 } else { 1.0 };
    let corner = anchor + Vec2::new(side(d.x) * w, side(d.y) * h);
    if centre {
        Rect::from_points(anchor - (corner - anchor), corner)
    } else {
        Rect::from_points(anchor, corner)
    }
}

/// `end` turned about `from` to the nearest multiple of
/// [`LINE_SNAP_DEG`], as far from `from` as it was.
fn stepped(from: Point, end: Point) -> Point {
    let v = end - from;
    let step = LINE_SNAP_DEG.to_radians();
    let angle = (v.atan2() / step).round() * step;
    from + Vec2::from_angle(angle) * v.hypot()
}

/// The line a drag from `anchor` to `end` draws: its centre on the mat,
/// its length and its turn in degrees (clockwise on screen, 0 to 360).
/// With `step45` the end turns in [`LINE_SNAP_DEG`] steps.
pub fn line_of(anchor: Point, end: Point, step45: bool) -> (Point, f64, f64) {
    let end = if step45 { stepped(anchor, end) } else { end };
    let d = end - anchor;
    let rotation = d.y.atan2(d.x).to_degrees().rem_euclid(360.0);
    (anchor.midpoint(end), d.hypot(), rotation)
}

/// The corner of `r` on the drag's side of `anchor`: the free corner a
/// drag to `end` moves.
fn free_corner(r: Rect, anchor: Point, end: Point) -> Point {
    Point::new(
        if end.x < anchor.x { r.x0 } else { r.x1 },
        if end.y < anchor.y { r.y0 } else { r.y1 },
    )
}

/// Where the free end of the shape being drawn from `anchor` lands for
/// the pointer at `raw`: a line's end with Shift in 45 degree steps, else
/// snapped as a point; a box's free corner snapped as a drawn box's
/// (half sizes from the centre). Ctrl places freely. Writes this frame's
/// snap lines.
fn free_end(
    snap: &Snapshot,
    st: &mut PrepareState,
    kind: BasicKind,
    anchor: Point,
    raw: Point,
    mods: egui::Modifiers,
) -> Point {
    let regular = help::held(mods, PrepareKey::DrawRegular);
    if kind == BasicKind::Line {
        if regular {
            st.snap_matches.clear();
            return stepped(anchor, raw);
        }
        return super::canvas_snap::snap_free_point(snap, st, raw, &[], mods);
    }
    let centre = help::held(mods, PrepareKey::DrawFromCentre);
    let corner = free_corner(box_of(kind, anchor, raw, regular, centre), anchor, raw);
    super::canvas_snap::snap_free_corner(snap, st, anchor, corner, centre, &[], mods)
}

/// The command that draws the shape of `d` from its press to `end` (the
/// free end, snapped already), with Shift and Alt as `mods` hold them.
/// `None` without a press, or for another document.
pub fn finish_action(
    snap: &Snapshot,
    d: &Drawing,
    end: Point,
    mods: egui::Modifiers,
) -> Option<Action> {
    let anchor = d.press?;
    if d.doc_id != snap.doc_id {
        return None;
    }
    let regular = help::held(mods, PrepareKey::DrawRegular);
    let params = if d.kind == BasicKind::Line {
        let (c, length, rotation) = line_of(anchor, end, regular);
        json!({
            "kind": "line",
            "center_mm": [c.x, c.y],
            "rotation_deg": rotation,
            "settings": { "length_mm": length },
        })
    } else {
        let centre = help::held(mods, PrepareKey::DrawFromCentre);
        let r = box_of(d.kind, anchor, end, regular, centre);
        let c = r.center();
        json!({
            "kind": d.kind.key(),
            "center_mm": [c.x, c.y],
            "settings": { "width_mm": r.width(), "height_mm": r.height() },
        })
    };
    Some(Action::run(snap.doc_id, "object.add_basic_shape", params))
}

/// The command a click at `at` sends: a shape of `kind` at its default
/// size (50 mm, a polygon or star as high as its regular shape, a line
/// 50 mm across) centred on the click.
pub fn click_action(snap: &Snapshot, kind: BasicKind, at: Point) -> Action {
    Action::run(
        snap.doc_id,
        "object.add_basic_shape",
        json!({ "kind": kind.key(), "center_mm": [at.x, at.y] }),
    )
}

/// The shape used last, as the preferences keep it (JSON text, as every
/// card value); a rectangle when there is none.
pub fn last_kind(cards: &BTreeMap<String, String>) -> BasicKind {
    cards
        .get(LAST_KEY)
        .and_then(|v| serde_json::from_str(v).ok())
        .unwrap_or(BasicKind::Rectangle)
}

/// Starts the tool of `kind` and remembers it as the last used shape. The
/// Text tool, the Bridge tool, a waiting frame tool and the keep picker
/// end, so only one tool owns the pointer.
pub fn start(st: &mut PrepareState, snap: &Snapshot, kind: BasicKind, actions: &mut Vec<Action>) {
    super::text_edit::end_tool(st);
    super::handwriting::tool::leave(st);
    super::bridge_tool::end(st);
    st.frame_tool = None;
    st.keep_pick = None;
    st.shape_tool = Some(Drawing {
        doc_id: snap.doc_id,
        kind,
        press: None,
    });
    if kind != snap.shapes_last {
        let mut v = Values::new();
        v.insert(LAST_KEY.to_string(), json!(kind.key()));
        actions.push(Action::RememberCards(v));
    }
}

/// Leaves the shape tool: the canvas goes back to selecting.
pub fn end(st: &mut PrepareState) {
    st.shape_tool = None;
}

/// Esc: drops a shape being drawn, or leaves the tool when there is none.
pub fn escape(st: &mut PrepareState) {
    match st.shape_tool.as_mut() {
        Some(d) if d.press.is_some() => {
            d.press = None;
            super::canvas_snap::forget(st);
        }
        Some(_) => end(st),
        None => {}
    }
}

/// A shape is being drawn: the button is held with a shape tool on. Its
/// snap targets stay for the whole drag.
pub fn drawing(st: &PrepareState) -> bool {
    st.shape_tool.as_ref().is_some_and(|d| d.press.is_some())
}

/// The pointer while a shape tool is on: the crosshair over the canvas.
/// A press and drag of more than [`DRAG_PX`] draws the shape on release,
/// a click drops a 50 mm one. The tool stays on for the next. Nothing
/// else on the canvas takes the pointer meanwhile.
pub fn tool_pointer(
    ui: &mut Ui,
    resp: &egui::Response,
    snap: &Snapshot,
    st: &mut PrepareState,
    view: &CanvasView,
    actions: &mut Vec<Action>,
) {
    if resp.hovered() {
        ui.ctx().set_cursor_icon(egui::CursorIcon::Crosshair);
    }
    let Some(d) = st.shape_tool.as_mut() else {
        return;
    };
    // Another document: a press held in the last one goes.
    if d.doc_id != snap.doc_id {
        d.doc_id = snap.doc_id;
        d.press = None;
    }
    let (pressed, released, at, mods) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_released(),
            i.pointer.interact_pos(),
            i.modifiers,
        )
    });
    if pressed
        && resp.contains_pointer()
        && let Some(p) = at
    {
        d.press = Some(view.screen_to_mm(p));
        return;
    }
    if !released {
        return;
    }
    let (Some(press), Some(at)) = (d.press.take(), at) else {
        return;
    };
    let drawn = Drawing {
        press: Some(press),
        ..d.clone()
    };
    let action = if view.mm_to_screen(press).distance(at) > DRAG_PX {
        let end = free_end(snap, st, drawn.kind, press, view.screen_to_mm(at), mods);
        finish_action(snap, &drawn, end, mods)
    } else {
        Some(click_action(snap, drawn.kind, press))
    };
    super::canvas_snap::forget(st);
    actions.extend(action);
}

/// The free end of the shape being drawn for the pointer now, snapped as
/// the release would snap it (writes this frame's snap lines). `None`
/// without a press held or off the canvas.
pub fn pointer_end(
    ui: &Ui,
    snap: &Snapshot,
    st: &mut PrepareState,
    view: &CanvasView,
) -> Option<Point> {
    let (hover, mods) = ui.input(|i| (i.pointer.hover_pos(), i.modifiers));
    let d = st.shape_tool.as_ref()?;
    let (kind, anchor) = (d.kind, d.press?);
    let at = hover.filter(|p| st.canvas_rect.contains(*p))?;
    Some(free_end(
        snap,
        st,
        kind,
        anchor,
        view.screen_to_mm(at),
        mods,
    ))
}

/// The outline of the shape a drag of `d` to `end` draws (mat mm, one
/// polyline per path) and its box.
fn outline(d: &Drawing, end: Point, mods: egui::Modifiers) -> Option<(Vec<Vec<Point>>, Rect)> {
    let anchor = d.press?;
    let regular = help::held(mods, PrepareKey::DrawRegular);
    if d.kind == BasicKind::Line {
        let e = if regular { stepped(anchor, end) } else { end };
        return Some((vec![vec![anchor, e]], Rect::from_points(anchor, e)));
    }
    let centre = help::held(mods, PrepareKey::DrawFromCentre);
    let r = box_of(d.kind, anchor, end, regular, centre);
    if r.width() < 1e-6 || r.height() < 1e-6 {
        let line = vec![Point::new(r.x0, r.y0), Point::new(r.x1, r.y1)];
        return Some((vec![line], r));
    }
    let place = kurbo::Affine::translate(r.center().to_vec2());
    let mut lines: Vec<Vec<Point>> = Vec::new();
    for p in flatcraft_engine::basic_shape::paths(&BasicShape::new(d.kind, r.width(), r.height())) {
        let mut start = Point::ZERO;
        kurbo::flatten(place * p.path, PREVIEW_TOLERANCE_MM, |el| match el {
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
    Some((lines, r))
}

/// Draws the shape being drawn by `d` with its free end at `end`: its
/// live outline in the active step's colour, and what the free end
/// snapped to.
#[allow(clippy::too_many_arguments)]
pub fn draw(
    painter: &egui::Painter,
    snap: &Snapshot,
    st: &PrepareState,
    view: &CanvasView,
    d: &Drawing,
    end: Point,
    mods: egui::Modifiers,
    mat_rgb: [u8; 3],
    contrast: Color32,
    t: &Tokens,
) {
    let Some((lines, r)) = outline(d, end, mods) else {
        return;
    };
    let colour = super::canvas::step_rgb(t, snap.step_colour(snap.active_step.0), mat_rgb);
    let stroke = Stroke::new(super::canvas::SELECTION_STROKE, colour);
    for l in lines {
        let pts: Vec<Pos2> = l.into_iter().map(|p| view.mm_to_screen(p)).collect();
        painter.add(super::lines::line(pts, false, stroke));
    }
    super::canvas_snap::draw_for(painter, view, snap, st, r, mat_rgb, contrast);
}

/// The tool's hint at the canvas's top left (where the Text and Bridge
/// tools show theirs).
pub fn draw_hint(painter: &egui::Painter, rect: egui::Rect, kind: BasicKind, t: &Tokens) {
    painter.text(
        rect.left_top() + egui::Vec2::splat(super::canvas::RULER + super::metrics::SPACE_8),
        egui::Align2::LEFT_TOP,
        hint(kind),
        super::fonts::medium(super::metrics::TEXT_SECONDARY),
        t.text,
    );
}

/// The two ends of the line `o` on the mat, in the order `ends_mm` takes
/// them. Both at its centre for any other object.
pub fn line_ends(o: &ObjView) -> [Point; 2] {
    let half = match o.basic_shape {
        Some(BasicShape::Line { length_mm }) => length_mm / 2.0,
        _ => 0.0,
    };
    let placed = o.transform.affine(o.local_bounds);
    [
        placed * Point::new(-half, 0.0),
        placed * Point::new(half, 0.0),
    ]
}

/// The ends of the line `o`, with the one an end handle drag `drag` moves
/// where the drag has it.
pub fn ends_now(o: &ObjView, drag: Option<&Drag>) -> [Point; 2] {
    let mut ends = line_ends(o);
    if let Some(Drag::LineEnd {
        id, which, current, ..
    }) = drag
        && *id == o.id
        && let Some(e) = ends.get_mut(*which)
    {
        *e = *current;
    }
    ends
}

/// What an end handle drag does to the line `o` so far: the affine that
/// takes its ends to where the drag has them (a turn, a stretch along
/// the line and a move). `None` for any other drag or object.
pub fn end_affine(o: &ObjView, drag: Option<&Drag>) -> Option<kurbo::Affine> {
    if !matches!(drag, Some(Drag::LineEnd { id, .. }) if *id == o.id) {
        return None;
    }
    let [a0, b0] = line_ends(o);
    let [a1, b1] = ends_now(o, drag);
    let (v0, v1) = (b0 - a0, b1 - a1);
    let l0 = v0.hypot();
    if l0 < 1e-9 {
        return None;
    }
    Some(
        kurbo::Affine::translate(a1.to_vec2())
            * kurbo::Affine::rotate(v1.atan2() - v0.atan2())
            * kurbo::Affine::scale(v1.hypot() / l0)
            * kurbo::Affine::translate(-a0.to_vec2()),
    )
}

/// Where the end an end handle drag moves lands for the pointer at `raw`
/// (mm): with Shift in 45 degree steps about the other end, else snapped
/// as a point (the line itself no target). Ctrl places freely.
pub fn drag_end(
    snap: &Snapshot,
    st: &mut PrepareState,
    raw: Point,
    mods: egui::Modifiers,
) -> Option<Point> {
    let Some(Drag::LineEnd { id, which, .. }) = st.drag else {
        return None;
    };
    let o = snap.object(id)?;
    let other = line_ends(o)[1 - which.min(1)];
    if help::held(mods, PrepareKey::DrawRegular) {
        st.snap_matches.clear();
        return Some(stepped(other, raw));
    }
    Some(super::canvas_snap::snap_free_point(
        snap,
        st,
        raw,
        &[id],
        mods,
    ))
}

/// The `object.set_basic_shape` an end handle drag of line `id` sends:
/// end `which` (0 or 1) at `raw`, with Shift in 45 degree steps about the
/// other end, which stays. One undo step.
pub fn end_drag_action(
    snap: &Snapshot,
    id: u64,
    which: usize,
    raw: Point,
    mods: egui::Modifiers,
) -> Action {
    let which = which.min(1);
    let mut ends = snap.object(id).map_or([raw; 2], line_ends);
    let other = ends[1 - which];
    ends[which] = if help::held(mods, PrepareKey::DrawRegular) {
        stepped(other, raw)
    } else {
        raw
    };
    Action::run(
        snap.doc_id,
        "object.set_basic_shape",
        json!({ "id": id, "ends_mm": [[ends[0].x, ends[0].y], [ends[1].x, ends[1].y]] }),
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_kind_falls_back_to_the_rectangle() {
        let mut cards = BTreeMap::new();
        assert_eq!(last_kind(&cards), BasicKind::Rectangle);
        cards.insert(LAST_KEY.to_string(), "\"star\"".to_string());
        assert_eq!(last_kind(&cards), BasicKind::Star);
        for broken in ["star", "\"warp drive\"", "42", ""] {
            cards.insert(LAST_KEY.to_string(), broken.to_string());
            assert_eq!(last_kind(&cards), BasicKind::Rectangle, "{broken}");
        }
    }
}
