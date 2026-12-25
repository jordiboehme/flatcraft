//! Line style commands: `object.set_line_style` sets how the lines of whole
//! objects are cut, `shape.set_line_style` sets it for single lines inside
//! one object (see [`flatcraft_core::line_style`] and
//! [`crate::line_styles`]).

use flatcraft_core::document::{Document, MAX_STEPS, Object, ObjectId, Step, StepId, Tool};
use flatcraft_core::line_style::{LineStyle, RingId};
use flatcraft_core::shapes::{ShapeIndex, ShapeRef};
use serde::Deserialize;
use serde_json::{Value, json};

use super::shapes::{ShapeRefParam, out_of_range, target_for_styles};
use super::{command, ids_json, resolve_ids};
use crate::session::{CommandError, Origin, Session};
use crate::shapes::view::index_now;

/// Why `object.set_line_style` refuses a test pattern named alone.
pub const PATTERN_STYLE: &str = "A test pattern is cut as it is, so its lines stay Solid.";

/// A line style by its key.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StyleParam {
    Cut,
    Fold,
    TearOff,
    Dashed,
    None,
}

/// A line style by its key, or `object` for the style of the object.
#[derive(Debug, Clone, Copy, PartialEq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum LineStyleParam {
    Object,
    Cut,
    Fold,
    TearOff,
    Dashed,
    None,
}

/// The lengths a command may give with a style.
struct Lengths<'a> {
    cut_mm: Option<f64>,
    gap_mm: Option<f64>,
    pattern_mm: Option<&'a [f64]>,
    offset_mm: Option<f64>,
}

impl Lengths<'_> {
    /// The names of the lengths given, in a fixed order.
    fn given(&self) -> Vec<&'static str> {
        [
            ("cut_mm", self.cut_mm.is_some()),
            ("gap_mm", self.gap_mm.is_some()),
            ("pattern_mm", self.pattern_mm.is_some()),
            ("offset_mm", self.offset_mm.is_some()),
        ]
        .into_iter()
        .filter_map(|(name, set)| set.then_some(name))
        .collect()
    }
}

/// Refused: `name` (a style's name, or "The object's style") has no
/// `length`.
fn no_length(name: &str, length: &str) -> CommandError {
    CommandError::Refused(format!(
        "{name} has no {length}. cut_mm and gap_mm go with fold and tear_off, pattern_mm and offset_mm with dashed."
    ))
}

/// The style `key` with the lengths given, the preset's where one is left
/// out. Refused for a length the style does not have and for a value out
/// of range.
fn style_of(key: StyleParam, l: &Lengths) -> Result<LineStyle, CommandError> {
    let mut style = match key {
        StyleParam::Cut => LineStyle::Cut,
        StyleParam::Fold => LineStyle::fold(),
        StyleParam::TearOff => LineStyle::tear_off(),
        StyleParam::Dashed => LineStyle::dashed(),
        StyleParam::None => LineStyle::None,
    };
    let own: &[&str] = match key {
        StyleParam::Cut | StyleParam::None => &[],
        StyleParam::Fold | StyleParam::TearOff => &["cut_mm", "gap_mm"],
        StyleParam::Dashed => &["pattern_mm", "offset_mm"],
    };
    if let Some(length) = l.given().into_iter().find(|g| !own.contains(g)) {
        return Err(no_length(style.name(), length));
    }
    match &mut style {
        LineStyle::Fold { cut_mm, gap_mm } | LineStyle::TearOff { cut_mm, gap_mm } => {
            *cut_mm = l.cut_mm.unwrap_or(*cut_mm);
            *gap_mm = l.gap_mm.unwrap_or(*gap_mm);
        }
        LineStyle::Dashed {
            pattern_mm,
            offset_mm,
        } => {
            if let Some(p) = l.pattern_mm {
                *pattern_mm = p.to_vec();
            }
            *offset_mm = l.offset_mm.unwrap_or(*offset_mm);
        }
        LineStyle::Cut | LineStyle::None => {}
    }
    style.check().map_err(CommandError::Refused)?;
    Ok(style)
}

