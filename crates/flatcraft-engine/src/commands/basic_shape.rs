//! Basic shape commands: draw a line, rectangle, ellipse, polygon, star or
//! heart from its settings, and change those settings later. Its scale
//! stays 1: a resize changes the settings (see [`crate::basic_shape`]).

use flatcraft_core::basic_shape::{
    BasicKind, BasicShape, DEFAULT_DEPTH, DEFAULT_POINTS, DEFAULT_SIDES, DEFAULT_SIZE_MM,
    regular_aspect,
};
use flatcraft_core::document::{Document, Object, ObjectId, StepId};
use kurbo::{Point, Vec2};
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::bounds_json;
use super::{
    command, ids_json, knife_of, normalize_deg, placed_bounds, resolve_ids, translate, used_area,
};
use crate::basic_shape as shape;
use crate::session::{CommandError, Origin, Session};

/// Why `object.set_basic_shape` refuses objects that are no basic shapes.
pub const NOT_A_SHAPE: &str = "Select a shape first: only shapes have these settings.";
/// Why `object.reload` and `object.relink` refuse a basic shape;
/// `{name}` is its name.
pub const SHAPE_NO_FILE: &str =
    "{name} is a shape drawn in FlatCraft. It has no file to reload or relink.";
/// Why the window dims Reload, Reconnect source and Trace again for basic
/// shapes.
pub const SHAPES_HAVE_NO_FILE: &str = "A shape drawn in FlatCraft has no file, so there is nothing to reload, reconnect or trace again.";
/// Why `ends_mm` is refused for anything but one line on its own.
pub const ENDS_FOR_ONE_LINE: &str = "ends_mm moves the two ends of one line.";

/// The kind of a basic shape, as commands take it.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KindParam {
    Line,
    Rectangle,
    Ellipse,
    Polygon,
    Star,
    Heart,
}

impl From<KindParam> for BasicKind {
    fn from(k: KindParam) -> Self {
        match k {
            KindParam::Line => BasicKind::Line,
            KindParam::Rectangle => BasicKind::Rectangle,
            KindParam::Ellipse => BasicKind::Ellipse,
            KindParam::Polygon => BasicKind::Polygon,
            KindParam::Star => BasicKind::Star,
            KindParam::Heart => BasicKind::Heart,
        }
    }
}

/// The settings of a basic shape; each kind takes only its own.
#[derive(Debug, Clone, Default, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SettingsParam {
    /// Width in mm, 0.5 to 3000 (every kind but a line).
    pub width_mm: Option<f64>,
    /// Height in mm, 0.5 to 3000 (every kind but a line).
    pub height_mm: Option<f64>,
    /// Length in mm, 0.5 to 3000 (a line only).
    pub length_mm: Option<f64>,
    /// Corner radius in mm, from 0 to the largest that fits the shape (a rectangle or a polygon only).
    pub corner_radius_mm: Option<f64>,
    /// Sides, 3 to 12 (a polygon only).
    pub sides: Option<i64>,
    /// Points, 3 to 20 (a star only).
    pub points: Option<i64>,
    /// The inner radius as a share of the outer, 0.2 (spiky) to 0.9 (almost round) (a star only).
    pub depth: Option<f64>,
}

impl SettingsParam {
    /// The settings given, by their plain-words name, in a fixed order.
    fn given(&self) -> Vec<&'static str> {
        [
            ("width", self.width_mm.is_some()),
            ("height", self.height_mm.is_some()),
            ("length", self.length_mm.is_some()),
            ("corner radius", self.corner_radius_mm.is_some()),
            ("sides", self.sides.is_some()),
            ("points", self.points.is_some()),
            ("depth", self.depth.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, set)| set.then_some(name))
        .collect()
    }
}

