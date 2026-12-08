//! The section of a basic shape in the object inspector: shown above Cut
//! while the selection holds only basic shapes of one kind (a line,
//! rectangle, ellipse, polygon, star or heart). It holds the settings the
//! shape is drawn from and Convert to paths. Each typed value is one
//! `object.set_basic_shape` for all the selected shapes, so one step to
//! undo, and a value one of them refuses changes none.
//!
//! Keep regular is window state: while it is on, a typed width of a
//! polygon or star sets its height so it keeps its regular shape, a typed
//! height sets its width, and new sides, points or depth set the height
//! that keeps each shape regular at its width. It starts on for shapes
//! that are all regular, off for any other.

use egui::Ui;
use egui::emath::Numeric;
use flatcraft_core::basic_shape::{
    BasicKind, BasicShape, DEPTH, POINTS, SIDES, SIZE_MM, regular_aspect,
};
use flatcraft_core::numexpr::{Field, Kind};
use serde_json::{Value, json};

use super::super::calc::{self, Number};
use super::super::prepare::Snapshot;
use super::super::settings::set_name;
use super::super::tools::{self, Act};
use super::super::{Action, groups};
use super::blocks;

/// The section's id (its open state is remembered under it).
pub const SECTION: &str = "object.basic_shape";

/// The section's hover card.
pub const SECTION_CARD: &str = "The settings of the selected shape. It is drawn again from them, so curves and corners stay clean. Convert to paths makes plain lines of it.";

/// The labels of the rows.
pub const LENGTH: &str = "Length";
pub const WIDTH: &str = "Width";
pub const HEIGHT: &str = "Height";
pub const CORNER_RADIUS: &str = "Corner radius";
pub const KEEP_REGULAR: &str = "Keep regular";
pub const SIDES_LABEL: &str = "Sides";
pub const POINTS_LABEL: &str = "Points";
pub const DEPTH_LABEL: &str = "Depth";
/// The name of the Convert to paths button.
pub const CONVERT: &str = super::text::CONVERT;

/// The rows' cards.
pub const LENGTH_CARD: &str =
    "How long the line is, in mm. Turn it with Angle in Position and size.";
pub const WIDTH_CARD: &str =
    "How wide the shape is, in mm. The corners stay round when it changes.";
pub const HEIGHT_CARD: &str =
    "How high the shape is, in mm. The corners stay round when it changes.";
pub const CORNER_RADIUS_CARD: &str =
    "Rounds the corners, in mm. 0 keeps them sharp. It can be at most half the shorter side.";
pub const SIDES_CARD: &str =
    "How many sides: 3 to 12. 3 is a triangle, 6 a hexagon, 8 a stop sign.";
pub const POINTS_CARD: &str = "How many points the star has: 3 to 20.";
pub const DEPTH_CARD: &str =
    "Where the inner corners sit, as a share of the outer ones: 20 % is spiky, 90 % almost round.";
pub const KEEP_REGULAR_CARD: &str = "Keeps the polygon or star regular: width and height change in step, and new sides, points or depth fit the height to the width. Off, it stretches to any box. It starts on when the shape is regular.";

/// How far a height may be off the regular one for a shape to count as
/// regular, mm.
const REGULAR_TOLERANCE_MM: f64 = 0.01;

/// The Keep regular switch and the shapes it is for.
#[derive(Debug, Clone, PartialEq)]
pub struct KeepRegular {
    pub doc_id: u64,
    pub ids: Vec<u64>,
    pub on: bool,
}
pub const CONVERT_CARD: &str = "Turns the shape into plain lines. Its settings are gone then, but you can edit its shapes one by one.";

/// The accessible name of the section's header for `kind`: the ribbon's
/// shape buttons carry the plain names already.
pub const fn name(kind: BasicKind) -> &'static str {
    match kind {
        BasicKind::Line => "Line section",
        BasicKind::Rectangle => "Rectangle section",
        BasicKind::Ellipse => "Ellipse section",
        BasicKind::Polygon => "Polygon section",
        BasicKind::Star => "Star section",
        BasicKind::Heart => "Heart section",
    }
}