/// The style a line whose style is `now` (in its object's units) gets
/// from `given` (checked by [`style_of`], mat mm), in its object's units:
/// `scale` is the object's [`crate::line_styles::pattern_scale`]. A line
/// that has the style already keeps the lengths left out; another takes
/// the preset's.
fn on_line(given: &LineStyle, l: &Lengths, now: &LineStyle, scale: f64) -> LineStyle {
    if std::mem::discriminant(given) != std::mem::discriminant(now) {
        return crate::line_styles::unscaled(given, scale);
    }
    let mut style = now.clone();
    match &mut style {
        LineStyle::Fold { cut_mm, gap_mm } | LineStyle::TearOff { cut_mm, gap_mm } => {
            *cut_mm = l.cut_mm.unwrap_or(*cut_mm);
            *gap_mm = l.gap_mm.unwrap_or(*gap_mm);
        }
        LineStyle::Dashed {
            pattern_mm,
            offset_mm,
        } => {
            if let Some(p) = l.pattern_mm {
                *pattern_mm = p.iter().map(|v| v / scale).collect();
            }
            if let Some(o) = l.offset_mm {
                *offset_mm = o / scale;
            }
        }
        LineStyle::Cut | LineStyle::None => {}
    }
    style
}

/// How an exception names ring `ring` of `o` (whose base rings `index`
/// holds): by its place in a basic shape, else by its key.
pub(crate) fn ring_id(o: &Object, index: &ShapeIndex, ring: usize) -> RingId {
    if o.basic_shape.is_some() {
        RingId::Index(ring)
    } else {
        RingId::Ring(index.rings[ring].key)
    }
}

/// The style of ring `ring` of `o` as replies give it: its exception's
/// `{kind, ...}`, or `"object"` when it has the object's style. A text and
/// handwriting have the object's style only.
pub(crate) fn ring_style_json(o: &Object, index: &ShapeIndex, ring: usize) -> Value {
    if o.text.is_some() || o.handwriting.is_some() {
        return json!("object");
    }
    o.line_styles
        .get(&ring_id(o, index, ring))
        .map_or_else(|| json!("object"), |s| mat_json(o, s))
}

/// A style of `o` as replies give it, a dash pattern in mm on the mat.
pub(crate) fn mat_json(o: &Object, style: &LineStyle) -> Value {
    let scale = crate::line_styles::pattern_scale(&o.transform);
    style_json(&crate::line_styles::scaled(style, scale))
}

/// A style as replies give it: `{kind, ...}` with its lengths.
pub(crate) fn style_json(style: &LineStyle) -> Value {
    serde_json::to_value(style).unwrap_or(Value::Null)
}

/// The exceptions of `o` for `document.state`: `[{shape: {shape, hole?},
/// style}]`, in the order they were set. One whose ring is not there is
/// left out; a text and handwriting have none.
pub(crate) fn exceptions_json(o: &Object) -> Value {
    if o.line_styles.is_empty() || o.text.is_some() || o.handwriting.is_some() {
        return json!([]);
    }
    let index = index_now(o);
    let rows: Vec<Value> = o
        .line_styles
        .list
        .iter()
        .filter_map(|e| {
            let ring = match e.at {
                RingId::Index(i) => (i < index.rings.len()).then_some(i)?,
                RingId::Ring(k) => index.rings.iter().position(|r| r.key == k)?,
            };
            Some(json!({ "shape": index.ref_of(ring), "style": mat_json(o, &e.style) }))
        })
        .collect();
    Value::Array(rows)
}