/// The settings a kind has, by their plain-words name.
fn keys_of(kind: BasicKind) -> &'static [&'static str] {
    match kind {
        BasicKind::Line => &["length"],
        BasicKind::Rectangle => &["width", "height", "corner radius"],
        BasicKind::Ellipse | BasicKind::Heart => &["width", "height"],
        BasicKind::Polygon => &["width", "height", "sides", "corner radius"],
        BasicKind::Star => &["width", "height", "points", "depth"],
    }
}

/// Refuses a setting `kind` does not have: "A star has no sides."
fn check_keys(kind: BasicKind, s: &SettingsParam) -> Result<(), CommandError> {
    match s.given().into_iter().find(|k| !keys_of(kind).contains(k)) {
        Some(key) => Err(CommandError::Refused(format!(
            "A {} has no {key}.",
            kind.key()
        ))),
        None => Ok(()),
    }
}

/// A count as given; one that does not fit a `u8` is out of range (0),
/// so the range check names it.
fn count(n: i64) -> u8 {
    u8::try_from(n).unwrap_or(0)
}

/// `shape` with the settings of `s` taken over, checked against its
/// limits. The keys must be the kind's own (see [`check_keys`]).
fn with_settings(shape: &BasicShape, s: &SettingsParam) -> Result<BasicShape, CommandError> {
    let mut next = shape.clone();
    match &mut next {
        BasicShape::Line { length_mm } => {
            *length_mm = s.length_mm.unwrap_or(*length_mm);
        }
        BasicShape::Rectangle {
            width_mm,
            height_mm,
            corner_radius_mm,
        } => {
            *width_mm = s.width_mm.unwrap_or(*width_mm);
            *height_mm = s.height_mm.unwrap_or(*height_mm);
            *corner_radius_mm = s.corner_radius_mm.unwrap_or(*corner_radius_mm);
        }
        BasicShape::Ellipse {
            width_mm,
            height_mm,
        }
        | BasicShape::Heart {
            width_mm,
            height_mm,
        } => {
            *width_mm = s.width_mm.unwrap_or(*width_mm);
            *height_mm = s.height_mm.unwrap_or(*height_mm);
        }
        BasicShape::Polygon {
            width_mm,
            height_mm,
            sides,
            corner_radius_mm,
        } => {
            *width_mm = s.width_mm.unwrap_or(*width_mm);
            *height_mm = s.height_mm.unwrap_or(*height_mm);
            *sides = s.sides.map_or(*sides, count);
            *corner_radius_mm = s.corner_radius_mm.unwrap_or(*corner_radius_mm);
        }
        BasicShape::Star {
            width_mm,
            height_mm,
            points,
            depth,
        } => {
            *width_mm = s.width_mm.unwrap_or(*width_mm);
            *height_mm = s.height_mm.unwrap_or(*height_mm);
            *points = s.points.map_or(*points, count);
            *depth = s.depth.unwrap_or(*depth);
        }
    }
    next.check().map_err(CommandError::Refused)?;
    Ok(next)
}

/// The shape `object.add_basic_shape` makes: 50 mm wide and high (a line
/// 50 mm long), a polygon or star left without a size as high as its
/// regular shape, then the settings given.
fn new_shape(kind: BasicKind, s: &SettingsParam) -> Result<BasicShape, CommandError> {
    check_keys(kind, s)?;
    let height = match kind {
        BasicKind::Polygon | BasicKind::Star if s.width_mm.is_none() && s.height_mm.is_none() => {
            let n = match kind {
                BasicKind::Polygon => s.sides.map_or(DEFAULT_SIDES, count),
                _ => s.points.map_or(DEFAULT_POINTS, count),
            };
            let depth = s.depth.unwrap_or(DEFAULT_DEPTH);
            let aspect = regular_aspect(kind, n, depth);
            // A count or depth out of range is refused by the check below.
            if aspect.is_finite() && aspect > 0.0 {
                DEFAULT_SIZE_MM / aspect
            } else {
                DEFAULT_SIZE_MM
            }
        }
        _ => DEFAULT_SIZE_MM,
    };
    with_settings(&BasicShape::new(kind, DEFAULT_SIZE_MM, height), s)
}

