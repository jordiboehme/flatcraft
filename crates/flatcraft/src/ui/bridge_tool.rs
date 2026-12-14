//! The Bridge tool: a drag on the mat draws a straight bridge, clicks add
//! the corners of a bent one and Enter or a double-click ends it. Points
//! snap like a move does (Ctrl places freely), and Shift turns each new
//! segment in 15 degree steps. While drawing, the band shows where it
//! would hold: the used spans filled, the rest as a dashed outline. The
//! spans are worked out against the waste the preview worker made
//! (`super::bridge_preview`), never against a cut built in the frame.

use egui::{Color32, Pos2, Stroke, Ui};
use flatcraft_core::bridge::{DEFAULT_WIDTH_MM, MAX_POINTS, WIDTH_MM};
use flatcraft_core::document::KeepMode;
use flatcraft_engine::bridge::span::{self, Waste};
use flatcraft_engine::cutgeom::Contour;
use kurbo::{Point, Vec2};
use serde_json::json;

use super::Action;
use super::canvas::{CanvasView, SNAP_DEG};
use super::help::{self, PrepareKey};
use super::prepare::{Drag, ObjView, PrepareState, Snapshot};
use super::theme::Tokens;

/// The hover card of the Bridge button.
pub const BRIDGE_CARD: &str = "Draw a bridge: a strip that holds a part to the sheet, like the middle of an O in a stencil, or joins cut-out letters into one piece. It only shows up where it crosses waste, so it does no harm to draw it a little long.";

/// The hover card of Auto bridges.
pub const AUTO_BRIDGES_CARD: &str = "Finds every part of the selected stencils or pieces that would fall out, and adds bridges to hold them, with a live preview. Choose the width, the direction and one or two bridges per part. Nothing selected: it looks at the whole project.";

/// The card of "Auto bridges..." beside a "Parts that fall out" note,
/// which opens Auto bridges on the objects of that note only.
pub const HINT_AUTO_BRIDGES_CARD: &str = "Opens Auto bridges on the object this note is about, with a live preview of its bridges on the canvas. Choose the width, the direction and one or two bridges per part before you press OK. Use it when you want to see and tune the bridges before they go in.";

/// The one line the canvas shows while the Bridge tool is on.
pub const HINT: &str = "Drag across a cut to draw a bridge. Click points for a bent one, Enter to finish. Shift: 15 degree steps. Esc: back to selecting.";

/// The hint once a line has all its points.
pub const FULL: &str = "A bridge has at most 32 points.";

/// The key of the width for new bridges in `Preferences::tool_cards`.
pub const WIDTH_KEY: &str = "object.add_bridge width_mm";

/// The hover card of a point handle of a selected bridge.
pub const POINT_TITLE: &str = "Point handle";
pub const POINT_CARD: &str = "Drag to move this point of the bridge. It snaps like a move does (Ctrl places it freely), and Shift turns its segment in 15 degree steps. One step to undo.";

/// A press that moves farther than this, in points, is a drag: it draws a
/// straight bridge.
const DRAG_PX: f32 = 4.0;

/// The dashes of the band's outline, in points.
const DASH: f32 = 4.0;
const GAP: f32 = 3.0;

/// How strong the fill of a used span is.
const USED_ALPHA: f32 = 0.35;
/// How strong the bridges Auto bridges replaces are drawn while its card
/// is open.
const REPLACED_ALPHA: f32 = 0.3;

/// A line being drawn with the Bridge tool, in mat mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Drawing {
    /// The document it is drawn in: another one drops the line.
    pub doc_id: u64,
    /// The corners placed so far (snapped).
    pub points: Vec<Point>,
    /// Where the primary button went down on the mat, as pressed (not
    /// snapped), while it is held.
    pub press: Option<Point>,
}

impl Drawing {
    fn new(doc_id: u64) -> Self {
        Self {
            doc_id,
            points: Vec::new(),
            press: None,
        }
    }

    /// A line is in progress: a point placed, or a press held.
    pub fn in_progress(&self) -> bool {
        !self.points.is_empty() || self.press.is_some()
    }
}

/// Starts the Bridge tool. The Text tool, a shape tool, a waiting frame
/// tool and the keep picker end, so only one tool owns the pointer.
pub fn start(st: &mut PrepareState) {
    super::text_edit::end_tool(st);
    super::shape_tool::end(st);
    st.frame_tool = None;
    st.keep_pick = None;
    if st.bridge_tool.is_none() {
        st.bridge_tool = Some(Drawing::new(0));
    }
}