/// What every line style command says about the styles.
macro_rules! styles_text {
    () => {
        "The styles: cut (the default: the whole line is cut through), fold (short cuts with gaps of material, to fold along; cut_mm 1 and gap_mm 2 unless given), tear_off (a perforation to tear along; cut_mm 2 and gap_mm 0.5 unless given), dashed (a pattern of dash, gap, dash, gap repeated along the line, for looks or as a file says; pattern_mm [3, 2] and offset_mm 0 unless given) and none (the line is not cut in this step; the canvas draws it faint and dotted). Fold and tear_off fit a whole number of cuts and gaps between corners, stretching or shrinking them a little so each run ends cleanly: fold ends with material at both ends of a run, tear_off with a cut, and its two runs meet in one L-shaped cut through a corner. dashed is not fitted: the pattern runs from the start of the line round every corner, starting offset_mm into the pattern. Lengths are mm on the mat as given, whatever the object's scale: cut_mm and gap_mm 0.1 to 100; pattern_mm 2 to 16 lengths, an even number, each 0.1 to 100; offset_mm any number. A dash pattern is kept in the object's own units, so it grows and shrinks with a later resize of the object, as a dash pattern from a file does; the replies, object.shapes and document.state give it in mm on the mat. A cut shorter than the minimum dash (1 mm on a Silhouette) is made that long when it is cut, and document.check says so (dash_too_short). Merged outline and Visible outline make new outlines across objects, so only the object's own style applies there; the per-line styles stay saved and work again in Object outlines and All lines. Only lines that are cut through (cut) separate material: fold, tear_off, dashed and none lines hold it together, so weeding, floating islands and Auto bridges treat them as not cut. A pen step draws the styles too (a dashed guide line, none to leave a line out). Linked copies (see object.copies) share their styles and change in the same step; a projection (see object.project) keeps its own styles, apart from its original."
    };
}

/// What every line style command refuses.
macro_rules! refusals_text {
    () => {
        "a length the style does not have (\"{Style} has no {length}. cut_mm and gap_mm go with fold and tear_off, pattern_mm and offset_mm with dashed.\", for example \"Solid has no gap_mm. ...\", as the window calls the style cut Solid), a length out of range (\"A dash or gap is 0.1 to 100 mm long.\"), a pattern of the wrong size (\"A dash pattern has 2 to 16 lengths, an even number: dash, gap, dash, gap.\") and a length that is not a number (\"A line style length is not a number.\")"
    };
}

// ---------------------------------------------------------------- object.set_line_style

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetLineStyleParams {
    /// The objects (or groups) to change; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// cut, fold, tear_off, dashed or none.
    pub style: StyleParam,
    /// The length of each cut in mm, 0.1 to 100 (fold and tear_off; default 1 for fold, 2 for tear_off).
    #[schemars(range(min = 0.1, max = 100))]
    pub cut_mm: Option<f64>,
    /// The length of each gap in mm, 0.1 to 100 (fold and tear_off; default 2 for fold, 0.5 for tear_off).
    #[schemars(range(min = 0.1, max = 100))]
    pub gap_mm: Option<f64>,
    /// The dash pattern in mm on the mat, dash, gap, dash, gap: 2 to 16 lengths, an even number, each 0.1 to 100 (dashed; default [3, 2]).
    #[schemars(inner(range(min = 0.1, max = 100)))]
    pub pattern_mm: Option<Vec<f64>>,
    /// How far into the pattern the line starts, in mm on the mat; a negative one counts back from its end (dashed; default 0).
    pub offset_mm: Option<f64>,
}