// ---------------------------------------------------------------- object.add_basic_shape

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AddBasicShapeParams {
    /// line, rectangle, ellipse, polygon, star or heart.
    pub kind: KindParam,
    /// The left edge of the placed shape's box on the mat, mm. Do not combine with center_mm. At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub x_mm: Option<f64>,
    /// The top edge of the placed shape's box on the mat, mm. Do not combine with center_mm. At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub y_mm: Option<f64>,
    /// The centre of the shape on the mat, [x, y] in mm. Do not combine with x_mm/y_mm. At most 1 km (1000000 mm) either way.
    #[schemars(inner(range(min = -1e6, max = 1e6)))]
    pub center_mm: Option<[f64; 2]>,
    /// The turn in degrees, clockwise on screen (default 0). A line's angle is its turn.
    #[schemars(range(min = -1e9, max = 1e9))]
    pub rotation_deg: Option<f64>,
    /// The shape's settings; what is left out has its default.
    #[serde(default)]
    pub settings: SettingsParam,
    /// The step the shape goes into (see steps.list); default the active step.
    pub step: Option<u64>,
}

fn run_add(s: &mut Session, p: AddBasicShapeParams, _: Origin) -> Result<Value, CommandError> {
    let kind = BasicKind::from(p.kind);
    let corner = p.x_mm.is_some() || p.y_mm.is_some();
    if corner && p.center_mm.is_some() {
        return Err(CommandError::InvalidParams(
            "give center_mm or x_mm/y_mm, not both".into(),
        ));
    }
    let new = new_shape(kind, &p.settings)?;
    let rotation = normalize_deg(p.rotation_deg.unwrap_or(0.0));
    let step = {
        let doc = &s.doc().document;
        match p.step {
            Some(n) => {
                let id = u32::try_from(n)
                    .map(StepId)
                    .map_err(|_| CommandError::Refused(format!("Step {n} does not exist.")))?;
                crate::steps::exists(doc, id)?;
                id
            }
            None => crate::steps::active(doc),
        }
    };
    let centred = p.center_mm.is_none() && (p.x_mm.is_none() || p.y_mm.is_none());
    let centre = match (p.center_mm, p.x_mm, p.y_mm) {
        (Some([x, y]), _, _) => Point::new(x, y),
        // Left out, a side is centred in the cutting area.
        (None, Some(_), Some(_)) => Point::ORIGIN,
        _ => used_area(s)?.center(),
    };
    let knife = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let name = shape::free_name(doc, kind);
    let id = doc.take_id();
    let mut o = shape::new_object(id, name.clone(), new, centre, rotation);
    o.step = step;
    // A line drawn on a shape is a fold far more often than a cut.
    if kind == BasicKind::Line {
        o.line_style = flatcraft_core::line_style::LineStyle::fold();
    }
    if corner && let Some(b) = placed_bounds(&o, knife) {
        let dx = p.x_mm.map_or(0.0, |x| x - b.x0);
        let dy = p.y_mm.map_or(0.0, |y| y - b.y0);
        translate(&mut o, Vec2::new(dx, dy));
    }
    doc.objects.push(o);
    if centred {
        super::onto_roll(s, id);
    }
    let st = s.doc_mut();
    st.selection.clear();
    st.selection.insert(id);
    Ok(json!({ "id": id.0, "name": name, "bounds_mm": bounds_json(s, id) }))
}