/// The rows of the section for `kind`, in their order.
pub const fn rows(kind: BasicKind) -> &'static [&'static str] {
    match kind {
        BasicKind::Line => &[LENGTH, CONVERT],
        BasicKind::Rectangle => &[WIDTH, HEIGHT, CORNER_RADIUS, CONVERT],
        BasicKind::Ellipse | BasicKind::Heart => &[WIDTH, HEIGHT, CONVERT],
        BasicKind::Polygon => &[
            WIDTH,
            HEIGHT,
            KEEP_REGULAR,
            SIDES_LABEL,
            CORNER_RADIUS,
            CONVERT,
        ],
        BasicKind::Star => &[
            WIDTH,
            HEIGHT,
            KEEP_REGULAR,
            POINTS_LABEL,
            DEPTH_LABEL,
            CONVERT,
        ],
    }
}

/// The basic shapes among `ids`, with their ids.
pub fn shapes<'a>(snap: &'a Snapshot, ids: &[u64]) -> Vec<(u64, &'a BasicShape)> {
    ids.iter()
        .filter_map(|id| Some((*id, snap.object(*id)?.basic_shape.as_ref()?)))
        .collect()
}

/// True when every selected object is a basic shape of one kind, so the
/// section shows.
pub fn shows(snap: &Snapshot, ids: &[u64]) -> bool {
    let found = shapes(snap, ids);
    !ids.is_empty()
        && snap.inside.is_none()
        && found.len() == ids.len()
        && found.iter().all(|(_, s)| s.kind() == found[0].1.kind())
}

/// "50 x 30 mm", "50 mm" for a line, or "3 shapes".
pub fn summary(shapes: &[(u64, &BasicShape)]) -> String {
    let n = |v: f64| tools::trim_number((v * 10.0).round() / 10.0);
    match shapes {
        [(_, BasicShape::Line { length_mm })] => format!("{} mm", n(*length_mm)),
        [(_, s)] => {
            let (w, h) = s.size();
            format!("{} x {} mm", n(w), n(h))
        }
        many => format!("{} shapes", many.len()),
    }
}

/// The value all `values` share, or `None` when they differ.
fn common<T: PartialEq>(mut values: impl Iterator<Item = T>) -> Option<T> {
    let first = values.next()?;
    values.all(|v| v == first).then_some(first)
}

fn corner_radius(s: &BasicShape) -> f64 {
    match *s {
        BasicShape::Rectangle {
            corner_radius_mm, ..
        }
        | BasicShape::Polygon {
            corner_radius_mm, ..
        } => corner_radius_mm,
        _ => 0.0,
    }
}

fn count(s: &BasicShape) -> u8 {
    match *s {
        BasicShape::Polygon { sides, .. } => sides,
        BasicShape::Star { points, .. } => points,
        _ => 0,
    }
}

fn depth(s: &BasicShape) -> f64 {
    match *s {
        BasicShape::Star { depth, .. } => depth,
        _ => 0.0,
    }
}

/// Width divided by height of the regular shape, when all the shapes
/// share one.
fn shared_aspect(shapes: &[(u64, &BasicShape)]) -> Option<f64> {
    common(
        shapes
            .iter()
            .map(|(_, s)| regular_aspect(s.kind(), count(s), depth(s))),
    )
    .filter(|a| a.is_finite() && *a > 0.0)
}

/// True when every shape of `shapes` is a regular polygon or star: its
/// height is its width over its regular aspect.
pub fn all_regular(shapes: &[(u64, &BasicShape)]) -> bool {
    !shapes.is_empty()
        && shapes.iter().all(|(_, s)| {
            let a = regular_aspect(s.kind(), count(s), depth(s));
            let (w, h) = s.size();
            matches!(s.kind(), BasicKind::Polygon | BasicKind::Star)
                && a.is_finite()
                && a > 0.0
                && (h - w / a).abs() <= REGULAR_TOLERANCE_MM
        })
}