fn run_set(s: &mut Session, p: SetLineStyleParams, _: Origin) -> Result<Value, CommandError> {
    let lengths = Lengths {
        cut_mm: p.cut_mm,
        gap_mm: p.gap_mm,
        pattern_mm: p.pattern_mm.as_deref(),
        offset_mm: p.offset_mm,
    };
    let given = style_of(p.style, &lengths)?;
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &mut s.doc_mut().document;
    let rest = super::bridge::without_bridges(doc, &ids, super::bridge::NO_CUT)?;
    let named: Vec<ObjectId> = rest
        .into_iter()
        .filter(|id| doc.get(*id).is_none_or(|o| o.test_pattern.is_none()))
        .collect();
    if named.is_empty() {
        return Err(CommandError::Refused(PATTERN_STYLE.into()));
    }
    let mut done: Vec<ObjectId> = Vec::new();
    for id in &named {
        if done.contains(id) {
            continue;
        }
        let o = super::object_mut(doc, *id)?;
        let scale = crate::line_styles::pattern_scale(&o.transform);
        let style = on_line(&given, &lengths, &o.line_style, scale);
        o.line_styles.drop_equal_to(&style);
        o.line_style = style;
        // Linked copies share the styles.
        doc.spread_shared(*id);
        for m in doc.members(*id) {
            if !done.contains(&m) {
                done.push(m);
            }
        }
    }
    Ok(json!({ "ids": ids_json(&done) }))
}

command!(
    ObjectSetLineStyle,
    id: "object.set_line_style",
    title: "Line style",
    mutates: true,
    params: SetLineStyleParams,
    run: run_set,
    description: concat!(
        "Sets the line style of whole objects: how their lines are cut, in one undo step. Parameters: ids (objects or groups; a group stands for every object in it; an empty list means the current selection), style (cut, fold, tear_off, dashed or none), and the lengths of the style: cut_mm and gap_mm (fold and tear_off), pattern_mm and offset_mm (dashed); a length left out keeps the one a line has when it has that style already, else takes the style's preset. ",
        styles_text!(),
        " Every line of the object gets the style, except the lines that have a style of their own (see shape.set_line_style); one of those that now equals the new style is dropped, so it follows the object from then on. A text or handwriting takes one style for all of it. Bridges and test patterns are passed by (a bridge cuts nothing of its own, and a test pattern is cut as it is). Refused, and nothing changes: only bridges named (\"A bridge has no cut of its own. It changes the cuts of the shapes under it.\"), only test patterns, or test patterns and bridges, named (\"A test pattern is cut as it is, so its lines stay Solid.\"), ",
        refusals_text!(),
        ". Returns {ids: [the objects changed, their linked copies included]}."
    ),
);

// ---------------------------------------------------------------- shape.set_line_style

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeSetLineStyleParams {
    /// The object.
    pub id: u64,
    /// The lines to change, as object.shapes lists them: {shape} for a shape's outer line (or an open line), {shape, hole} for a hole.
    pub shapes: Vec<ShapeRefParam>,
    /// cut, fold, tear_off, dashed or none; object takes the lines back to the object's style.
    pub style: LineStyleParam,
    /// The length of each cut in mm, 0.1 to 100 (fold and tear_off; default 1 for fold, 2 for tear_off).
    #[schemars(range(min = 0.1, max = 100))]
    pub cut_mm: Option<f64>,
    /// The length of each gap in mm, 0.1 to 100 (fold and tear_off; default 2 for fold, 0.5 for tear_off).
    #[schemars(range(min = 0.1, max = 100))]
    pub gap_mm: Option<f64>,
    /// The dash pattern in mm on the mat, dash, gap, dash, gap: 2 to 16 lengths, an even number, each 0.1 to 100 (dashed; default [3, 2]).
    #[schemars(inner(range(min = 0.1, max = 100)))]
    pub pattern_mm: Option<Vec<f64>>,
    /// How far into the pattern the line starts, in mm on the mat; a negative one counts back from its end (dashed; default 0).
    pub offset_mm: Option<f64>,
}