command!(
    ObjectAddBasicShape,
    id: "object.add_basic_shape",
    title: "Shape",
    mutates: true,
    params: AddBasicShapeParams,
    run: run_add,
    description: "Draws a basic shape: a line, rectangle, ellipse, polygon, star or heart, made from its settings. Its size is true mm on the mat and its scale stays 100 %: a resize (object.scale, or the box handles) changes its settings instead, so round corners stay round. object.set_basic_shape changes the settings later, and object.text_to_paths makes it a plain object. Parameters: kind (line, rectangle, ellipse, polygon, star or heart, required); the place: x_mm and y_mm (the left and top of the placed, turned shape's box, as object.move takes them; a side left out is centred in the cutting area) or center_mm ([x, y], the centre of the shape), not both; neither puts the centre in the middle of the cutting area; the origin is the 0,0 of the grid printed on the mat, x right, y down; rotation_deg (the turn in degrees, clockwise on screen, default 0: a line's angle is its turn); settings ({width_mm, height_mm, length_mm, corner_radius_mm, sides, points, depth}, each optional) and step (the step it goes into, see steps.list; default the active step). The settings of each kind: line: length_mm (0.5 to 3000, default 50); rectangle: width_mm, height_mm (0.5 to 3000, default 50 each), corner_radius_mm (0 to half the shorter side, default 0); ellipse and heart: width_mm, height_mm (0.5 to 3000, default 50 each); polygon: width_mm, height_mm, sides (3 to 12, default 6), corner_radius_mm (0 to the largest that fits on every edge, default 0); star: width_mm, height_mm, points (3 to 20, default 5), depth (the inner radius as a share of the outer, 0.2 to 0.9, default 0.5). A polygon or star given neither width_mm nor height_mm is 50 mm wide and as high as its regular shape (a hexagon 57.735 mm); otherwise width and height left out are 50. A polygon or star is stretched to fill its width and height. A line has no inside and is cut along itself (line mode All lines, strokes Centre line) and starts with the line style Fold (cuts of 1 mm with gaps of 2 mm, to fold along; object.set_line_style with style cut makes it a cut through); every other kind is cut around its outline and starts as Solid. The new object is named \"Rectangle 1\", \"Star 2\" and so on, put in front of everything and selected, in one undo step. Refused: a setting the kind does not have (\"A {kind} has no {key}.\", for example \"A rectangle has no length.\" or \"A star has no sides.\"), a width or height out of range (\"A shape's width and height stay between 0.5 and 3000 mm.\"), a length out of range (\"A line stays between 0.5 and 3000 mm long.\"), sides out of range (\"A polygon has 3 to 12 sides.\"), points out of range (\"A star has 3 to 20 points.\"), a depth out of range (\"A star's depth is 20 % to 90 %.\"), a corner radius out of range (\"The corner radius is 0 to {max} mm for this shape.\"), a setting that is not a number (\"A shape setting is not a number.\") and a step that does not exist (\"Step {id} does not exist.\"). Returns {id, name, bounds_mm: {x0, y0, x1, y1} (what is cut, placed on the mat)}.",
);

// ---------------------------------------------------------------- object.set_basic_shape

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetBasicShapeParams {
    /// The shape to change. Give id or ids, not both; neither means the current selection.
    pub id: Option<u64>,
    /// Several shapes (or groups) to change with the same settings, in one undo step and all or nothing.
    pub ids: Option<Vec<u64>>,
    /// The settings to change; what is left out stays.
    pub settings: Option<SettingsParam>,
    /// The two ends of one line on the mat, [[x, y], [x, y]] in mm: the line then runs between them. Not with settings.
    pub ends_mm: Option<[[f64; 2]; 2]>,
    /// true: every polygon or star named stays regular. After the settings are taken, its height becomes its width divided by the width-to-height ratio of its regular shape (with its new sides, points or depth); its width stays. Other kinds pass it by. With settings only.
    pub keep_regular: Option<bool>,
}

/// The basic shapes among `given`, refused with [`NOT_A_SHAPE`] when there
/// are none. A projection stands for its original, which it follows: the
/// settings change there, each original once.
fn shapes_among(doc: &Document, given: &[ObjectId]) -> Result<Vec<ObjectId>, CommandError> {
    let mut named: Vec<ObjectId> = Vec::new();
    for id in given {
        let id = crate::projection::redirect_one(doc, *id);
        if doc.get(id).is_some_and(|o| o.basic_shape.is_some()) && !named.contains(&id) {
            named.push(id);
        }
    }
    if named.is_empty() {
        return Err(CommandError::Refused(NOT_A_SHAPE.into()));
    }
    Ok(named)
}