/// Leaves the Bridge tool: the canvas goes back to selecting.
pub fn end(st: &mut PrepareState) {
    st.bridge_tool = None;
}

/// The width new bridges get: the one stored in the preferences, else
/// [`DEFAULT_WIDTH_MM`].
pub fn width_from_prefs(cards: &std::collections::BTreeMap<String, String>) -> f64 {
    cards
        .get(WIDTH_KEY)
        .and_then(|v| v.trim().parse::<f64>().ok())
        .filter(|w| WIDTH_MM.contains(w))
        .unwrap_or(DEFAULT_WIDTH_MM)
}

/// Whether Auto bridges has something to work on among `ids` (or, with
/// none, among the visible objects): an object kept as Stencil or Pieces.
pub fn has_bridgeable(snap: &Snapshot, ids: &[u64]) -> bool {
    let fits = |o: &ObjView| {
        o.bridge.is_none()
            && !o.is_pattern()
            && matches!(o.keep, KeepMode::Stencil | KeepMode::Pieces)
    };
    if ids.is_empty() {
        snap.objects.iter().filter(|o| o.visible).any(fits)
    } else {
        ids.iter()
            .flat_map(|u| snap.leaves_of(*u))
            .filter_map(|l| snap.object(l))
            .any(fits)
    }
}

/// Where a point the person points at lands: with Shift, on the ray from
/// `from` at the nearest multiple of [`SNAP_DEG`], as far away as the
/// pointer; else snapped as a move snaps, unless snapping is off or held
/// off.
/// The objects of `dragged` are no snap targets (a point of a bridge
/// never snaps to its own band).
pub(super) fn place(
    snap: &Snapshot,
    st: &mut PrepareState,
    raw: Point,
    from: Option<Point>,
    mods: egui::Modifiers,
    dragged: &[u64],
) -> Point {
    if let Some(f) = from
        && help::held(mods, PrepareKey::SnapAngle)
    {
        let v = raw - f;
        let step = SNAP_DEG.to_radians();
        let angle = (v.atan2() / step).round() * step;
        return f + Vec2::from_angle(angle) * v.hypot();
    }
    if !super::canvas_snap::active(st, mods) {
        return raw;
    }
    let cache = super::canvas_snap::index(snap, st, dragged, false);
    let scene = super::canvas_snap::scene(
        &cache.index,
        &st.snapping,
        f64::from(st.view.px_per_mm),
        st.show_grid,
        snap.mat
            .as_ref()
            .map(|m| (m.grid.width_mm, m.grid.height_mm)),
    );
    raw + flatcraft_engine::snapping::snap_point(raw, &scene).offset()
}

/// The point under the pointer, placed as a click there would place it:
/// the free end of the segment being drawn. `None` off the canvas.
pub fn pointer_mm(
    ui: &Ui,
    snap: &Snapshot,
    st: &mut PrepareState,
    view: &CanvasView,
) -> Option<Point> {
    let (hover, mods) = ui.input(|i| (i.pointer.hover_pos(), i.modifiers));
    let at = hover.filter(|p| st.canvas_rect.contains(*p))?;
    let d = st.bridge_tool.as_ref()?;
    let from = d.points.last().copied().or(d.press);
    Some(place(snap, st, view.screen_to_mm(at), from, mods, &[]))
}

/// Adds `p` to the line, unless it is where the last point is or the line
/// is full.
fn add_point(d: &mut Drawing, p: Point) {
    let same = d.points.last().is_some_and(|l| l.distance(p) < 1e-9);
    if !same && d.points.len() < MAX_POINTS {
        d.points.push(p);
    }
}

/// The command that makes the bridge of `d`: `None` for a line of fewer
/// than two points.
pub fn finish_action(snap: &Snapshot, d: &Drawing) -> Option<Action> {
    (d.points.len() >= 2).then(|| {
        let points: Vec<[f64; 2]> = d.points.iter().map(|p| [p.x, p.y]).collect();
        Action::run(
            snap.doc_id,
            "object.add_bridge",
            json!({ "points_mm": points, "width_mm": snap.bridge_width_mm }),
        )
    })
}

/// Ends the line being drawn: its bridge is made when it has two points
/// or more, and the tool stays on for the next one.
pub fn finish(snap: &Snapshot, st: &mut PrepareState, actions: &mut Vec<Action>) {
    let Some(d) = st.bridge_tool.as_mut() else {
        return;
    };
    if d.doc_id == snap.doc_id
        && let Some(a) = finish_action(snap, d)
    {
        actions.push(a);
    }
    d.points.clear();
    d.press = None;
}