fn run_shape_set(
    s: &mut Session,
    p: ShapeSetLineStyleParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let lengths = Lengths {
        cut_mm: p.cut_mm,
        gap_mm: p.gap_mm,
        pattern_mm: p.pattern_mm.as_deref(),
        offset_mm: p.offset_mm,
    };
    let key = match p.style {
        LineStyleParam::Object => None,
        LineStyleParam::Cut => Some(StyleParam::Cut),
        LineStyleParam::Fold => Some(StyleParam::Fold),
        LineStyleParam::TearOff => Some(StyleParam::TearOff),
        LineStyleParam::Dashed => Some(StyleParam::Dashed),
        LineStyleParam::None => Some(StyleParam::None),
    };
    let given = match key {
        Some(k) => Some(style_of(k, &lengths)?),
        None => match lengths.given().first() {
            Some(length) => return Err(no_length("The object's style", length)),
            None => None,
        },
    };
    let (id, view) = target_for_styles(s, p.id)?;
    if p.shapes.is_empty() {
        return Err(CommandError::InvalidParams(
            "give at least one shape in shapes; object.shapes lists them".into(),
        ));
    }
    // Every named line on its own: an outer ring does not stand for its
    // holes, and naming both sets both.
    let mut rings: Vec<(ShapeRef, usize)> = Vec::with_capacity(p.shapes.len());
    for r in &p.shapes {
        let r = ShapeRef::from(*r);
        let ring = view
            .index
            .ring_of(r)
            .ok_or_else(|| CommandError::Refused(out_of_range(&view.name, r, &view.index)))?;
        rings.push((r, ring));
    }
    rings.sort_unstable();
    rings.dedup();
    let doc = &mut s.doc_mut().document;
    let o = super::object_mut(doc, id)?;
    let object = o.line_style.clone();
    let scale = crate::line_styles::pattern_scale(&o.transform);
    let mut last = None;
    for (_, ring) in &rings {
        let at = ring_id(o, &view.index, *ring);
        let style = given.as_ref().map(|g| {
            let now = crate::line_styles::style_of_ring(o, *ring);
            on_line(g, &lengths, &now, scale)
        });
        o.line_styles.set(at, style.clone(), &object);
        last = style;
    }
    doc.spread_shared(id);
    let shapes: Vec<ShapeRef> = rings.into_iter().map(|(r, _)| r).collect();
    // In mat mm, as given.
    let style = last
        .map(|s| crate::line_styles::scaled(&s, scale))
        .as_ref()
        .map_or_else(|| json!("object"), style_json);
    Ok(json!({ "id": id.0, "shapes": shapes, "style": style }))
}

command!(
    ShapeSetLineStyle,
    id: "shape.set_line_style",
    title: "Line style of lines",
    mutates: true,
    params: ShapeSetLineStyleParams,
    run: run_shape_set,
    description: concat!(
        "Sets the line style of single lines inside one object, in one undo step: they get a style of their own, apart from the object's (see object.set_line_style for the object's). Parameters: id (the object), shapes (the lines, as object.shapes numbers them: {shape} is the shape's outer line, or an open line, and only that line; {shape, hole} is one hole; naming a shape and its hole sets both), style (cut, fold, tear_off, dashed or none, or object: the lines take the object's style again and lose their own) and the lengths of the style: cut_mm and gap_mm (fold and tear_off), pattern_mm and offset_mm (dashed); a length left out keeps the one a line has when it has that style already, else takes the style's preset. A style equal to the object's is the same as object: the line keeps no style of its own. object.shapes and document.state list the styles of the lines. ",
        styles_text!(),
        " A line keeps its style through shape edits, Trace again and Reload while it can be found again; when it cannot, its style is reset to the object's and the reply of that command says so (line_styles_reset). Works inside a basic shape too (see object.add_basic_shape; its lines are found by their place, so a resize never loses a style). Refused, and nothing changes, for a group id, a test pattern, a bridge, a linked outline, a text (\"Text is edited as words. Convert it to paths first, then edit its shapes.\": object.text_to_paths; a text takes a style for the whole text with object.set_line_style), handwriting (\"Handwriting has no shapes to edit. Convert it to paths first.\": object.text_to_paths; it takes one style for all of it too), a picture not traced yet, an object without lines, an empty shapes list, a shape or hole that does not exist (\"There is no shape {n} in '{name}'. ...\"), ",
        refusals_text!(),
        ", and lengths with object (\"The object's style has no {length}. ...\"). Returns {id, shapes: [{shape, hole?}] (the lines set, sorted, each once), style ({kind, ...} with its lengths, or \"object\")}."
    ),
);