fn run_set(s: &mut Session, p: SetBasicShapeParams, _: Origin) -> Result<Value, CommandError> {
    let wanted: Vec<u64> = match (p.id, &p.ids) {
        (Some(_), Some(_)) => {
            return Err(CommandError::InvalidParams(
                "give id or ids, not both".into(),
            ));
        }
        (Some(id), None) => vec![id],
        (None, Some(ids)) => ids.clone(),
        (None, None) => Vec::new(),
    };
    if wanted.is_empty() && s.doc().selection.is_empty() {
        return Err(CommandError::Refused(NOT_A_SHAPE.into()));
    }
    let given = resolve_ids(s, &wanted)?;
    let named = shapes_among(&s.doc().document, &given)?;
    match (&p.settings, p.ends_mm) {
        (Some(_), Some(_)) => Err(CommandError::Refused(ENDS_FOR_ONE_LINE.into())),
        (None, Some(ends)) => set_ends(s, &named, ends),
        (Some(settings), None) => {
            set_settings(s, &named, settings, p.keep_regular.unwrap_or(false))
        }
        (None, None) => Err(CommandError::InvalidParams(
            "give settings or ends_mm".into(),
        )),
    }
}

/// Gives every shape of `named` the settings `p`, all or nothing.
/// With `keep_regular`, every polygon or star also gets the height that
/// keeps it regular at its width.
fn set_settings(
    s: &mut Session,
    named: &[ObjectId],
    p: &SettingsParam,
    keep_regular: bool,
) -> Result<Value, CommandError> {
    let doc = &mut s.doc_mut().document;
    // Every shape is checked before any changes.
    let mut next = Vec::with_capacity(named.len());
    for id in named {
        let old = doc
            .get(*id)
            .and_then(|o| o.basic_shape.as_ref())
            .expect("a basic shape");
        check_keys(old.kind(), p)?;
        let new = with_settings(old, p)?;
        next.push(if keep_regular {
            made_regular(new)?
        } else {
            new
        });
    }
    for (id, new) in named.iter().zip(next) {
        let Some(o) = doc.get_mut(*id) else { continue };
        if o.basic_shape.as_ref() == Some(&new) {
            continue;
        }
        // The box stays centred on the local 0,0, so the centre stays.
        o.basic_shape = Some(new);
        shape::build(o);
        // Linked copies take the settings and keep their own centre.
        super::bridge::spread(doc, *id);
    }
    Ok(json!({ "ids": ids_json(named) }))
}

/// `shape` as high as its regular shape at its width, when it is a polygon
/// or star; any other kind as it is. Checked against its limits again.
fn made_regular(mut shape: BasicShape) -> Result<BasicShape, CommandError> {
    let kind = shape.kind();
    let (n, depth) = match shape {
        BasicShape::Polygon { sides, .. } => (sides, 0.0),
        BasicShape::Star { points, depth, .. } => (points, depth),
        _ => return Ok(shape),
    };
    let aspect = regular_aspect(kind, n, depth);
    if let BasicShape::Polygon {
        width_mm,
        height_mm,
        ..
    }
    | BasicShape::Star {
        width_mm,
        height_mm,
        ..
    } = &mut shape
        && aspect.is_finite()
        && aspect > 0.0
    {
        *height_mm = *width_mm / aspect;
    }
    shape.check().map_err(CommandError::Refused)?;
    Ok(shape)
}