/// The section, for the shapes `ids` (the selection, all basic shapes of
/// one kind). `keep` is the Keep regular switch; for other shapes than
/// the ones it was for, it starts again.
pub fn section(
    ui: &mut Ui,
    keep: &mut Option<KeepRegular>,
    snap: &Snapshot,
    ids: &[u64],
    actions: &mut Vec<Action>,
) {
    let shapes = shapes(snap, ids);
    let Some((_, first)) = shapes.first() else {
        return;
    };
    let kind = first.kind();
    let state = match keep.take() {
        Some(k) if k.doc_id == snap.doc_id && k.ids == ids => k,
        _ => KeepRegular {
            doc_id: snap.doc_id,
            ids: ids.to_vec(),
            on: all_regular(&shapes),
        },
    };
    let keep_regular = &mut keep.insert(state).on;
    blocks::section_named(
        ui,
        SECTION,
        kind.name(),
        name(kind),
        SECTION_CARD,
        &summary(&shapes),
        true,
        |ui| body(ui, keep_regular, snap, &shapes, actions),
        None,
    );
}

fn body(
    ui: &mut Ui,
    keep_regular: &mut bool,
    snap: &Snapshot,
    shapes: &[(u64, &BasicShape)],
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    let ids: Vec<u64> = shapes.iter().map(|(id, _)| *id).collect();
    let kind = shapes[0].1.kind();
    let all = rows(kind);
    // The rows with a label column: Keep regular is a switch, Convert a
    // button.
    let labelled: Vec<&str> = all
        .iter()
        .copied()
        .filter(|l| *l != KEEP_REGULAR && *l != CONVERT)
        .collect();
    blocks::labels(ui, &labelled);
    let send = |settings: Value, actions: &mut Vec<Action>| {
        actions.push(Action::run(
            doc_id,
            "object.set_basic_shape",
            json!({ "ids": ids, "settings": settings }),
        ));
    };
    // A new count or depth keeps each polygon or star regular at its own
    // width, while Keep regular is on.
    let refit = *keep_regular && matches!(kind, BasicKind::Polygon | BasicKind::Star);
    let send_count = |settings: Value, actions: &mut Vec<Action>| {
        actions.push(Action::run(
            doc_id,
            "object.set_basic_shape",
            json!({ "ids": ids, "settings": settings, "keep_regular": refit }),
        ));
    };
    let size = Field::length().range(*SIZE_MM.start(), *SIZE_MM.end());
    let salt = (doc_id, ids.as_slice());
    for label in all {
        match *label {
            LENGTH => {
                let (v, mixed) = value(shapes, |s| s.size().0);
                if let Some(v) = field_row(ui, LENGTH, LENGTH_CARD, salt, (v, mixed), size, "mm") {
                    send(json!({ "length_mm": v }), actions);
                }
            }
            WIDTH => {
                let (v, mixed) = value(shapes, |s| s.size().0);
                if let Some(w) = field_row(ui, WIDTH, WIDTH_CARD, salt, (v, mixed), size, "mm") {
                    match regular(*keep_regular, kind, shapes) {
                        Some(a) => send(json!({ "width_mm": w, "height_mm": w / a }), actions),
                        None => send(json!({ "width_mm": w }), actions),
                    }
                }
            }
            HEIGHT => {
                let (v, mixed) = value(shapes, |s| s.size().1);
                if let Some(h) = field_row(ui, HEIGHT, HEIGHT_CARD, salt, (v, mixed), size, "mm") {
                    match regular(*keep_regular, kind, shapes) {
                        Some(a) => send(json!({ "width_mm": h * a, "height_mm": h }), actions),
                        None => send(json!({ "height_mm": h }), actions),
                    }
                }
            }
            CORNER_RADIUS => {
                // Only the sign is checked here: the largest radius
                // depends on the shape, so the engine refuses one too big
                // with its message.
                let (v, mixed) = value(shapes, corner_radius);
                let field = Field::length().range(0.0, *SIZE_MM.end());
                if let Some(r) = field_row(
                    ui,
                    CORNER_RADIUS,
                    CORNER_RADIUS_CARD,
                    salt,
                    (v, mixed),
                    field,
                    "mm",
                ) {
                    send(json!({ "corner_radius_mm": r }), actions);
                }
            }
            SIDES_LABEL | POINTS_LABEL => {
                let (card, range, key) = if *label == SIDES_LABEL {
                    (SIDES_CARD, SIDES, "sides")
                } else {
                    (POINTS_CARD, POINTS, "points")
                };
                let first = count(shapes[0].1);
                let mixed = common(shapes.iter().map(|(_, s)| count(s))).is_none();
                let field = Field::plain()
                    .integer()
                    .range(f64::from(*range.start()), f64::from(*range.end()));
                if let Some(n) = field_row(ui, label, card, salt, (first, mixed), field, "") {
                    send_count(json!({ key: n }), actions);
                }
            }
            DEPTH_LABEL => {
                let (v, mixed) = value(shapes, |s| depth(s) * 100.0);
                let field =
                    Field::new(Kind::Percent).range(DEPTH.start() * 100.0, DEPTH.end() * 100.0);
                if let Some(d) =
                    field_row(ui, DEPTH_LABEL, DEPTH_CARD, salt, (v, mixed), field, "%")
                {
                    send_count(json!({ "depth": d / 100.0 }), actions);
                }
            }
            KEEP_REGULAR => {
                if blocks::switch_row(ui, KEEP_REGULAR, KEEP_REGULAR_CARD, *keep_regular, None)
                    .clicked()
                {
                    *keep_regular = !*keep_regular;
                }
            }
            CONVERT => {
                // Dimmed as the menus dim it (inside an Auto-copy group).
                let why = tools::by_act(Act::ConvertToPaths).blocked_for(snap, &ids);
                blocks::actions_row(ui, "", SECTION_CARD, |ui| {
                    let r = ui.add_enabled(why.is_none(), egui::Button::new(CONVERT));
                    set_name(ui, &r, CONVERT);
                    groups::card(&r, CONVERT, CONVERT_CARD, why, false);
                    if r.clicked() && why.is_none() {
                        actions.push(tools::convert_to_paths_action(doc_id, &ids));
                    }
                });
            }
            _ => {}
        }
    }
}