/// Esc: drops a line in progress, or leaves the tool when there is none.
pub fn escape(st: &mut PrepareState) {
    match st.bridge_tool.as_mut() {
        Some(d) if d.in_progress() => {
            d.points.clear();
            d.press = None;
        }
        Some(_) => end(st),
        None => {}
    }
}

/// Undo with a line in progress in document `doc_id`: its last point
/// goes, and no command is undone. False when there is no such line.
pub fn undo_point(st: &mut PrepareState, doc_id: u64) -> bool {
    match st.bridge_tool.as_mut() {
        Some(d) if d.doc_id == doc_id && !d.points.is_empty() => {
            d.points.pop();
            true
        }
        _ => false,
    }
}

/// The pointer while the Bridge tool is on: the crosshair over the
/// canvas. A press and drag of more than [`DRAG_PX`] draws a straight
/// bridge on release; a click adds a corner, and a double-click ends the
/// line. Nothing else on the canvas takes the pointer meanwhile.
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
    let Some(d) = st.bridge_tool.as_mut() else {
        return;
    };
    // Another document: the line drawn in the last one goes.
    if d.doc_id != snap.doc_id {
        *d = Drawing::new(snap.doc_id);
    }
    let (pressed, released, double, at, mods) = ui.input(|i| {
        (
            i.pointer.primary_pressed(),
            i.pointer.primary_released(),
            i.pointer
                .button_double_clicked(egui::PointerButton::Primary),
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
    let last = d.points.last().copied();
    let raw = view.screen_to_mm(at);
    if last.is_none() && view.mm_to_screen(press).distance(at) > DRAG_PX {
        let a = place(snap, st, press, None, mods, &[]);
        let b = place(snap, st, raw, Some(a), mods, &[]);
        if let Some(d) = st.bridge_tool.as_mut() {
            add_point(d, a);
            add_point(d, b);
        }
        finish(snap, st, actions);
        return;
    }
    let p = place(snap, st, raw, last, mods, &[]);
    if let Some(d) = st.bridge_tool.as_mut() {
        add_point(d, p);
    }
    if double {
        finish(snap, st, actions);
    }
}

/// Draws the line being drawn as its band: the part so far and the
/// segment to the pointer at `hover`. With the worker's `waste` for this
/// document and revision, the used spans are filled in the accent colour
/// and the band is outlined dashed; without it, only the dashed outline.
pub fn draw(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    d: &Drawing,
    hover: Option<Point>,
    waste: Option<&Waste>,
    t: &Tokens,
) {
    // A press held with no corner yet is a drag: its line starts there.
    let mut line: Vec<[f64; 2]> = match (d.points.is_empty(), d.press) {
        (true, Some(p)) => vec![[p.x, p.y]],
        _ => d.points.iter().map(|p| [p.x, p.y]).collect(),
    };
    if let Some(h) = hover
        && !line.is_empty()
        && line.len() < MAX_POINTS
    {
        line.push([h.x, h.y]);
    }
    if line.len() < 2 {
        return;
    }
    let w = snap.bridge_width_mm;
    let band = span::band(&line, w);
    let spans = waste.map_or_else(Vec::new, |waste| span::spans(&line, &band, w, waste));
    let used: Vec<&[Contour]> = spans
        .iter()
        .filter(|s| s.used)
        .map(|s| s.area.as_slice())
        .collect();
    draw_band(painter, view, &band, &used, kurbo::Affine::IDENTITY, t);
}

/// Draws a bridge's `band` and its `used` spans (mat mm, placed by
/// `place`): the used spans filled in the accent colour, the band
/// outlined dashed.
pub(super) fn draw_band(
    painter: &egui::Painter,
    view: &CanvasView,
    band: &[Contour],
    used: &[&[Contour]],
    place: kurbo::Affine,
    t: &Tokens,
) {
    let ring = |c: &Contour| -> Vec<Pos2> {
        c.iter()
            .map(|p| view.mm_to_screen(place * Point::new(p[0], p[1])))
            .collect()
    };
    let fill = t.accent_prepare.gamma_multiply(USED_ALPHA);
    for area in used {
        let rings: Vec<Vec<Pos2>> = area.iter().map(ring).collect();
        painter.add(egui::Shape::mesh(fill_mesh(&rings, fill)));
    }
    let stroke = Stroke::new(1.0, t.text_dim);
    for c in band {
        let mut pts = ring(c);
        if let Some(first) = pts.first().copied() {
            pts.push(first);
        }
        painter.extend(egui::Shape::dashed_line(&pts, stroke, DASH, GAP));
    }
}

/// A mesh that fills `rings` with the non-zero rule: the area cut in
/// horizontal slabs at every corner's height, each slab in trapezoids
/// between the edges where the winding goes in and out. egui fills only
/// convex polygons, and a span can bend around a letter.
fn fill_mesh(rings: &[Vec<Pos2>], colour: Color32) -> egui::Mesh {
    let mut edges: Vec<(Pos2, Pos2, i32)> = Vec::new();
    for r in rings {
        for (i, a) in r.iter().enumerate() {
            let b = r[(i + 1) % r.len()];
            if a.y < b.y {
                edges.push((*a, b, 1));
            } else if a.y > b.y {
                edges.push((b, *a, -1));
            }
        }
    }
    let mut ys: Vec<f32> = rings.iter().flatten().map(|p| p.y).collect();
    ys.sort_by(f32::total_cmp);
    ys.dedup();
    let x_at = |(a, b, _): &(Pos2, Pos2, i32), y: f32| a.x + (b.x - a.x) * (y - a.y) / (b.y - a.y);
    let mut mesh = egui::Mesh::default();
    for slab in ys.windows(2) {
        let (y0, y1) = (slab[0], slab[1]);
        let mid = (y0 + y1) / 2.0;
        let mut cross: Vec<(f32, &(Pos2, Pos2, i32))> = edges
            .iter()
            .filter(|e| e.0.y <= mid && mid < e.1.y)
            .map(|e| (x_at(e, mid), e))
            .collect();
        cross.sort_by(|a, b| a.0.total_cmp(&b.0));
        let mut winding = 0;
        let mut start: Option<&(Pos2, Pos2, i32)> = None;
        for (_, e) in cross {
            let before = winding;
            winding += e.2;
            if before == 0 {
                start = Some(e);
            } else if winding == 0
                && let Some(s) = start.take()
            {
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
            }
        }
    }
    mesh
}

/// The points of the bridge `o` on the mat, with the point a handle drag
/// `drag` moves where the drag has it.
pub fn points_now(o: &ObjView, drag: Option<&Drag>) -> Vec<Point> {
    let mut points = o.bridge_points();
    if let Some(Drag::BridgePoint {
        id, index, current, ..
    }) = drag
        && *id == o.id
        && let Some(p) = points.get_mut(*index)
    {
        *p = *current;
    }
    points
}

/// The neighbour a point handle's Shift steps turn about: the point
/// before `index`, or after it for the first one.
pub fn neighbour(points: &[Point], index: usize) -> Option<Point> {
    match index {
        0 => points.get(1).copied(),
        i => points.get(i - 1).copied(),
    }
}

/// Where the point a handle drag moves lands for the pointer at `raw`
/// (mm): snapped as the tool snaps, the bridge itself no target.
pub fn drag_point(
    snap: &Snapshot,
    st: &mut PrepareState,
    raw: Point,
    mods: egui::Modifiers,
) -> Option<Point> {
    let Some(Drag::BridgePoint { id, index, .. }) = st.drag else {
        return None;
    };
    let o = snap.object(id)?;
    let from = neighbour(&o.bridge_points(), index);
    Some(place(snap, st, raw, from, mods, &[id]))
}

/// The `object.set_bridge` a point handle drag sends when it ends, if
/// the point moved.
pub fn point_action(snap: &Snapshot, d: &Drag) -> Option<Action> {
    let Drag::BridgePoint {
        doc_id,
        id,
        start,
        current,
        ..
    } = d
    else {
        return None;
    };
    if start.distance(*current) < 1e-9 {
        return None;
    }
    let o = snap.object(*id)?;
    let points: Vec<[f64; 2]> = points_now(o, Some(d)).iter().map(|p| [p.x, p.y]).collect();
    Some(Action::run(
        *doc_id,
        "object.set_bridge",
        json!({ "ids": [id], "points_mm": points }),
    ))
}

/// Draws every shown bridge (visible, and its step not hidden) as its band: where the last cut build found
/// it holds, filled in the accent colour, and the band outlined dashed. A
/// bridge that changed since, or is being dragged, shows the outline only
/// until the next build. `place` gives a move or turn drag's offset.
/// The bridges of `skip` are not drawn (the ones the Auto bridges card
/// replaces, which [`draw_auto_preview`] draws faint).
pub fn draw_bridges(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    drag: Option<&Drag>,
    place: impl Fn(u64) -> Option<kurbo::Affine>,
    skip: &[u64],
    t: &Tokens,
) {
    for o in snap
        .objects
        .iter()
        .filter(|o| o.shown() && !skip.contains(&o.id))
    {
        let Some(b) = &o.bridge else { continue };
        let moved = place(o.id);
        let dragged = matches!(drag, Some(Drag::BridgePoint { id, .. }) if *id == o.id);
        let shown = snap
            .cut
            .as_deref()
            .filter(|_| !dragged)
            .and_then(|c| c.bridge_spans(o));
        if let Some((at, spans)) = shown {
            let used: Vec<&[Contour]> = spans
                .spans
                .iter()
                .filter(|s| s.used)
                .map(|s| s.area.as_slice())
                .collect();
            let at = moved.unwrap_or(kurbo::Affine::IDENTITY) * at;
            draw_band(painter, view, &spans.band, &used, at, t);
            continue;
        }
        let points: Vec<[f64; 2]> = points_now(o, drag)
            .into_iter()
            .map(|p| moved.map_or(p, |a| a * p))
            .map(|p| [p.x, p.y])
            .collect();
        let band = span::band(&points, b.width_mm);
        draw_band(painter, view, &band, &[], kurbo::Affine::IDENTITY, t);
    }
}

/// Draws the Auto bridges card's preview `plan`: each new bridge as its
/// band of `width_mm`, filled in the accent colour; the bridges it
/// replaces faint; and the outline of each island no bridge reaches in
/// the warning colour.
pub fn draw_auto_preview(
    painter: &egui::Painter,
    snap: &Snapshot,
    view: &CanvasView,
    plan: &flatcraft_engine::bridge::auto::Plan,
    width_mm: f64,
    t: &Tokens,
) {
    let ring = |c: &Contour| -> Vec<Pos2> {
        c.iter()
            .map(|p| view.mm_to_screen(Point::new(p[0], p[1])))
            .collect()
    };
    let fill = |band: &[Contour], colour: Color32| {
        let rings: Vec<Vec<Pos2>> = band.iter().map(ring).collect();
        painter.add(egui::Shape::mesh(fill_mesh(&rings, colour)));
    };
    let faint = t.accent_prepare.gamma_multiply(REPLACED_ALPHA);
    for id in &plan.replaced {
        if let Some(o) = snap.object(id.0)
            && let Some(b) = &o.bridge
        {
            let points: Vec<[f64; 2]> = o.bridge_points().iter().map(|p| [p.x, p.y]).collect();
            fill(&span::band(&points, b.width_mm), faint);
        }
    }
    for b in &plan.bridges {
        fill(&span::band(&b.points_mm, width_mm), t.accent_prepare);
    }
    let stroke = Stroke::new(super::metrics::HAIRLINE * 2.0, t.warn);
    for u in &plan.unreached {
        for c in &u.outline {
            painter.add(egui::Shape::closed_line(ring(c), stroke));
        }
    }
}

/// The tool's hint at the canvas's top left (where the Text tool shows
/// its own): [`FULL`] once the line has all its points.
pub fn draw_hint(painter: &egui::Painter, rect: egui::Rect, d: &Drawing, t: &Tokens) {
    let text = if d.points.len() >= MAX_POINTS {
        FULL
    } else {
        HINT
    };
    painter.text(
        rect.left_top() + egui::Vec2::splat(super::canvas::RULER + super::metrics::SPACE_8),
        egui::Align2::LEFT_TOP,
        text,
        super::fonts::medium(super::metrics::TEXT_SECONDARY),
        t.text,
    );
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_square_fills_as_one_slab() {
        let ring = vec![
            Pos2::new(0.0, 0.0),
            Pos2::new(10.0, 0.0),
            Pos2::new(10.0, 10.0),
            Pos2::new(0.0, 10.0),
        ];
        let m = fill_mesh(&[ring], Color32::RED);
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
        let m = fill_mesh(&[outer, hole], Color32::RED);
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

    #[test]
    fn widths_out_of_range_fall_back() {
        let mut cards = std::collections::BTreeMap::new();
        assert_eq!(width_from_prefs(&cards), DEFAULT_WIDTH_MM);
        cards.insert(WIDTH_KEY.to_string(), "3.5".to_string());
        assert_eq!(width_from_prefs(&cards), 3.5);
        cards.insert(WIDTH_KEY.to_string(), "40".to_string());
        assert_eq!(width_from_prefs(&cards), DEFAULT_WIDTH_MM);
    }
}