/// The two ends of the line `o` on the mat, `None` for any other object.
pub(crate) fn line_ends(o: &Object) -> Option<[Point; 2]> {
    let Some(BasicShape::Line { length_mm }) = o.basic_shape else {
        return None;
    };
    let placed = o.transform.affine(o.local_bounds);
    let half = length_mm / 2.0;
    Some([
        placed * Point::new(-half, 0.0),
        placed * Point::new(half, 0.0),
    ])
}

/// Makes the line `o` run between `a` and `b` on the mat: its length,
/// turn and centre change together. A length out of range is refused and
/// changes nothing.
pub(crate) fn line_between(o: &mut Object, a: Point, b: Point) -> Result<(), CommandError> {
    let new = BasicShape::Line {
        length_mm: a.distance(b),
    };
    new.check().map_err(CommandError::Refused)?;
    let d = b - a;
    o.basic_shape = Some(new);
    shape::build(o);
    // y points down, so atan2 gives the clockwise turn on screen.
    o.transform.rotation_deg = normalize_deg(d.y.atan2(d.x).to_degrees());
    o.transform.center_mm = a.midpoint(b);
    Ok(())
}

/// Makes the one line of `named` run between the two points `ends`.
fn set_ends(
    s: &mut Session,
    named: &[ObjectId],
    [a, b]: [[f64; 2]; 2],
) -> Result<Value, CommandError> {
    let doc = &mut s.doc_mut().document;
    let [id] = named else {
        return Err(CommandError::Refused(ENDS_FOR_ONE_LINE.into()));
    };
    let o = doc.get(*id).expect("a basic shape");
    if !matches!(o.basic_shape, Some(BasicShape::Line { .. })) {
        return Err(CommandError::Refused(ENDS_FOR_ONE_LINE.into()));
    }
    let (a, b) = (Point::new(a[0], a[1]), Point::new(b[0], b[1]));
    line_between(doc.get_mut(*id).expect("a basic shape"), a, b)?;
    super::bridge::spread(doc, *id);
    Ok(json!({ "ids": ids_json(named) }))
}

command!(
    ObjectSetBasicShape,
    id: "object.set_basic_shape",
    title: "Change shape",
    mutates: true,
    params: SetBasicShapeParams,
    run: run_set,
    description: "Changes basic shapes made with object.add_basic_shape, in one undo step. Parameters: id (one shape) or ids (several shapes or groups; a group stands for every object in it), not both; neither means the current selection. Objects among them that are not basic shapes are passed by. Then either settings ({width_mm, height_mm, length_mm, corner_radius_mm, sides, points, depth}, with the meanings, ranges and refusals of object.add_basic_shape; what is left out stays) for every shape named, all or nothing, each keeping its centre on the mat; or ends_mm ([[x, y], [x, y]] in mm, on the mat) for one line on its own: its length, angle and place change together so it runs between the two points (the window's end handles send this). A resize changes the settings, never the scale, which stays 100 %. Linked copies (see object.copies) share the settings and change too, each keeping its own centre, turn and mirror. A projection (see object.project) stands for its original: settings and ends_mm change the original, each once, and the projection follows it. keep_regular (with settings): true keeps every polygon or star named regular: after the settings are taken, its height becomes its width divided by the width-to-height ratio of its regular shape with its new sides, points or depth, each shape at its own width (the window's Keep regular sends it with Sides, Points and Depth); other kinds pass it by. Every setting given must belong to the kind of every shape named. Refused: no basic shape among the objects (\"Select a shape first: only shapes have these settings.\"), a setting a shape's kind does not have (\"A {kind} has no {key}.\", for example \"A rectangle has no sides.\"), a value out of range (the texts of object.add_basic_shape; a corner radius: \"The corner radius is 0 to {max} mm for this shape.\"), ends_mm with settings, for more than one shape or for a shape that is not a line (\"ends_mm moves the two ends of one line.\"), two ends closer than 0.5 mm or farther than 3000 mm apart (\"A line stays between 0.5 and 3000 mm long.\"), and neither settings nor ends_mm given. Returns {ids: [the shapes named]}.",
);