// ---------------------------------------------------------------- shape.move_to_step

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ShapeMoveToStepParams {
    /// The object, or a projection of it.
    pub id: u64,
    /// The lines to move, as object.shapes lists them: {shape} for a shape's outer line (or an open line), {shape, hole} for a hole.
    pub shapes: Vec<ShapeRefParam>,
    /// The step to move them to (see steps.list). Give this or new_step.
    pub step: Option<u32>,
    /// True: move them to a new step right after the object's step, with its tool and settings. Give this or step.
    #[serde(default)]
    pub new_step: bool,
}

fn run_move_to_step(
    s: &mut Session,
    p: ShapeMoveToStepParams,
    _: Origin,
) -> Result<Value, CommandError> {
    use crate::line_styles::{MOVE_GROUP, MOVE_NO_LINES, move_to_step};
    if s.doc().document.group_node(ObjectId(p.id)).is_some() {
        return Err(CommandError::Refused(MOVE_GROUP.into()));
    }
    if p.shapes.is_empty() {
        return Err(CommandError::Refused(MOVE_NO_LINES.into()));
    }
    match (p.step, p.new_step) {
        (Some(_), true) => {
            return Err(CommandError::InvalidParams(
                "give step or new_step: true, not both".into(),
            ));
        }
        (None, false) => {
            return Err(CommandError::InvalidParams(
                "give step (see steps.list) or new_step: true".into(),
            ));
        }
        (Some(step), false) => crate::steps::exists(&s.doc().document, StepId(step))?,
        (None, true) => {}
    }
    let (id, view) = target_for_styles(s, p.id)?;
    let mut rings: Vec<usize> = Vec::with_capacity(p.shapes.len());
    for r in &p.shapes {
        let r = ShapeRef::from(*r);
        let ring = view
            .index
            .ring_of(r)
            .ok_or_else(|| CommandError::Refused(out_of_range(&view.name, r, &view.index)))?;
        rings.push(ring);
    }
    // For a new step after a pen step without a picked pen.
    let mut new_pen = s.doc().document.job.primary().clone();
    super::steps::start_new_pen(s, &mut new_pen);
    let document = &mut s.doc_mut().document;
    let target = match p.step {
        Some(step) => StepId(step),
        None => new_step_after(document, id, &new_pen)?,
    };
    let moved = move_to_step(document, id, &rings, target)?;
    let st = s.doc_mut();
    for r in &moved.removed {
        st.selection.remove(r);
    }
    Ok(json!({
        "step": target.0,
        "member": moved.member.0,
        "members": ids_json(&moved.members),
        "created": moved.created,
        "removed": ids_json(&moved.removed),
    }))
}

/// Adds a step right after the step of object `id`, with that step's
/// material, speed, force, passes, blade setting and tool (a pen step
/// starts as steps.add starts one). The active step stays as it is.
fn new_step_after(
    doc: &mut Document,
    id: ObjectId,
    new_pen: &Step,
) -> Result<StepId, CommandError> {
    if doc.job.steps.len() >= MAX_STEPS {
        return Err(CommandError::Refused(crate::steps::TOO_MANY.into()));
    }
    let after = super::object_mut(doc, id)?.step;
    let mut step = doc.job.new_step(after);
    if let Some(from) = doc.job.step(after) {
        if from.tool == Tool::Pen && from.tool_id.is_some() {
            // The same pen, with the speed and force it draws with.
            step.take_tool(from);
            (step.speed, step.force) = (from.speed, from.force);
            step.passes = None;
            step.blade_setting = None;
            step.values_for = None;
        } else if from.tool == Tool::Pen {
            step.take_tool(new_pen);
            (step.speed, step.force) = (new_pen.speed, new_pen.force);
            (step.passes, step.blade_setting, step.values_for) = (None, None, None);
        }
    }
    let new = step.id;
    let active = doc.active_step();
    let at = doc
        .job
        .index_of(after)
        .map_or(doc.job.steps.len(), |i| i + 1);
    doc.job.steps.insert(at, step);
    // Step ids are used again: the new step starts shown.
    doc.step_view.hidden.remove(&new);
    doc.step_view.active = active;
    Ok(new)
}