/// The first shape's value of `get` and whether the shapes differ.
fn value(shapes: &[(u64, &BasicShape)], get: impl Fn(&BasicShape) -> f64) -> (f64, bool) {
    let first = get(shapes[0].1);
    let mixed = shapes.iter().any(|(_, s)| get(s) != first);
    (first, mixed)
}

/// The aspect a typed width or height keeps: Keep regular on, a polygon
/// or star, and one regular shape for all of them (else the typed side
/// changes alone).
fn regular(on: bool, kind: BasicKind, shapes: &[(u64, &BasicShape)]) -> Option<f64> {
    (on && matches!(kind, BasicKind::Polygon | BasicKind::Star))
        .then(|| shared_aspect(shapes))
        .flatten()
}

/// A row with a number field named `label`, showing `value` (empty while
/// the shapes differ), with `unit` after it. The typed value when it
/// changed. The edit is kept per document and shapes, so it never lands
/// on another selection.
fn field_row<T: Numeric + PartialEq>(
    ui: &mut Ui,
    label: &str,
    card: &str,
    salt: (u64, &[u64]),
    (value, mixed): (T, bool),
    field: Field,
    unit: &str,
) -> Option<T> {
    let card = format!("{card} {}", calc::hint(field.kind));
    let mut v = value;
    let mut typed = false;
    blocks::row(ui, label, &card, None, |ui| {
        let w = if unit.is_empty() {
            ui.available_width()
        } else {
            ui.available_width() - unit_width(ui, unit) - ui.spacing().item_spacing.x
        };
        let spec = Number::new(field)
            .decimals(0, 2)
            .unit(unit)
            .mixed(mixed)
            .width(w);
        let (r, t) = calc::number(
            ui,
            ("flatcraft-basic-shape", salt, label),
            true,
            &mut v,
            &spec,
        );
        typed = t;
        r
    });
    (typed && (v != value || mixed)).then_some(v)
}

/// How wide `unit` is after a field.
fn unit_width(ui: &Ui, unit: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(unit.into(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x
        .ceil()
}
