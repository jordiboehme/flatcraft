//! Auto-arrange group commands: make a group that keeps its objects
//! arranged inside a frame (`group.auto_arrange`), and change its frame
//! and settings or turn it back into a plain group
//! (`group.set_auto_arrange`); make a group that fills its frame with
//! linked copies of one object or group (`group.auto_copy`), and change
//! its count, frame and settings (`group.set_auto_copy`); turn either
//! kind into a normal group (`group.make_plain`). The arranging itself is
//! [`crate::auto_group::pass`].

use flatcraft_core::auto_arrange::{
    Across, AutoArrange, AutoCopies, Down, Fit, Layout, MAX_AUTO_COPIES, MAX_FRAME_POS_MM,
    MIN_FRAME_MM, SPACING_MM,
};
use flatcraft_core::document::{Document, ObjectId};
use kurbo::Rect;
use serde::{Deserialize, Deserializer, Serialize};
use serde_json::{Value, json};

use super::arrange::{FitParam, say_fit};
use super::group::clean_name;
use super::{
    check_node, command, common_box, ids_json, knife_of, rect_json, resolve_units, units_of,
};
use crate::auto_group::copies::{self, ONE_UNIT, ONLY_OWN, TOO_MANY};
use crate::auto_group::pass::{self, GroupArranged};
use crate::auto_group::shapes::{Fitted, Shaping};
use crate::auto_group::{NEEDS_OBJECTS, NO_NESTING_COPY, NOT_AUTO, arrange_refusal, make_plain};
use crate::cutgeom::Knife;
use crate::earlier::around::Around;
use crate::session::{CommandError, Origin, Session};

/// A frame on the mat: its top-left corner and its size, mm.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct FrameParam {
    /// Left edge, mm from the mat grid's 0,0.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub x: f64,
    /// Top edge, mm from the mat grid's 0,0 (y down).
    #[schemars(range(min = -1e6, max = 1e6))]
    pub y: f64,
    /// Width, mm; at least 1.
    #[schemars(range(min = 1.0))]
    pub w: f64,
    /// Height, mm; at least 1.
    #[schemars(range(min = 1.0))]
    pub h: f64,
}

impl FrameParam {
    fn rect(self) -> Rect {
        Rect::new(self.x, self.y, self.x + self.w, self.y + self.h)
    }
}

/// How the objects fill the frame. Serialize gives the schema its
/// default, which the window's fields start with.
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum LayoutParam {
    /// As many as fit, as close as the spacing allows.
    #[default]
    Pack,
    /// Rows like text.
    Grid,
}

impl From<LayoutParam> for Layout {
    fn from(p: LayoutParam) -> Self {
        match p {
            LayoutParam::Pack => Layout::Pack,
            LayoutParam::Grid => Layout::Grid,
        }
    }
}

/// Where each row sits across the frame (Grid only).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum AcrossParam {
    /// At the left edge.
    #[default]
    Left,
    /// In the middle.
    Centre,
    /// At the right edge.
    Right,
    /// From edge to edge with equal gaps.
    Spread,
}

impl From<AcrossParam> for Across {
    fn from(p: AcrossParam) -> Self {
        match p {
            AcrossParam::Left => Across::Left,
            AcrossParam::Centre => Across::Centre,
            AcrossParam::Right => Across::Right,
            AcrossParam::Spread => Across::Spread,
        }
    }
}

/// Where the rows sit down the frame (Grid only).
#[derive(
    Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize, schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum DownParam {
    /// At the top edge.
    #[default]
    Top,
    /// In the middle.
    Middle,
    /// At the bottom edge.
    Bottom,
    /// From the top edge to the bottom edge with equal gaps.
    Spread,
}

impl From<DownParam> for Down {
    fn from(p: DownParam) -> Self {
        match p {
            DownParam::Top => Down::Top,
            DownParam::Middle => Down::Middle,
            DownParam::Bottom => Down::Bottom,
            DownParam::Spread => Down::Spread,
        }
    }
}

fn yes() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutoArrangeParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// A plain group to turn into an Auto-arrange group, instead of ids.
    pub group_id: Option<u64>,
    /// The frame {x, y, w, h} in mm; default the box of the objects.
    pub frame: Option<FrameParam>,
    /// pack (Pack tight, as many as fit) or grid (rows like text).
    #[serde(default)]
    pub layout: LayoutParam,
    /// Grid only: where each row sits across the frame.
    #[serde(default)]
    pub across: AcrossParam,
    /// Grid only: where the rows sit down the frame.
    #[serde(default)]
    pub down: DownParam,
    /// The gap between the objects, and to other objects, mm. Without it: the distance set in Settings.
    #[schemars(range(min = 0, max = 100))]
    pub spacing_mm: Option<f64>,
    /// Pack tight only: objects may turn by 90 degrees to fit more.
    #[serde(default = "yes")]
    pub allow_turning: bool,
    /// Keep clear of the other objects on the mat.
    #[serde(default = "yes")]
    pub around_others: bool,
    /// Pack tight only: boxes (packs the bounding boxes) or shapes (the real outlines, each unit also turned by 180 and 270 degrees, where that is better than the boxes).
    #[serde(default)]
    pub fit: FitParam,
    /// The group's name; default "Group N".
    pub name: Option<String>,
}

/// `auto_arrange: null` in `group.set_auto_arrange`: turn the group off.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TurnOff;