command!(
    ShapeMoveToStep,
    id: "shape.move_to_step",
    title: "Move lines to step",
    mutates: true,
    params: ShapeMoveToStepParams,
    run: run_move_to_step,
    description: "Moves single lines of one object into another step, in one undo step: there they are cut with the style they have here, and here they become none (not cut). Use it when some lines need another tool, material or setting, for example the fold lines of a box net scored in a step of their own, or lines drawn with a pen. Parameters: id (the object, or a projection of it), shapes (the lines, as object.shapes numbers them: {shape} is the shape's outer line, or an open line, and only that line; {shape, hole} is one hole), and one of step (the step to move them to, see steps.list) or new_step: true (a new step right after the object's step, with its tool, material, speed, force, passes and blade setting; a new pen step starts at force 10 and speed 5 as in steps.add; the active step stays as it is: make it active with steps.show). The lines go to the object's live copy in that step: its original, or its projection (see object.project). When it has none, a projection is made there that cuts only these lines (its own style is none, and the moved lines have a style of their own). To move lines back, give the projection and the step of the original. The lines of an object with linked copies (see object.copies) move for every copy alike, since linked copies share their styles: each copy gets, or reuses, its own projection in that step, and moving back removes each projection left with nothing to cut. A linked copy made later (object.copies, object.duplicate, a paste that joins the set, an Auto-copy group) gets its own projection in every step where its linked copies have one, with the same styles; one deleted by hand is not made again, and document.check then reports its lines (lines_cut_nowhere). A projection with no line left to cut is removed. Such a projection (its own style none) is deleted with its original, in the same undo step, and one that lands in its original's step (steps.remove) gives its lines back to the original and is removed. A line that is none or hidden here is passed by. A projection keeps its own styles, so the moved lines can get another style there (shape.set_line_style on the projection). When a retrace or reload cannot find a moved line in the projection again, the line is cut in the original again and the reply of that command says so (line_styles_reset); this holds while the original's lines keep their shape, else the line is cut in no step and document.check reports it (lines_cut_nowhere). Refused, and nothing changes, for a group id (\"Lines move one object at a time. Go inside one object and pick its lines.\"), an empty shapes list (\"Pick lines inside the object first.\"), the object's own step (\"These lines are in this step already. Pick another step.\"), lines that are all none or hidden here (\"These lines are not cut in this step, so there is nothing to move.\"), an object whose linked copies are not all in one step (\"Linked copies of this object sit in other steps. Move lines works when they are all in one step.\"), lines that cannot be placed in that step for every linked copy (\"These lines could not be placed in that step for every linked copy, so nothing was moved.\"), a test pattern, a bridge, a linked outline, a text, handwriting, a picture not traced yet, an object without lines, a shape or hole that does not exist (\"There is no shape {n} in '{name}'. ...\"), a step that does not exist (\"Step <id> does not exist.\"), new_step when the project has 9 steps (\"A project has at most 9 steps.\"), and both or neither of step and new_step. Returns {step (the step the lines went to), member (the object there that cuts the lines of id), members: [id] (the object there for every linked copy whose lines moved, member among them), created (true: that projection was made now), removed: [id] (projections removed because they had no line left to cut)}.",
);