/// Accepts only JSON `null` (the field present); a missing field stays
/// `None` through `#[serde(default)]`.
fn present_null<'de, D: Deserializer<'de>>(d: D) -> Result<Option<TurnOff>, D::Error> {
    let v = Value::deserialize(d)?;
    if v.is_null() {
        Ok(Some(TurnOff))
    } else {
        Err(serde::de::Error::custom("auto_arrange takes only null"))
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAutoArrangeParams {
    /// The Auto-arrange group.
    pub group_id: u64,
    /// The new frame {x, y, w, h} in mm.
    pub frame: Option<FrameParam>,
    /// pack (Pack tight, as many as fit) or grid (rows like text).
    pub layout: Option<LayoutParam>,
    /// Grid only: where each row sits across the frame.
    pub across: Option<AcrossParam>,
    /// Grid only: where the rows sit down the frame.
    pub down: Option<DownParam>,
    /// The gap between the objects, and to other objects, mm.
    #[schemars(range(min = 0, max = 100))]
    pub spacing_mm: Option<f64>,
    /// Pack tight only: objects may turn by 90 degrees to fit more.
    pub allow_turning: Option<bool>,
    /// Keep clear of the other objects on the mat.
    pub around_others: Option<bool>,
    /// Pack tight only: boxes (packs the bounding boxes) or shapes (the real outlines, each unit also turned by 180 and 270 degrees, where that is better than the boxes).
    pub fit: Option<FitParam>,
    /// Give null to turn the group back into a plain group (members stay where they are).
    #[serde(default, deserialize_with = "present_null")]
    #[schemars(with = "()")]
    pub auto_arrange: Option<TurnOff>,
    /// true does the same as auto_arrange: null, for clients that drop null values.
    #[serde(default)]
    pub plain: bool,
}

/// `frame` checked: finite, at least [`MIN_FRAME_MM`] wide and high, its
/// top-left within [`MAX_FRAME_POS_MM`] of the mat grid's 0,0.
fn checked_frame(frame: Rect, given: bool) -> Result<Rect, CommandError> {
    if AutoArrange::new(frame).is_valid() {
        return Ok(frame);
    }
    let hint = if given {
        ""
    } else {
        " The objects' box is too small for one: give a frame."
    };
    Err(CommandError::InvalidParams(format!(
        "the frame must be at least {MIN_FRAME_MM} mm wide and high, with its top-left within {MAX_FRAME_POS_MM} mm of the mat grid's 0,0.{hint}"
    )))
}

fn checked_spacing(spacing: f64) -> Result<f64, CommandError> {
    if spacing.is_finite() && SPACING_MM.contains(&spacing) {
        Ok(spacing)
    } else {
        Err(CommandError::InvalidParams(format!(
            "spacing_mm must be from {} to {}; it was {spacing}",
            SPACING_MM.start(),
            SPACING_MM.end()
        )))
    }
}

/// The settings `group.set_auto_arrange` and `group.set_auto_copy` change
/// alike: each one given replaces the group's value, the others stay.
struct Changes {
    frame: Option<FrameParam>,
    layout: Option<LayoutParam>,
    across: Option<AcrossParam>,
    down: Option<DownParam>,
    spacing_mm: Option<f64>,
    allow_turning: Option<bool>,
    around_others: Option<bool>,
    fit: Option<FitParam>,
}

impl Changes {
    /// True when at least one setting is given.
    fn any(&self) -> bool {
        self.frame.is_some()
            || self.layout.is_some()
            || self.across.is_some()
            || self.down.is_some()
            || self.spacing_mm.is_some()
            || self.allow_turning.is_some()
            || self.around_others.is_some()
            || self.fit.is_some()
    }

    /// `current` with the given settings, each checked.
    fn merged(&self, current: AutoArrange) -> Result<AutoArrange, CommandError> {
        let mut next = current;
        if let Some(f) = self.frame {
            next.frame = checked_frame(f.rect(), true)?;
        }
        if let Some(v) = self.spacing_mm {
            next.spacing_mm = checked_spacing(v)?;
        }
        if let Some(v) = self.layout {
            next.layout = v.into();
        }
        if let Some(v) = self.across {
            next.across = v.into();
        }
        if let Some(v) = self.down {
            next.down = v.into();
        }
        if let Some(v) = self.allow_turning {
            next.allow_turning = v;
        }
        if let Some(v) = self.around_others {
            next.around_others = v;
        }
        if let Some(v) = self.fit {
            next.fit = v.into();
        }
        Ok(next)
    }
}

/// The frame given, or the box of `leaves`.
fn frame_for(
    doc: &Document,
    frame: Option<FrameParam>,
    leaves: &[ObjectId],
    knife: Knife,
) -> Result<Rect, CommandError> {
    match frame {
        Some(f) => checked_frame(f.rect(), true),
        None => {
            let b = common_box(doc, leaves, knife).ok_or_else(|| {
                CommandError::InvalidParams(
                    "these objects have no box to take the frame from: give a frame".into(),
                )
            })?;
            checked_frame(b, false)
        }
    }
}

/// Why an Auto-copy group takes no `fit: shapes`.
pub const COPIES_BY_BOXES: &str = "An Auto-copy group packs its copies by boxes. To pack them by shape, turn it into a normal group first (group.make_plain), then make an Auto-arrange group of it with fit: shapes.";

/// Why By shape does nothing in a Grid.
const GRID_BY_BOXES: &str =
    "Grid puts the objects in rows by their boxes. Only Pack tight packs by shape.";

/// Refuses By shape for an Auto-copy group.
fn copies_fit(fit: Option<FitParam>) -> Result<(), CommandError> {
    match fit {
        Some(FitParam::Shapes) => Err(CommandError::Refused(COPIES_BY_BOXES.into())),
        _ => Ok(()),
    }
}

/// What `document.state` says of how the group `a` was arranged last.
pub(super) fn fit_json(a: &AutoArrange, out: &mut Value) {
    out["fit"] = a.fit.key().into();
    if a.fit == Fit::Boxes {
        return;
    }
    let why = match a.by_shape() {
        true => a.why_boxes.map(|w| w.said()),
        false => Some(GRID_BY_BOXES),
    };
    let used = if why.is_some() {
        Fit::Boxes
    } else {
        Fit::Shapes
    };
    out["fit_used"] = used.key().into();
    if let Some(why) = why {
        out["why_boxes"] = why.into();
    }
    out["turned_180"] = ids_json(&a.turned_180);
    out["turned_270"] = ids_json(&a.turned_270);
}

/// The reply of a group that asks for shapes: what [`arranged_json`] says, and
/// how By shape went. `longer` says that its frame was made longer.
fn shaped_json(
    doc: &Document,
    g: ObjectId,
    (arranged, fitted): &(GroupArranged, Option<Fitted>),
    longer: bool,
) -> Value {
    let mut out = arranged_json(g, arranged);
    let Some(a) = doc.group_node(g).and_then(|n| n.auto_arrange.as_ref()) else {
        return out;
    };
    if a.fit == Fit::Boxes {
        return out;
    }
    let Some(f) = fitted else {
        out["fit_used"] = Fit::Boxes.key().into();
        out["why_boxes"] = GRID_BY_BOXES.into();
        return out;
    };
    say_fit(&mut out, (f.used, f.why_boxes), f.shorter_mm, f.more);
    if let Some(places) = out["places"].as_array_mut() {
        for (said, p) in places.iter_mut().zip(&arranged.places) {
            said["turn_deg"] = p.turn_deg.into();
        }
    }
    out["kept_places"] = f.kept.into();
    out["frame"] = json!({
        "x": a.frame.x0,
        "y": a.frame.y0,
        "w": a.frame.width(),
        "h": a.frame.height(),
    });
    out["frame_made_longer"] = longer.into();
    out
}

/// The reply of both commands: the group, its places and its overflow.
fn arranged_json(g: ObjectId, arranged: &GroupArranged) -> Value {
    let places: Vec<Value> = arranged
        .places
        .iter()
        .map(|p| json!({ "id": p.key.0, "bounds_mm": rect_json(p.at), "turned": p.is_turned() }))
        .collect();
    json!({
        "group_id": g.0,
        "places": places,
        "overflow": ids_json(&arranged.overflow),
    })
}

fn run_auto_arrange(
    s: &mut Session,
    p: AutoArrangeParams,
    _: Origin,
) -> Result<Value, CommandError> {
    if p.group_id.is_some() && !p.ids.is_empty() {
        return Err(CommandError::InvalidParams(
            "give ids or group_id, not both".into(),
        ));
    }
    let name = p.name.as_deref().map(clean_name).transpose()?;
    let spacing_mm = checked_spacing(p.spacing_mm.unwrap_or(s.prefs.object_distance()))?;
    let knife = knife_of(s);
    let settings = |frame: Rect| AutoArrange {
        layout: p.layout.into(),
        across: p.across.into(),
        down: p.down.into(),
        spacing_mm,
        allow_turning: p.allow_turning,
        around_others: p.around_others,
        fit: p.fit.into(),
        ..AutoArrange::new(frame)
    };
    let (g, leaves) = match p.group_id {
        Some(raw) => {
            let g = ObjectId(raw);
            let doc = &s.doc().document;
            check_node(doc, g)?;
            if doc.group_node(g).is_none() {
                return Err(CommandError::InvalidParams(format!(
                    "{raw} is an object, not a group"
                )));
            }
            let tree = doc.tree();
            if tree.is_auto_copy(g) {
                return Err(CommandError::InvalidParams(format!(
                    "{raw} is an Auto-copy group; change it with group.set_auto_copy"
                )));
            }
            if tree.is_auto(g) {
                return Err(CommandError::InvalidParams(format!(
                    "{raw} is an Auto-arrange group already; change it with group.set_auto_arrange"
                )));
            }
            if tree.holds_auto(g) || tree.auto_of(g).is_some() {
                return Err(CommandError::InvalidParams(
                    arrange_refusal(&tree, &[g]).into(),
                ));
            }
            let leaves = tree.leaves_of(g);
            let frame = frame_for(doc, p.frame, &leaves, knife)?;
            let node = s
                .doc_mut()
                .document
                .group_node_mut(g)
                .ok_or_else(|| CommandError::NotFound(format!("group {raw}")))?;
            node.auto_arrange = Some(settings(frame));
            // An Auto-arrange group's own angle is always 0.
            node.rotation_deg = 0.0;
            if let Some(n) = name {
                node.name = n;
            }
            // A bridge among the members goes with its host. Only now: an
            // Auto group keeps a single member, a plain group would
            // dissolve around the wrap.
            fold(&mut s.doc_mut().document, &tree.children(Some(g)))?;
            (g, leaves)
        }
        None => {
            if p.ids.is_empty() && s.doc().selection.is_empty() {
                return Err(CommandError::InvalidParams(NEEDS_OBJECTS.into()));
            }
            let (leaves, units) = resolve_units(s, &p.ids)?;
            let doc = &s.doc().document;
            let tree = doc.tree();
            if units
                .iter()
                .any(|u| tree.holds_auto(*u) || tree.auto_of(*u).is_some())
            {
                return Err(CommandError::InvalidParams(
                    arrange_refusal(&tree, &units).into(),
                ));
            }
            // Bridges go with their hosts.
            let units = fold(&mut s.doc_mut().document, &units)?;
            let doc = &s.doc().document;
            let frame = frame_for(doc, p.frame, &leaves, knife)?;
            let name = name.unwrap_or_else(|| doc.new_group_name());
            let g = s
                .doc_mut()
                .document
                .group_auto(&units, name, settings(frame));
            (g, leaves)
        }
    };
    let earlier = Around::of(s, s.doc());
    let with = Shaping::of(s, &s.doc().document);
    let st = s.doc_mut();
    st.selection = leaves.into_iter().collect();
    let doc = &mut st.document;
    let ends = |doc: &Document| Some(doc.group_node(g)?.auto_arrange.as_ref()?.frame.y1);
    let was = ends(doc);
    // Nobody chose this frame, so nothing may fall out of it.
    let for_boxes = match p.frame {
        Some(_) => None,
        None => pass::find_frame(doc, g, knife, &earlier, &with),
    };
    let mut done = pass::arrange_group(doc, g, knife, &earlier, &with);
    // What goes back to the boxes needs the room of the boxes.
    if let Some(for_boxes) = for_boxes.filter(|_| !done.0.overflow.is_empty()) {
        pass::end_frame(doc, g, for_boxes);
        done = pass::arrange_group(doc, g, knife, &earlier, &with);
    }
    let longer = ends(doc) > was;
    Ok(shaped_json(&st.document, g, &done, longer))
}

command!(
    GroupAutoArrange,
    id: "group.auto_arrange",
    title: "Auto-arrange group",
    mutates: true,
    params: AutoArrangeParams,
    run: run_auto_arrange,
    description: "Makes an Auto-arrange group: a group that keeps its objects arranged inside a frame on the mat, in one undo step (the window's Auto-arrange group). ids are objects or groups (a group id stands for the whole group); one is enough; an empty list means the current selection, which becomes the group's objects. Or give group_id instead of ids to turn a plain group into an Auto-arrange group (not both). frame {x, y, w, h}: its top-left corner and size in mm, origin the 0,0 of the grid printed on the mat, x right, y down; w and h at least 1 mm, x and y within 1e6 mm; default the box of the objects. layout: pack (Pack tight, default: as many as fit, as close as spacing_mm allows, like Tetris) or grid (rows like text, in group order). across (left, centre, right or spread) and down (top, middle, bottom or spread) place the rows of a grid; Pack tight ignores them. spacing_mm (0 to 100, without it: the distance set in Settings) is the gap between the objects, and between them and other objects. allow_turning (default true) lets Pack tight turn an object by 90 degrees when that fits more; Grid never turns. around_others (default true) keeps the objects clear of every other visible object on the mat. fit (Pack tight only; Grid ignores it): boxes (default) packs the bounding boxes; shapes packs the real outlines, so a small object goes into the bay of a larger one, the spacing is kept around the cut lines, and with allow_turning an object is also turned by 180 and 270 degrees. It also goes around other objects and earlier cuts by their real outlines, and nothing goes into a hole. It is never worse than boxes: when it is not better, or when there are too many shapes, the group is packed by boxes and why_boxes says so. Without a frame, a new group by shape loses nothing: when the objects do not all fit into their own box again, they stay exactly where they are if they keep the spacing there (kept_places true), else the frame gets longer until all of them fit (frame_made_longer true). name (optional, one line) defaults to \"Group N\". Objects that do not fit (overflow) wait in a row right under the frame, keep their size and are not cut, exported or checked. After any later change (a member resized, added or removed, an object moved next to the frame, a setting changed) the group arranges again by itself, in the same undo step as the change; its members cannot be moved one by one, and moving the whole group moves the frame with it. A bridge (see object.add_bridge) is never a member of its own: it goes with the object it holds, and an object that comes alone with bridges is wrapped with them in a new plain group. Bridges take no room: they never widen a member and are never in the way of Arrange around others. A bridge given without the object it holds is refused with \"A bridge only goes into an Auto group with the shape it holds.\" Refused, and nothing changes, for: nothing given and nothing selected, objects that hold an Auto-arrange group or lie in one (\"An Auto-arrange group cannot go into another Auto-arrange group.\"), objects that are or hold an Auto-copy group (\"An Auto-copy group cannot go into an Auto-arrange group.\") or lie in one (\"Copies inside an Auto-copy group cannot become an Auto-arrange group. Turn the group into a normal group first.\"), a group_id that is not a plain group (an Auto-copy group names group.set_auto_copy, which changes it), group_id together with ids, and a frame that is too small or not usable. Returns {group_id, places: [{id (a member: an object or a nested group), bounds_mm: {x0,y0,x1,y1} (its box as placed), turned (turned by the group: by 90 degrees, with fit: shapes also by 180 or 270)}], overflow: [id] (members that do not fit)}, and with fit: shapes also turn_deg (0, 90, 180 or 270) in each place, fit_used (boxes or shapes), shorter_mm (how much shorter than by boxes, when as many fit), more_placed (how many more fit than by boxes), why_boxes (the reason, when it is by boxes), kept_places, frame and frame_made_longer; see group.set_auto_arrange to change it, and document.state for its settings.",
);

fn run_set_auto_arrange(
    s: &mut Session,
    p: SetAutoArrangeParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let g = ObjectId(p.group_id);
    let doc = &s.doc().document;
    check_node(doc, g)?;
    let Some(current) = doc.group_node(g).and_then(|n| n.auto_arrange.clone()) else {
        return Err(CommandError::InvalidParams(format!(
            "{} is not an Auto-arrange group; make one with group.auto_arrange",
            g.0
        )));
    };
    if current.copies.is_some() {
        let what = if p.plain || p.auto_arrange.is_some() {
            "turn it into a normal group with group.make_plain"
        } else {
            "change it with group.set_auto_copy"
        };
        return Err(CommandError::InvalidParams(format!(
            "{} is an Auto-copy group; {what}",
            g.0
        )));
    }
    let changes = Changes {
        frame: p.frame,
        layout: p.layout,
        across: p.across,
        down: p.down,
        spacing_mm: p.spacing_mm,
        allow_turning: p.allow_turning,
        around_others: p.around_others,
        fit: p.fit,
    };
    let any_setting = changes.any();
    if p.plain && any_setting {
        return Err(CommandError::InvalidParams(
            "plain turns the group off; give no settings with it".into(),
        ));
    }
    if p.auto_arrange.is_some() && any_setting {
        return Err(CommandError::InvalidParams(
            "auto_arrange: null turns the group off; give no settings with it".into(),
        ));
    }
    if p.plain || p.auto_arrange.is_some() {
        return Ok(plain_json(&mut s.doc_mut().document, g));
    }
    if !any_setting {
        return Err(CommandError::InvalidParams(
            "give at least one setting, or auto_arrange: null (or plain: true) to turn the group off".into(),
        ));
    }
    let next = changes.merged(current)?;
    let knife = knife_of(s);
    let earlier = Around::of(s, s.doc());
    if let Some(node) = s.doc_mut().document.group_node_mut(g) {
        node.auto_arrange = Some(next);
    }
    let with = Shaping::of(s, &s.doc().document);
    let doc = &mut s.doc_mut().document;
    let done = pass::arrange_group(doc, g, knife, &earlier, &with);
    Ok(shaped_json(doc, g, &done, false))
}

/// Turns `g` into a normal group ([`make_plain`]) and gives the reply of
/// `group.make_plain`: the group (null when it dissolved), `plain: true`
/// and the units that waited outside the frame.
fn plain_json(doc: &mut Document, g: ObjectId) -> Value {
    let waiting = make_plain(doc, g);
    let group = doc.group_node(g).map(|_| g.0);
    json!({ "group_id": group, "plain": true, "outside_frame": ids_json(&waiting) })
}

command!(
    GroupSetAutoArrange,
    id: "group.set_auto_arrange",
    title: "Auto-arrange settings",
    mutates: true,
    params: SetAutoArrangeParams,
    run: run_set_auto_arrange,
    description: "Changes the frame or the settings of one Auto-arrange group (see group.auto_arrange; the window's Auto-arrange section and frame handles), in one undo step; the group arranges again at once. group_id is the group. Give any of frame {x, y, w, h} (mm, origin the 0,0 of the grid printed on the mat, x right, y down; w and h at least 1 mm, x and y within 1e6 mm), layout (pack or grid), across (left, centre, right or spread), down (top, middle, bottom or spread), spacing_mm (0 to 100), allow_turning, around_others and fit (boxes or shapes, see group.auto_arrange); the others stay. Grid never turns objects: a member the group turned turns back about its box centre when the layout becomes grid or allow_turning becomes false. Values that are already set change nothing and record no undo step. Give auto_arrange: null (or plain: true, for clients that drop null values) and no setting to turn the group into a normal group, like group.make_plain: the members stay exactly where they are, and the ones the group turned keep that angle as their own; objects that waited under the frame stay there, stay in the group and are cut again; a normal group needs 2 members, so a group of one dissolves, and its member turns back like after Ungroup. Objects that do not fit wait in a row right under the frame and are not cut. Refused, and nothing changes, for: a group_id that is not an Auto-arrange group (an Auto-copy group names group.set_auto_copy, which changes it, or group.make_plain when turning it off), no setting given, a setting together with auto_arrange: null or plain: true, an auto_arrange value other than null, and a frame that is too small or not usable. Returns {group_id, places: [{id, bounds_mm: {x0,y0,x1,y1}, turned}], overflow: [id]} as group.auto_arrange does, with fit: shapes also what By shape did, or {group_id (null when the group dissolved), plain: true, outside_frame: [id]} after turning it off, as group.make_plain does.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AutoCopyParams {
    /// The object or plain group to copy; default the selection (one object or one whole group).
    pub id: Option<u64>,
    /// The frame {x, y, w, h} in mm.
    pub frame: FrameParam,
    /// How many units the group holds, the original included (1 to 500); null or missing means as many as fit.
    pub count: Option<u32>,
    /// pack (Pack tight, as many as fit) or grid (rows like text).
    #[serde(default)]
    pub layout: LayoutParam,
    /// Grid only: where each row sits across the frame.
    #[serde(default)]
    pub across: AcrossParam,
    /// Grid only: where the rows sit down the frame.
    #[serde(default)]
    pub down: DownParam,
    /// The gap between the copies, and to other objects, mm. Without it: the distance set in Settings.
    #[schemars(range(min = 0, max = 100))]
    pub spacing_mm: Option<f64>,
    /// Pack tight only: copies may turn by 90 degrees to fit more.
    #[serde(default = "yes")]
    pub allow_turning: bool,
    /// Keep clear of the other objects on the mat.
    #[serde(default = "yes")]
    pub around_others: bool,
    /// Always boxes: copies are packed by their boxes. shapes is refused, and the answer says what to do instead.
    pub fit: Option<FitParam>,
    /// The group's name; default "Group N".
    pub name: Option<String>,
}

/// The unit `group.auto_copy` copies: `id`, or the selection when it is
/// one object or one whole group.
fn copy_source(s: &Session, id: Option<u64>) -> Result<ObjectId, CommandError> {
    let doc = &s.doc().document;
    if let Some(raw) = id {
        let id = ObjectId(raw);
        check_node(doc, id)?;
        return Ok(id);
    }
    let leaves: Vec<ObjectId> = s.doc().selection.iter().copied().collect();
    let units = units_of(doc, &leaves);
    // A selected bridge whose host is selected too goes with it (the fold
    // brings it along): it is no unit of its own.
    let tree = doc.tree();
    let held = |u: &ObjectId| {
        doc.get(*u)
            .and_then(|o| o.bridge.as_ref())
            .and_then(|b| b.hosts.iter().find(|h| doc.get(**h).is_some()))
            .is_some_and(|h| units.iter().any(|v| v != u && tree.within(*h, *v)))
    };
    let own: Vec<ObjectId> = units.iter().copied().filter(|u| !held(u)).collect();
    match own.as_slice() {
        [unit] => Ok(*unit),
        _ => Err(CommandError::Refused(ONE_UNIT.into())),
    }
}

/// [`crate::bridge::units::fold`] of `units` in `doc`, refused as a
/// command.
fn fold(doc: &mut Document, units: &[ObjectId]) -> Result<Vec<ObjectId>, CommandError> {
    crate::bridge::units::fold(doc, units).map_err(CommandError::Refused)
}

fn run_auto_copy(s: &mut Session, p: AutoCopyParams, _: Origin) -> Result<Value, CommandError> {
    copies_fit(p.fit)?;
    let source = copy_source(s, p.id)?;
    // The bridges of the source come along: the copies get linked copies
    // of them.
    let source = match fold(&mut s.doc_mut().document, &[source])?.as_slice() {
        [unit] => *unit,
        _ => return Err(CommandError::Refused(ONE_UNIT.into())),
    };
    let doc = &s.doc().document;
    if let Some(why) = copies::source_refusal(doc, source) {
        return Err(CommandError::Refused(why.into()));
    }
    let tree = doc.tree();
    if let Some(auto) = tree.auto_of(source) {
        let why = if tree.is_auto_copy(auto) {
            ONLY_OWN
        } else {
            NO_NESTING_COPY
        };
        return Err(CommandError::Refused(why.into()));
    }
    let frame = checked_frame(p.frame.rect(), true)?;
    let spacing_mm = checked_spacing(p.spacing_mm.unwrap_or(s.prefs.object_distance()))?;
    if p.count.is_some_and(|n| n == 0 || n > MAX_AUTO_COPIES) {
        return Err(CommandError::Refused(TOO_MANY.into()));
    }
    let name = match p.name.as_deref().map(clean_name).transpose()? {
        Some(n) => n,
        None => doc.new_group_name(),
    };
    let knife = knife_of(s);
    let settings = AutoArrange {
        layout: p.layout.into(),
        across: p.across.into(),
        down: p.down.into(),
        spacing_mm,
        allow_turning: p.allow_turning,
        around_others: p.around_others,
        copies: Some(AutoCopies {
            source,
            count: p.count,
        }),
        ..AutoArrange::new(frame)
    };
    let earlier = Around::of(s, s.doc());
    let st = s.doc_mut();
    let g = st.document.group_auto(&[source], name, settings);
    let with = Shaping::default();
    let (arranged, _) = pass::arrange_group(&mut st.document, g, knife, &earlier, &with);
    // The copies exist only now: the whole group becomes the selection.
    st.selection = st.document.tree().leaves_of(g).into_iter().collect();
    copies_json(&st.document, g, &arranged)
}

/// The reply of `group.auto_copy` and `group.set_auto_copy`: the places
/// and overflow, the units, their count and whether that is the limit.
fn copies_json(
    doc: &Document,
    g: ObjectId,
    arranged: &GroupArranged,
) -> Result<Value, CommandError> {
    let members = doc.tree().children(Some(g));
    let a = doc
        .group_node(g)
        .and_then(|n| n.auto_arrange.as_ref())
        .ok_or_else(|| CommandError::Failed("the group is gone".into()))?;
    let mut reply = arranged_json(g, arranged);
    reply["members"] = ids_json(&members);
    reply["count"] = json!(members.len());
    reply["filled_to_limit"] = json!(copies::filled_to_limit(a, members.len()));
    Ok(reply)
}

command!(
    GroupAutoCopy,
    id: "group.auto_copy",
    title: "Auto-copy group",
    mutates: true,
    params: AutoCopyParams,
    run: run_auto_copy,
    description: "Makes an Auto-copy group, in one undo step (the window's Auto-copy group): a group that fills a frame on the mat with linked copies of one object or one plain group, and keeps it filled. id is the object or plain group to copy (the source); without id the selection is used, which must be one object or one whole group. A group source is copied whole: each copy is a nested plain group, and each object of the source forms a set of linked copies with its counterparts in every copy. frame {x, y, w, h} (required): its top-left corner and size in mm, origin the 0,0 of the grid printed on the mat, x right, y down; w and h at least 1 mm, x and y within 1e6 mm. count: how many units (copies) the group holds, the source included, 1 to 500; null or missing means as many as fit, at most 500. Copies that do not fit a set count wait in a row right under the frame and are not cut, exported or checked. layout: pack (Pack tight, default: as close as spacing_mm allows) or grid (rows like text). across (left, centre, right or spread) and down (top, middle, bottom or spread) place the rows of a grid; Pack tight ignores them. spacing_mm (0 to 100, without it: the distance set in Settings) is the gap between the copies, and between them and other objects. allow_turning (default true) lets Pack tight turn the copies by 90 degrees when that fits more; Grid never turns. around_others (default true) keeps the copies clear of every other visible object on the mat. name (optional, one line) defaults to \"Group N\". Linked copies share the source, geometry, trace settings, cut options, keep mode, scale and shape edits; a turn, mirror or hide of an object inside one copy applies to all of them. The group places its copies: they cannot be moved one by one, and moving the whole group moves the frame with it. After any later change (the source resized, an object moved next to the frame, the frame or a setting changed) the group makes or removes copies and arranges them again by itself, in the same undo step as the change; copies are removed from the last one, never the source. The bridges of the source (see object.add_bridge) come along: an object is wrapped with its bridges in a plain group first, which becomes the source, and every copy gets linked copies of them. Bridges added, changed or removed on the source later reach every copy the same way. Copies are packed by their boxes: fit: shapes is refused. Refused, and nothing changes: without id, a selection that is not one object or one whole group (\"Select one object or one group first.\"); a test pattern, an outline on its own, or a group that holds a test pattern or an outline whose sources are not all in it (\"Test patterns and outlines cannot be copied this way.\"); a group that is or holds an Auto-copy group (\"An Auto-copy group cannot go into another Auto-copy group.\"); a group that is or holds an Auto-arrange group (see group.auto_arrange; \"An Auto-arrange group cannot go into an Auto-copy group.\"); a source inside an Auto-arrange group (\"An Auto-copy group cannot go into an Auto-arrange group.\"); a source inside an Auto-copy group, such as one of its copies (\"An Auto-copy group only holds copies of its own object.\"); a count of 0 or above 500 (\"An Auto-copy group holds at most 500 copies.\"); a frame that is too small or not usable. The whole group becomes the selection. Change the frame, count or settings with group.set_auto_copy; group.make_plain turns it into a normal group and keeps every copy where it is. Returns {group_id, members: [id] (the units in group order, the source first: objects, or nested groups for a group source), count (how many units it holds), filled_to_limit (true when as many as fit stopped at 500), places: [{id (a unit), bounds_mm: {x0,y0,x1,y1} (its box as placed), turned (turned by 90 degrees by the group)}], overflow: [id] (units that do not fit)}; document.state shows its auto_copy value.",
);

/// A field that is present: `Some(None)` for `null`, `Some(Some(v))` for
/// a value. A missing field stays `None` (`#[serde(default)]`).
fn some_or_null<'de, D, T>(d: D) -> Result<Option<Option<T>>, D::Error>
where
    D: Deserializer<'de>,
    T: Deserialize<'de>,
{
    Option::<T>::deserialize(d).map(Some)
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetAutoCopyParams {
    /// The Auto-copy group.
    pub group_id: u64,
    /// How many units the group holds, the original included (1 to 500); null means as many as fit; leave it out to keep the count.
    #[serde(default, deserialize_with = "some_or_null")]
    pub count: Option<Option<u32>>,
    /// true does the same as count: null (as many as fit), for clients that drop null values.
    #[serde(default)]
    pub as_many_as_fit: bool,
    /// The new frame {x, y, w, h} in mm.
    pub frame: Option<FrameParam>,
    /// pack (Pack tight) or grid (rows like text).
    pub layout: Option<LayoutParam>,
    /// Grid only: where each row sits across the frame.
    pub across: Option<AcrossParam>,
    /// Grid only: where the rows sit down the frame.
    pub down: Option<DownParam>,
    /// The gap between the copies, and to other objects, mm.
    #[schemars(range(min = 0, max = 100))]
    pub spacing_mm: Option<f64>,
    /// Pack tight only: copies may turn by 90 degrees to fit more.
    pub allow_turning: Option<bool>,
    /// Keep clear of the other objects on the mat.
    pub around_others: Option<bool>,
    /// Always boxes: copies are packed by their boxes. shapes is refused, and the answer says what to do instead.
    pub fit: Option<FitParam>,
}

fn run_set_auto_copy(
    s: &mut Session,
    p: SetAutoCopyParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let g = ObjectId(p.group_id);
    let doc = &s.doc().document;
    check_node(doc, g)?;
    let Some(current) = doc.group_node(g).and_then(|n| n.auto_arrange.clone()) else {
        return Err(CommandError::InvalidParams(format!(
            "{} is not an Auto-copy group; make one with group.auto_copy",
            g.0
        )));
    };
    let Some(copies) = current.copies else {
        return Err(CommandError::InvalidParams(format!(
            "{} is an Auto-arrange group; change it with group.set_auto_arrange",
            g.0
        )));
    };
    copies_fit(p.fit)?;
    if p.as_many_as_fit && matches!(p.count, Some(Some(_))) {
        return Err(CommandError::InvalidParams(
            "give a count or as_many_as_fit, not both".into(),
        ));
    }
    let changes = Changes {
        frame: p.frame,
        layout: p.layout,
        across: p.across,
        down: p.down,
        spacing_mm: p.spacing_mm,
        allow_turning: p.allow_turning,
        around_others: p.around_others,
        fit: p.fit,
    };
    if !changes.any() && p.count.is_none() && !p.as_many_as_fit {
        return Err(CommandError::InvalidParams(
            "give at least one setting: count (or as_many_as_fit), frame, layout, across, down, spacing_mm, allow_turning or around_others".into(),
        ));
    }
    if let Some(Some(n)) = p.count
        && (n == 0 || n > MAX_AUTO_COPIES)
    {
        return Err(CommandError::Refused(TOO_MANY.into()));
    }
    let mut next = changes.merged(current)?;
    let count = if p.as_many_as_fit {
        Some(None)
    } else {
        p.count
    };
    if let Some(count) = count {
        next.copies = Some(AutoCopies { count, ..copies });
    }
    let knife = knife_of(s);
    let earlier = Around::of(s, s.doc());
    let doc = &mut s.doc_mut().document;
    if let Some(node) = doc.group_node_mut(g) {
        node.auto_arrange = Some(next);
    }
    let (arranged, _) = pass::arrange_group(doc, g, knife, &earlier, &Shaping::default());
    copies_json(doc, g, &arranged)
}

command!(
    GroupSetAutoCopy,
    id: "group.set_auto_copy",
    title: "Auto-copy settings",
    mutates: true,
    params: SetAutoCopyParams,
    run: run_set_auto_copy,
    description: "Changes the count, the frame or the settings of one Auto-copy group (see group.auto_copy; the window's Auto-copy section and frame handles), in one undo step; the group makes or removes copies and arranges them again at once. group_id is the group. count: how many units (copies) it holds, the source included, 1 to 500; null means as many as fit (at most 500); leave it out to keep the count. as_many_as_fit: true does the same as count: null, for clients that drop null values; not together with a number. Give any of frame {x, y, w, h} (mm, origin the 0,0 of the grid printed on the mat, x right, y down; w and h at least 1 mm, x and y within 1e6 mm), layout (pack or grid), across (left, centre, right or spread), down (top, middle, bottom or spread), spacing_mm (0 to 100), allow_turning and around_others; the others stay. Copies are added after the last one and removed from the last one, never the source; the copies that stay keep their ids. Grid never turns copies: a copy the group turned turns back when the layout becomes grid or allow_turning becomes false. Values that are already set change nothing and record no undo step. Copies that do not fit a set count wait in a row right under the frame and are not cut. Refused, and nothing changes, for: a group_id that is not an Auto-copy group (another kind of group names its own command, a plain group or an object names group.auto_copy), no setting given, a count together with as_many_as_fit, a count of 0 or above 500 (\"An Auto-copy group holds at most 500 copies.\"), fit: shapes (copies are packed by their boxes), and a frame that is too small or not usable. group.make_plain turns it into a normal group. Returns {group_id, members: [id], count, filled_to_limit, places: [{id, bounds_mm: {x0,y0,x1,y1}, turned}], overflow: [id]} as group.auto_copy does.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MakePlainParams {
    /// The Auto-arrange or Auto-copy group.
    pub group_id: u64,
}

fn run_make_plain(s: &mut Session, p: MakePlainParams, _: Origin) -> Result<Value, CommandError> {
    let g = ObjectId(p.group_id);
    let doc = &s.doc().document;
    check_node(doc, g)?;
    if !doc.tree().is_auto(g) {
        return Err(CommandError::Refused(NOT_AUTO.into()));
    }
    Ok(plain_json(&mut s.doc_mut().document, g))
}

command!(
    GroupMakePlain,
    id: "group.make_plain",
    title: "Turn into a normal group",
    mutates: true,
    params: MakePlainParams,
    run: run_make_plain,
    description: "Turns one Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy) into a normal group, in one undo step (the window's Turn into a normal group). group_id is the group. It keeps the group's id and name and keeps every member exactly where it is: a member the group turned keeps that angle as its own, and copies stay linked. The group stops arranging and making copies, so its members can then be moved one by one, and nothing refills. Members that did not fit and waited in a row under the frame stay there and stay in the group; they are cut, exported and checked again. A normal group needs 2 members, so a group of one dissolves, and its member turns back like after Ungroup. To take a group apart instead, use object.ungroup. Refused, and nothing changes, for a group_id that is a normal group or an object (\"Select one Auto-arrange or Auto-copy group first.\"). Returns {group_id (null when the group dissolved), plain: true, outside_frame: [id] (the members that waited under the frame)}.",
);
