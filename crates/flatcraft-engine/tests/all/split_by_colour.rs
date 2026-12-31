//! Split by colour: `object.split_by_colour` makes one step per colour of
//! an imported design, every line lands in exactly one of them, and the
//! cut stays what it was.

use crate::common;

use common::{
    DONKEY, Dirs, dirs, import_svg, move_in, placed_rings, placed_rings_of, run, session,
};
use flatcraft_core::colour::parse_hex;
use flatcraft_core::document::{Document, KeepMode, Object, ObjectId, Source, Step, StepId};
use flatcraft_core::line_style::LineStyle;
use flatcraft_core::project::{self, Archive};
use flatcraft_engine::colours::{
    FOLLOWED, IN_GROUP, MIXED, NO_COLOURS, NO_ROOM, ONE_COLOUR, TOO_MANY_COLOURS,
};
use flatcraft_engine::session::{CommandError, Origin, Session};
use kurbo::Point;
use serde_json::{Value, json};

fn rgb(hex: &str) -> [u8; 3] {
    parse_hex(&format!("#{hex}")).unwrap()
}

/// An SVG page 200 x 60 mm with `body` in it.
fn page(body: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="60mm" viewBox="0 0 200 60">{body}</svg>"##
    )
}

/// 10 mm squares side by side, one per fill.
fn squares(fills: &[&str]) -> String {
    let body: String = fills
        .iter()
        .enumerate()
        .map(|(k, fill)| {
            let x = k * 12;
            format!(r##"<path d="M{x} 0h10v10h-10Z" fill="#{fill}"/>"##)
        })
        .collect();
    page(&body)
}

const FLOWER: [&str; 3] = ["FFFF00", "FF0000", "0000FF"];

const TWELVE: [&str; 12] = [
    "FF0000", "D40000", "FF8000", "FFFF00", "00A000", "006400", "0000FF", "000080", "800080",
    "FF69B4", "8B4513", "808080",
];

fn doc(s: &Session) -> &Document {
    &s.doc().document
}

fn steps(s: &Session) -> &[Step] {
    &doc(s).job.steps
}

fn object(s: &Session, id: u64) -> &Object {
    doc(s).get(ObjectId(id)).unwrap()
}

fn split(s: &mut Session, ids: &[u64]) -> Value {
    run(s, "object.split_by_colour", json!({ "ids": ids }))
}

fn ids(v: &Value) -> Vec<u64> {
    v.as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect()
}

/// The names of the steps of a reply.
fn names(reply: &Value) -> Vec<&str> {
    reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .map(|s| s["name"].as_str().unwrap())
        .collect()
}

/// Every object of a reply.
fn all_objects(reply: &Value) -> Vec<u64> {
    reply["steps"]
        .as_array()
        .unwrap()
        .iter()
        .flat_map(|s| ids(&s["objects"]))
        .collect()
}

/// The one object of step `k` of a reply.
fn only(reply: &Value, k: usize) -> u64 {
    let list = ids(&reply["steps"][k]["objects"]);
    assert_eq!(list.len(), 1, "{reply}");
    list[0]
}

/// All of a document: what a project file holds, and what is made from it.
fn whole(s: &Session) -> (Value, Vec<Object>) {
    (json!(doc(s)), doc(s).objects.clone())
}

fn assert_whole(s: &Session, was: &(Value, Vec<Object>), what: &str) {
    assert_eq!(json!(doc(s)), was.0, "{what}");
    assert_eq!(doc(s).objects.len(), was.1.len(), "{what}");
    for (a, b) in doc(s).objects.iter().zip(&was.1) {
        assert_eq!(a.geometry, b.geometry, "{what}");
        assert_eq!(a.source, b.source, "{what}");
        assert_eq!(a.link, b.link, "{what}");
    }
}

/// Splits `ids`, which is refused with `why`, and nothing changes.
fn assert_refused(s: &mut Session, ids: &[u64], why: &str) {
    let was = whole(s);
    let (undo, selection) = (s.doc().undo.undo_len(), s.doc().selection.clone());
    match s.execute(
        "object.split_by_colour",
        json!({ "ids": ids }),
        Origin::User,
    ) {
        Err(CommandError::Refused(t)) => assert_eq!(t, why),
        other => panic!("{ids:?}: expected a refusal, got {other:?}"),
    }
    assert_whole(s, &was, why);
    assert_eq!(s.doc().undo.undo_len(), undo, "{why}");
    assert_eq!(s.doc().selection, selection, "{why}");
}

/// Every non-empty ring of `a` has a ring in `b` with the same points
/// within 1e-4 mm, each used once, and none is left over.
fn assert_same_rings(a: &[Vec<Point>], b: &[Vec<Point>], what: &str) {
    let a: Vec<&Vec<Point>> = a.iter().filter(|r| !r.is_empty()).collect();
    let mut left: Vec<&Vec<Point>> = b.iter().filter(|r| !r.is_empty()).collect();
    assert_eq!(a.len(), left.len(), "{what}: ring count");
    for ring in a {
        let k = left
            .iter()
            .position(|r| {
                r.len() == ring.len() && r.iter().zip(ring).all(|(p, q)| p.distance(*q) < 1e-4)
            })
            .unwrap_or_else(|| panic!("{what}: no ring like {ring:?} after"));
        left.remove(k);
    }
}

fn rings_of(s: &Session, of: &[u64]) -> Vec<Vec<Point>> {
    of.iter().flat_map(|id| placed_rings(s, *id)).collect()
}

/// The donkey in three colours: the body and the line red, the window and
/// the belly hole yellow, the island in the window blue.
fn coloured_donkey() -> String {
    let mut fills = ["FF0000", "FFFF00", "0000FF", "FFFF00", "FF0000"].iter();
    DONKEY
        .split("#000")
        .collect::<Vec<_>>()
        .iter()
        .enumerate()
        .map(|(k, part)| match k {
            0 => part.to_string(),
            _ => format!("#{}{part}", fills.next().unwrap()),
        })
        .collect()
}

/// A flower in its step with settings of its own.
fn flower(d: &Dirs) -> (Session, u64) {
    let mut s = session(d);
    let id = import_svg(&mut s, "flower", &squares(&FLOWER));
    (s, id)
}

#[test]
fn each_colour_gets_its_step() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "speed": 3, "force": 18, "passes": 2, "note": "Tape it",
            "blade_setting": 4, "strategy": "fast", "weed": { "box": true } }),
    );
    let was = whole(&s);
    let own = steps(&s)[0].clone();
    let undo = s.doc().undo.undo_len();

    let reply = split(&mut s, &[id]);
    assert_eq!(names(&reply), ["Yellow", "Red", "Blue"]);
    assert_eq!(reply["colours_found"], 3);
    assert_eq!(reply["dropped_hidden"], 0);
    assert_eq!(reply["skipped"], json!([]));
    let parts: Vec<u64> = (0..3).map(|k| only(&reply, k)).collect();
    assert_eq!(
        reply["steps"],
        json!([
            { "id": 1, "name": "Yellow", "material_colour": "#FFFF00", "objects": [parts[0]], "new": false },
            { "id": 2, "name": "Red", "material_colour": "#FF0000", "objects": [parts[1]], "new": true },
            { "id": 3, "name": "Blue", "material_colour": "#0000FF", "objects": [parts[2]], "new": true },
        ])
    );

    assert_eq!(steps(&s).len(), 3);
    for (k, step) in steps(&s).iter().enumerate() {
        assert_eq!(step.name, ["Yellow", "Red", "Blue"][k]);
        assert_eq!(step.material_colour, Some(rgb(FLOWER[k])));
        assert_eq!(step.note, ["Tape it", "", ""][k]);
        assert_eq!(step.mat_stays_loaded, [false, false, true][k]);
        assert!(step.pause_before);
        assert_eq!(
            (step.speed, step.force, step.passes, step.blade_setting),
            (Some(3), Some(18), Some(2), Some(4))
        );
        assert_eq!(step.strategy, own.strategy);
        assert_eq!(step.weed, own.weed);
        assert_eq!(step.material_id, own.material_id);
        assert_eq!(step.material_type, own.material_type);
        assert_eq!(step.material_name, own.material_name);
        assert!(
            steps(&s)[..k]
                .iter()
                .all(|other| other.colour != step.colour)
        );
    }
    for (k, id) in parts.iter().enumerate() {
        let o = object(&s, *id);
        assert_eq!(o.name, ["flower Yellow", "flower Red", "flower Blue"][k]);
        assert_eq!(o.step, steps(&s)[k].id);
        assert_eq!(o.geometry.len(), 1);
        assert_eq!(o.geometry[0].color, Some(rgb(FLOWER[k])));
    }
    assert_eq!(doc(&s).active_step(), StepId(1));
    let selected: Vec<u64> = s.doc().selection.iter().map(|i| i.0).collect();
    assert_eq!(selected, parts);

    assert_eq!(s.doc().undo.undo_len(), undo + 1);
    let split_up = whole(&s);
    run(&mut s, "edit.undo", json!({}));
    assert_whole(&s, &was, "undo");
    run(&mut s, "edit.redo", json!({}));
    assert_whole(&s, &split_up, "redo");
}

#[test]
fn the_cut_stays_the_same() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", &coloured_donkey());
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 1.3 }),
    );
    run(
        &mut s,
        "object.rotate",
        json!({ "ids": [id], "degrees": 30 }),
    );
    run(
        &mut s,
        "object.mirror",
        json!({ "ids": [id], "axis": "horizontal", "mirrored": true }),
    );
    move_in(&mut s, id);
    run(
        &mut s,
        "object.set_cut_options",
        json!({ "ids": [id], "mode": "all_lines" }),
    );
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "both" }),
    );
    let rings = placed_rings(&s, id);
    let cuts = common::cut_lines(&s).len();
    let reply = split(&mut s, &[id]);
    assert_eq!(names(&reply), ["Red", "Yellow", "Blue"]);
    let parts = all_objects(&reply);
    assert_eq!(parts.len(), 3);
    assert_same_rings(&rings, &rings_of(&s, &parts), "split");
    let count: Vec<usize> = parts
        .iter()
        .map(|p| object(&s, *p).geometry.len())
        .collect();
    assert_eq!(count, [2, 2, 1]);
    for p in &parts {
        assert_eq!(object(&s, *p).keep, KeepMode::Both);
        assert_eq!(
            object(&s, *p).cut.mode,
            doc(&s).get(ObjectId(parts[0])).unwrap().cut.mode
        );
    }
    assert_eq!(common::cut_lines(&s).len(), cuts, "every line once");

    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    let mut s2 = session(&d);
    let r = run(&mut s2, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]));
    let after: Vec<Vec<Point>> = parts
        .iter()
        .flat_map(|p| placed_rings_of(object(&s2, *p)))
        .collect();
    assert_same_rings(&rings, &after, "opened again");
}

#[test]
fn equal_rings_of_two_colours_go_to_their_own_steps() {
    let d = dirs();
    let mut s = session(&d);
    let square = |paint: &str| format!(r##"<path d="M10 10h30v30h-30Z" {paint}/>"##);
    let svg = page(&format!(
        "{}{}",
        square(r##"fill="#FF0000""##),
        square(r##"fill="none" stroke="#0000FF" stroke-width="2""##)
    ));
    let id = import_svg(&mut s, "badge", &svg);
    let rings = placed_rings(&s, id);
    assert_eq!(rings.len(), 2);
    let width = object(&s, id).geometry[1].paint.stroke.unwrap().width_mm;
    let reply = split(&mut s, &[id]);
    assert_eq!(names(&reply), ["Red", "Blue"]);
    let (red, blue) = (only(&reply, 0), only(&reply, 1));
    assert_same_rings(&rings[..1], &placed_rings(&s, red), "red");
    assert_same_rings(&rings[1..], &placed_rings(&s, blue), "blue");
    let (red, blue) = (&object(&s, red).geometry[0], &object(&s, blue).geometry[0]);
    assert!(red.paint.fill.is_some() && red.paint.stroke.is_none());
    assert!(blue.paint.fill.is_none());
    let now = blue.paint.stroke.unwrap().width_mm;
    assert!(
        (now - width).abs() < 1e-4 && (now - 2.0).abs() < 1e-4,
        "{now}"
    );
}

/// A red square with a red line across it, a blue and a yellow square.
fn net(s: &mut Session) -> u64 {
    let svg = page(concat!(
        r##"<path d="M0 0h20v20h-20Z" fill="#FF0000"/>"##,
        r##"<path d="M5 10h10" fill="none" stroke="#FF0000" stroke-width="0.3"/>"##,
        r##"<path d="M30 0h20v20h-20Z" fill="#0000FF"/>"##,
        r##"<path d="M60 0h20v20h-20Z" fill="#FFFF00"/>"##,
    ));
    import_svg(s, "net", &svg)
}

/// The number of `object.shapes` for the shape whose box starts at `x0`.
fn shape_at(s: &mut Session, id: u64, x0: f64) -> u64 {
    let r = run(s, "object.shapes", json!({ "id": id }));
    let shapes = r["shapes"].as_array().unwrap();
    let left = |v: &Value| v["bounds_mm"]["x0"].as_f64().unwrap();
    let first = shapes.iter().map(left).fold(f64::INFINITY, f64::min);
    shapes
        .iter()
        .find(|v| (left(v) - first - x0).abs() < 1e-3)
        .unwrap_or_else(|| panic!("{r}"))["shape"]
        .as_u64()
        .unwrap()
}

#[test]
fn line_styles_and_shape_changes_are_kept() {
    let d = dirs();
    let mut s = session(&d);
    let id = net(&mut s);
    let line = shape_at(&mut s, id, 5.0);
    let blue = shape_at(&mut s, id, 30.0);
    let yellow = shape_at(&mut s, id, 60.0);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": line }], "style": "fold" }),
    );
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": blue }], "dy_mm": 15 }),
    );
    run(
        &mut s,
        "shape.hide",
        json!({ "id": id, "shapes": [{ "shape": yellow }] }),
    );
    let rings = placed_rings(&s, id);
    let reply = split(&mut s, &[id]);
    assert_eq!(reply["dropped_hidden"], 1);
    assert_eq!(names(&reply), ["Red", "Blue"], "no step for a hidden shape");
    let (red, blue) = (only(&reply, 0), only(&reply, 1));
    assert_same_rings(&rings, &rings_of(&s, &[red, blue]), "split");
    assert!(object(&s, blue).shapes.is_none());

    let styles = flatcraft_engine::line_styles::resolve(object(&s, red)).expect("a fold line");
    assert_eq!(styles.per_path[0][0].1, LineStyle::Cut);
    assert!(
        matches!(styles.per_path[1][0].1, LineStyle::Fold { .. }),
        "{styles:?}"
    );
    assert_eq!(object(&s, blue).line_style, LineStyle::Cut);
    assert!(object(&s, blue).line_styles.is_empty());
}

/// A style of the whole object, and a line of its own in another colour.
#[test]
fn a_style_of_the_object_goes_to_every_part() {
    let d = dirs();
    let mut s = session(&d);
    let id = net(&mut s);
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "tear_off" }),
    );
    let blue = shape_at(&mut s, id, 30.0);
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": blue }], "style": "none" }),
    );
    let style = object(&s, id).line_style.clone();
    let reply = split(&mut s, &[id]);
    assert_eq!(names(&reply), ["Red", "Blue", "Yellow"]);
    assert_eq!(object(&s, only(&reply, 0)).line_style, style);
    assert_eq!(object(&s, only(&reply, 1)).line_style, LineStyle::None);
    assert_eq!(object(&s, only(&reply, 2)).line_style, style);
}

/// Hidden, Skip and what is kept hold for the parts, as with Break apart.
#[test]
fn the_parts_keep_what_was_set_on_the_object() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [id], "cut": false }),
    );
    run(
        &mut s,
        "object.set_visible",
        json!({ "ids": [id], "visible": false }),
    );
    let parts = all_objects(&split(&mut s, &[id]));
    assert_eq!(parts.len(), 3);
    for p in parts {
        let o = object(&s, p);
        assert!(!o.visible && !o.cut_enabled);
        assert_eq!(o.keep, KeepMode::Stencil);
    }
}

#[test]
fn a_named_step_keeps_its_name() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "name": "Front" }));
    let reply = split(&mut s, &[id]);
    assert_eq!(names(&reply), ["Front", "Red", "Blue"]);
    assert_eq!(steps(&s)[0].material_colour, Some(rgb("FFFF00")));
    assert_eq!(object(&s, only(&reply, 0)).name, "flower Front");

    // A name a person gave is not used twice, and only "Step" and a number
    // is a name nobody gave.
    for name in ["Red", "Step one", "Step 1b"] {
        let (mut s, id) = flower(&d);
        run(&mut s, "steps.set", json!({ "id": 1, "name": name }));
        let red = if name == "Red" { "Red 2" } else { "Red" };
        assert_eq!(names(&split(&mut s, &[id])), [name, red, "Blue"]);
    }
}

#[test]
fn a_pen_keeps_the_paper_in() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    split(&mut s, &[id]);
    assert_eq!(steps(&s).len(), 3);
    for step in steps(&s) {
        assert_eq!(step.tool, flatcraft_core::document::Tool::Pen);
        assert!(step.mat_stays_loaded, "{}", step.name);
        assert_eq!((step.speed, step.force), (Some(5), Some(10)));
    }
}

/// The names of the steps and whether the mat stays in after each.
fn mats(s: &Session) -> Vec<(&str, bool)> {
    steps(s)
        .iter()
        .map(|s| (s.name.as_str(), s.mat_stays_loaded))
        .collect()
}

/// A page with a red square, one with a gradient and a blue one.
fn red_mixed_blue() -> String {
    page(concat!(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient>"##,
        r##"<path d="M0 0h20v20h-20Z" fill="#FF0000"/><path d="M30 0h20v20h-20Z" fill="url(#g)"/><path d="M60 0h20v20h-20Z" fill="#0000FF"/>"##
    ))
}

/// Gradient shapes are not cut out of the red sheet, nor blue ones out of
/// theirs: the mat comes out on both sides of the mixed colours, also when
/// the step they go into has a name of its own.
#[test]
fn mixed_colours_are_another_sheet() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "sunset", &red_mixed_blue());
    split(&mut s, &[id]);
    assert_eq!(mats(&s), [("Red", false), (MIXED, false), ("Blue", true)]);

    let mut s = session(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "name": "Front" }));
    let svg = page(concat!(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient>"##,
        r##"<path d="M30 0h20v20h-20Z" fill="url(#g)"/><path d="M60 0h20v20h-20Z" fill="#0000FF"/>"##
    ));
    let id = import_svg(&mut s, "sunset", &svg);
    split(&mut s, &[id]);
    assert_eq!(mats(&s), [("Front", false), ("Blue", true)]);

    // One pen after the other: the paper stays.
    let mut s = session(&d);
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    let id = import_svg(&mut s, "sunset", &red_mixed_blue());
    split(&mut s, &[id]);
    assert_eq!(mats(&s), [("Red", true), (MIXED, true), ("Blue", true)]);
}

/// The person set the mat to come out after the pen step: it does after
/// the last pen, not between two.
#[test]
fn the_mat_comes_out_after_the_last_pen() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "mat_stays_loaded": false }),
    );
    run(&mut s, "steps.add", json!({ "tool": "blade" }));
    split(&mut s, &[id]);
    assert_eq!(
        mats(&s),
        [
            ("Yellow", true),
            ("Red", true),
            ("Blue", false),
            ("Step 2", true)
        ]
    );

    // The same when the pen's own step keeps something else.
    let (mut s, id) = flower(&d);
    import_svg(&mut s, "other", &squares(&["00A000"]));
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "mat_stays_loaded": false }),
    );
    split(&mut s, &[id]);
    let row: Vec<bool> = mats(&s).into_iter().map(|(_, m)| m).collect();
    assert_eq!(row, [true, true, true, false]);

    // A sheet without a colour stays a sheet of its own.
    let (mut s, id) = flower(&d);
    import_svg(&mut s, "other", &squares(&["00A000"]));
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "mat_stays_loaded": false }),
    );
    split(&mut s, &[id]);
    let row: Vec<bool> = mats(&s).into_iter().map(|(_, m)| m).collect();
    assert_eq!(row, [false, false, false, false]);
}

/// A title in the design's step has a sheet of its own: the first colour is
/// not cut into it, nor a later step without a colour into the last one's.
#[test]
fn the_mat_comes_out_beside_a_step_without_a_colour() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    import_svg(&mut s, "title", &squares(&["000000"]));
    run(&mut s, "steps.add", json!({}));
    split(&mut s, &[id]);
    let row: Vec<bool> = mats(&s).into_iter().map(|(_, m)| m).collect();
    assert_eq!(row, [false, false, false, false, true]);
    let list = run(&mut s, "steps.list", json!({}));
    let first = list["steps"][1]["hand_actions"][0].as_str().unwrap();
    assert!(
        first.starts_with("Load ") && first.ends_with(" in yellow."),
        "{first}"
    );
    assert_eq!(list["steps"][1]["pause_before"], true);

    // A pen: the paper stays, and the pen is asked for.
    let (mut s, id) = flower(&d);
    import_svg(&mut s, "title", &squares(&["000000"]));
    run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
    split(&mut s, &[id]);
    assert!(steps(&s).iter().all(|s| s.mat_stays_loaded));
    let list = run(&mut s, "steps.list", json!({}));
    assert_eq!(
        list["steps"][1]["hand_actions"][0],
        "Put in the yellow pen."
    );
}

/// A blade step and a pen step side by side need no other sheet, and
/// neither do two sheets that look the same.
#[test]
fn the_mat_stays_in_beside_a_pen_and_the_same_sheet() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "steps.add",
        json!({ "tool": "pen", "material_colour": "#00A000" }),
    );
    split(&mut s, &[id]);
    assert_eq!(mats(&s)[2], ("Blue", true));
    assert_eq!(mats(&s).len(), 4);

    // A red between two others: one takes its step, the other one gets the
    // step before it, and those two sheets look the same.
    use flatcraft_core::colour::same;
    let (a, b, between) = (rgb("FF0000"), rgb("D40000"), rgb("EA0000"));
    assert!(same(a, between) && same(b, between) && !same(a, b));
    let mut s = session(&d);
    let id = import_svg(&mut s, "roses", &squares(&["FF0000", "D40000"]));
    run(&mut s, "steps.add", json!({ "material_colour": "#EA0000" }));
    split(&mut s, &[id]);
    assert_eq!(mats(&s), [("Red", true), ("Step 2", true)]);
}

/// The pause of the first step may be off: each new step has its own on.
#[test]
fn a_new_step_waits_and_is_shown() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "tool": "pen", "pause_before": false }),
    );
    // Step ids are used again: a hidden step had the id of a new one.
    s.doc_mut().document.step_view.hidden.insert(StepId(2));
    split(&mut s, &[id]);
    let pauses: Vec<bool> = steps(&s).iter().map(|s| s.pause_before).collect();
    assert_eq!(pauses, [false, true, true]);
    assert_eq!(steps(&s)[1].id, StepId(2));
    assert!(doc(&s).step_view.hidden.is_empty());
}

/// "Each group in place" flips each part on its own: the reply says so,
/// and the person's answer stays.
#[test]
fn a_mirror_per_group_is_named() {
    const NOTE: &str = "Mirror is set to Each group in place, so every colour flips on its own. Pick Whole layout to keep them together.";
    let d = dirs();
    for (mirror, pen, note) in [
        ("each_group", false, true),
        ("each_group", true, true),
        ("layout", false, false),
        ("off", false, false),
    ] {
        let (mut s, id) = flower(&d);
        if pen {
            run(&mut s, "steps.set", json!({ "id": 1, "tool": "pen" }));
        } else {
            run(
                &mut s,
                "steps.set",
                json!({ "id": 1, "material_id": "heat-transfer-vinyl" }),
            );
        }
        run(&mut s, "job.set_mirror", json!({ "mirror": mirror }));
        let was = doc(&s).job.mirror;
        let reply = split(&mut s, &[id]);
        assert_eq!(
            reply.get("note").and_then(Value::as_str),
            note.then_some(NOTE),
            "{mirror}, pen {pen}"
        );
        assert_eq!(doc(&s).job.mirror, was);
    }
    // The answer was for iron-on, and this step is not cut from the back.
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "steps.add",
        json!({ "material_id": "heat-transfer-vinyl" }),
    );
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    assert!(split(&mut s, &[id]).get("note").is_none());
    // Two objects that flipped on their own before: nothing is new.
    let mut s = session(&d);
    let a = import_svg(&mut s, "a", &squares(&["FF0000"]));
    let b = import_svg(&mut s, "b", &squares(&["0000FF"]));
    run(&mut s, "job.set_mirror", json!({ "mirror": "each_group" }));
    assert!(split(&mut s, &[a, b]).get("note").is_none());
}

/// The codes of `document.check`, as an agent gets them.
fn hints(s: &mut Session) -> Vec<String> {
    let r = s
        .execute("document.check", json!({}), Origin::Agent)
        .unwrap();
    r["issues"]
        .as_array()
        .unwrap()
        .iter()
        .map(|i| i["code"].as_str().unwrap().to_string())
        .collect()
}

/// A yellow square under a red one, and one with a gradient on both.
fn stacked() -> String {
    page(concat!(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient>"##,
        r##"<path d="M0 0h40v40h-40Z" fill="#FFFF00"/><path d="M10 10h30.2v20h-30.2Z" fill="#FF0000"/><path d="M20 15h40v10h-40Z" fill="url(#g)"/>"##
    ))
}

/// Stacked colours lie on sheets of their own: nothing is cut through
/// twice, so there is no hint about it.
#[test]
fn stacked_colours_are_no_overlap() {
    let d = dirs();
    for tool in ["blade", "pen"] {
        let mut s = session(&d);
        run(&mut s, "steps.set", json!({ "id": 1, "tool": tool }));
        let id = import_svg(&mut s, "flower", &stacked());
        split(&mut s, &[id]);
        assert_eq!(steps(&s).len(), 3);
        assert_eq!(hints(&mut s), Vec::<String>::new(), "{tool}");
    }
    // The mat stays in: one sheet after all, as today.
    let mut s = session(&d);
    let id = import_svg(&mut s, "flower", &stacked());
    split(&mut s, &[id]);
    for step in 1..=3 {
        run(
            &mut s,
            "steps.set",
            json!({ "id": step, "mat_stays_loaded": true }),
        );
    }
    assert_eq!(hints(&mut s), ["objects_overlap"; 3]);
}

/// A step with nothing to cut is left out of the job, and its "Mat stays
/// loaded" with it: the sheets around it are one while the mat stays in.
#[test]
fn an_empty_step_takes_no_mat_out() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(
        &mut s,
        "two",
        &page(
            r##"<path d="M0 0h40v40h-40Z" fill="#FF0000"/><path d="M10 10h50v20h-50Z" fill="#0000FF"/>"##,
        ),
    );
    split(&mut s, &[id]);
    run(
        &mut s,
        "steps.set",
        json!({ "id": 1, "mat_stays_loaded": true }),
    );
    let empty = run(&mut s, "steps.add", json!({ "after": 1 }))["id"].clone();
    let mat_out = json!({ "id": empty, "mat_stays_loaded": false });
    run(&mut s, "steps.set", mat_out);
    assert_eq!(hints(&mut s), ["objects_overlap"]);
    // With something to cut in it, the mat does come out.
    let own = import_svg(
        &mut s,
        "own",
        &page(r##"<path d="M80 80h10v10h-10Z" fill="#00A000"/>"##),
    );
    let ids = json!({ "ids": [own], "step": empty });
    run(&mut s, "object.set_step", ids);
    assert_eq!(hints(&mut s), Vec::<String>::new());
    // Skipped, it is as good as empty.
    run(
        &mut s,
        "object.set_cut",
        json!({ "ids": [own], "cut": false }),
    );
    assert_eq!(hints(&mut s), ["objects_overlap"]);
}

/// The mat comes out only next to a step the split made: two other steps
/// stay as the person set them, and the pause that asks for it is on.
#[test]
fn the_mat_comes_out_before_the_next_sheet_colour() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    for (after, hex) in [(1, "#00A000"), (2, "#800080"), (3, "#FFFFFF")] {
        run(
            &mut s,
            "steps.add",
            json!({ "after": after, "material_colour": hex }),
        );
    }
    // Off before the split, as in a file of an earlier build.
    s.doc_mut().document.job.steps[1].pause_before = false;
    split(&mut s, &[id]);
    let row: Vec<(&str, bool)> = steps(&s)
        .iter()
        .map(|s| (s.name.as_str(), s.mat_stays_loaded))
        .collect();
    assert_eq!(
        row,
        [
            ("Yellow", false),
            ("Red", false),
            ("Blue", false),
            ("Step 2", true),
            ("Step 3", true),
            ("Step 4", true)
        ]
    );
    assert!(steps(&s)[3].pause_before, "another sheet needs a pause");
}

#[test]
fn the_changed_file_lands_in_the_same_steps() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    let first = split(&mut s, &[id]);
    let step_ids = |r: &Value| -> Vec<u64> {
        r["steps"]
            .as_array()
            .unwrap()
            .iter()
            .map(|s| s["id"].as_u64().unwrap())
            .collect()
    };
    let was = steps(&s).to_vec();
    run(
        &mut s,
        "object.delete",
        json!({ "ids": all_objects(&first) }),
    );
    // Another shade of red, and in another order.
    let id = import_svg(&mut s, "flower", &squares(&["ED1C24", "FFFF00", "0000FF"]));
    let again = split(&mut s, &[id]);
    assert_eq!(step_ids(&again), step_ids(&first));
    assert_eq!(names(&again), ["Yellow", "Red", "Blue"]);
    for step in again["steps"].as_array().unwrap() {
        assert_eq!(step["new"], false);
    }
    assert_eq!(steps(&s), was, "the steps stay as they were");
}

#[test]
fn one_colour_objects_move_and_keep_their_file() {
    let d = dirs();
    let mut s = session(&d);
    let import = |s: &mut Session, name: &str, fills: &[&str]| {
        let path = d.out.path().join(format!("{name}.svg"));
        std::fs::write(&path, squares(fills)).unwrap();
        run(s, "object.import", json!({ "path": path }))["id"]
            .as_u64()
            .unwrap()
    };
    let red = import(&mut s, "roses", &["FF0000", "ED1C24"]);
    let blue = import(&mut s, "violets", &["0000FF"]);
    let both = import(&mut s, "both", &["0000FF", "FF0000"]);
    let was: Vec<Object> = [red, blue].map(|id| object(&s, id).clone()).to_vec();
    assert!(was.iter().all(|o| o.link.is_some()));
    run(&mut s, "object.select", json!({ "ids": [blue, both, red] }));
    let reply = split(&mut s, &[]);
    assert_eq!(names(&reply), ["Red", "Blue"]);
    let (reds, blues) = (
        ids(&reply["steps"][0]["objects"]),
        ids(&reply["steps"][1]["objects"]),
    );
    assert_eq!((reds[0], reds.len()), (red, 2));
    assert_eq!((blues[0], blues.len()), (blue, 2));
    for (was, step) in was.iter().zip([1, 2]) {
        let now = object(&s, was.id.0);
        assert_eq!(now.name, was.name);
        assert_eq!(now.link, was.link);
        assert_eq!(now.transform, was.transform);
        assert!(std::sync::Arc::ptr_eq(&now.geometry, &was.geometry));
        assert_eq!(now.step, StepId(step));
    }
    // The parts lie in the order their own file draws them.
    let order: Vec<&str> = doc(&s).objects.iter().map(|o| o.name.as_str()).collect();
    assert_eq!(order, ["roses", "violets", "both Blue", "both Red"]);
    assert_eq!(s.doc().selection.len(), 4);
}

#[test]
fn a_full_project_refuses_and_changes_nothing() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    import_svg(&mut s, "other", &squares(&["00A000"]));
    for _ in 0..8 {
        run(&mut s, "steps.add", json!({}));
    }
    assert_refused(&mut s, &[id], NO_ROOM);
}

/// With one step left the closest colours share it, and nothing is lost.
#[test]
fn colours_share_the_steps_that_are_left() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "poster", &squares(&TWELVE));
    let rings = placed_rings(&s, id);
    let reply = split(&mut s, &[id]);
    assert_eq!(reply["colours_found"], 12);
    assert_eq!(steps(&s).len(), 9);
    let parts = all_objects(&reply);
    assert_eq!(parts.len(), 9);
    assert_same_rings(&rings, &rings_of(&s, &parts), "nine steps");
    let first = object(&s, only(&reply, 0));
    let colours: Vec<_> = first.geometry.iter().map(|p| p.color).collect();
    assert_eq!(colours, [Some(rgb("FF0000")), Some(rgb("D40000"))]);
}

#[test]
fn what_something_follows_is_refused() {
    let d = dirs();
    // A linked outline.
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "object.offset",
        json!({ "ids": [id], "distance_mm": 2.0 }),
    );
    assert_refused(&mut s, &[id], FOLLOWED);
    let outline = doc(&s)
        .objects
        .iter()
        .find(|o| o.offset.is_some())
        .unwrap()
        .id;
    assert_refused(&mut s, &[outline.0], NO_COLOURS);

    // A line that is cut in another step.
    let (mut s, id) = flower(&d);
    run(
        &mut s,
        "shape.move_to_step",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "new_step": true }),
    );
    assert_refused(&mut s, &[id], FOLLOWED);
    let copy = doc(&s)
        .objects
        .iter()
        .find(|o| o.projection.is_some())
        .unwrap()
        .id;
    assert_refused(&mut s, &[copy.0], FOLLOWED);

    // An automatic bridge: a stencil with an island.
    let mut s = session(&d);
    let id = import_svg(
        &mut s,
        "o",
        &page(concat!(
            r##"<path fill-rule="evenodd" d="M0 0h40v40h-40Z M10 10v20h20v-20Z" fill="#FF0000"/>"##,
            r##"<path d="M50 0h20v20h-20Z" fill="#0000FF"/>"##
        )),
    );
    move_in(&mut s, id);
    run(
        &mut s,
        "object.set_keep",
        json!({ "ids": [id], "keep": "stencil" }),
    );
    run(&mut s, "object.auto_bridges", json!({ "ids": [id] }));
    assert!(doc(&s).objects.iter().any(|o| o.bridge.is_some()));
    // The bridges are wrapped with their design in a group; out of it they
    // still hold it.
    if object(&s, id).parent.is_some() {
        assert_refused(&mut s, &[id], IN_GROUP);
        run(&mut s, "object.ungroup", json!({ "ids": [id] }));
    }
    assert_refused(&mut s, &[id], FOLLOWED);

    // A group, named by its own id or by the object's.
    let (mut s, id) = flower(&d);
    let other = import_svg(&mut s, "other", &squares(&["00A000"]));
    let group = run(&mut s, "object.group", json!({ "ids": [id, other] }))["group_id"]
        .as_u64()
        .unwrap();
    assert_refused(&mut s, &[id], IN_GROUP);
    assert_refused(&mut s, &[group], IN_GROUP);

    let (mut s, id) = flower(&d);
    split(&mut s, &[id]);
    let part = doc(&s).objects[0].id.0;
    assert_refused(&mut s, &[part], ONE_COLOUR);
}

/// One of two linked copies is split; the other one stays as it was.
#[test]
fn a_linked_copy_splits_alone() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    let copy = ids(&run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    )["ids"])[0];
    let was = json!(object(&s, copy));
    let reply = split(&mut s, &[id]);
    assert_eq!(names(&reply), ["Yellow", "Red", "Blue"]);
    // The copy stays in the step, so all three are new.
    assert_eq!(steps(&s).len(), 4);
    let mut now = json!(object(&s, copy));
    assert!(
        object(&s, copy).link_group.is_none(),
        "alone, linked to none"
    );
    now["link_group"] = was["link_group"].clone();
    assert_eq!(now, was);
}

/// The gradients of an SVG and of a PDF stay "Mixed colours", also after a
/// save and a second split.
#[test]
fn gradients_go_to_mixed_colours() {
    let d = dirs();
    let svg = page(concat!(
        r##"<linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient>"##,
        r##"<path d="M0 0h20v20h-20Z" fill="url(#g)"/><path d="M30 0h20v20h-20Z" fill="#FF0000"/><path d="M60 0h20v20h-20Z" fill="url(#g)"/>"##
    ));
    for pdf in [false, true] {
        let mut s = session(&d);
        let id = import_svg(&mut s, "sunset", &svg);
        if pdf {
            // As a PDF gives it; only the source tells them apart.
            let o = s.doc_mut().document.get_mut(ObjectId(id)).unwrap();
            let Source::Svg { name, bytes } = o.source.clone() else {
                panic!("an SVG")
            };
            o.source = Source::Pdf {
                name,
                bytes,
                page: 0,
                real_size: false,
            };
        }
        let reply = split(&mut s, &[id]);
        assert_eq!(names(&reply), [MIXED, "Red"]);
        assert_eq!(reply["steps"][0]["material_colour"], Value::Null);
        assert_eq!(steps(&s)[0].material_colour, None);
        assert!(!steps(&s)[0].mat_stays_loaded, "the red sheet comes next");
        let mixed = only(&reply, 0);
        assert_eq!(object(&s, mixed).name, "sunset Mixed colours");

        let path = d.out.path().join("p.flatcraft");
        run(&mut s, "project.save", json!({ "path": path }));
        let mut s2 = session(&d);
        run(&mut s2, "project.open", json!({ "path": path }));
        let o = object(&s2, mixed);
        assert_eq!(o.geometry.len(), 2);
        assert!(o.geometry.iter().all(|p| p.color.is_none()));
        // A second design with a gradient finds the step.
        run(&mut s2, "steps.show", json!({ "id": 2, "active": true }));
        let id = import_svg(&mut s2, "dawn", &svg);
        let again = split(&mut s2, &[id]);
        assert_eq!(names(&again), [MIXED, "Red"]);
        assert_eq!(steps(&s2).len(), 2);
    }
}

#[test]
fn an_import_names_its_colours() {
    let d = dirs();
    let mut s = session(&d);
    let import = |s: &mut Session, svg: &str| {
        run(
            s,
            "object.import_svg",
            json!({ "svg": svg, "name": "flower" }),
        )
    };
    let r = import(&mut s, &squares(&["FFFF00", "FF0000", "ED1C24", "0000FF"]));
    let three = json!([
        { "name": "Yellow", "colour": "#FFFF00", "shapes": 1 },
        { "name": "Red", "colour": "#FF0000", "shapes": 2 },
        { "name": "Blue", "colour": "#0000FF", "shapes": 1 },
    ]);
    assert_eq!(r["colours"], three);
    assert_eq!(r["colour_steps"], 3);

    let none = |r: &Value| {
        assert!(r.get("colours").is_none(), "{r}");
        assert!(r.get("colour_steps").is_none(), "{r}");
    };
    none(&import(&mut s, &squares(&["FF0000", "ED1C24"])));

    let mut s = session(&d);
    let r = import(&mut s, &squares(&TWELVE));
    assert_eq!(r["colours"].as_array().unwrap().len(), 12);
    assert_eq!(r["colour_steps"], 9);

    let mut s = session(&d);
    let r = import(
        &mut s,
        &page(
            r##"<linearGradient id="g"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><path d="M0 0h20v20h-20Z" fill="url(#g)"/><path d="M30 0h20v20h-20Z" fill="#FF0000"/>"##,
        ),
    );
    assert_eq!(
        r["colours"][0],
        json!({ "name": MIXED, "colour": null, "shapes": 1 })
    );

    // From files: one of three colours, and two of one colour each.
    let file = |name: &str, fills: &[&str]| {
        let path = d.out.path().join(name);
        std::fs::write(&path, squares(fills)).unwrap();
        path
    };
    let mut s = session(&d);
    let r = run(
        &mut s,
        "object.import",
        json!({ "path": file("flower.svg", &["FFFF00", "FF0000", "FF0000", "0000FF"]) }),
    );
    assert_eq!(r["colours"], three);
    let mut s = session(&d);
    let paths = [file("r.svg", &["FF0000"]), file("b.svg", &["0000FF"])];
    none(&run(&mut s, "object.import", json!({ "path": paths[0] })));
    let r = run(
        &mut s,
        "object.import",
        json!({ "paths": paths, "place": "beside" }),
    );
    assert_eq!(
        r["colours"],
        json!([
            { "name": "Red", "colour": "#FF0000", "shapes": 1 },
            { "name": "Blue", "colour": "#0000FF", "shapes": 1 },
        ])
    );
    assert_eq!(r["colour_steps"], 2);

    // Pasted, as the clipboard gives it.
    let paste = |s: &mut Session, more: Value| {
        let mut p = json!({
            "kind": "svg",
            "data": flatcraft_engine::paste::data_param(squares(&FLOWER).as_bytes()),
        });
        p.as_object_mut()
            .unwrap()
            .extend(more.as_object().unwrap().clone());
        run(s, "object.paste_data", p)
    };
    let mut s = session(&d);
    let r = paste(&mut s, json!({}));
    assert_eq!(r["colours"].as_array().unwrap().len(), 3);
    assert_eq!(r["colour_steps"], 3);
    // Into a group, where it could not be split: nothing to ask.
    let (a, b) = (
        import_svg(&mut s, "a", &squares(&["FF0000"])),
        import_svg(&mut s, "b", &squares(&["FF0000"])),
    );
    let group = run(&mut s, "object.group", json!({ "ids": [a, b] }))["group_id"].clone();
    none(&paste(&mut s, json!({ "group_id": group })));
}

/// What the reply of an import says is what a split then does.
#[test]
fn the_offer_is_what_a_split_does() {
    let d = dirs();
    let mut s = session(&d);
    run(&mut s, "steps.add", json!({ "material_colour": "#0000FF" }));
    run(&mut s, "steps.show", json!({ "id": 2, "active": true }));
    for fills in [&FLOWER[..], &TWELVE[..]] {
        let r = run(
            &mut s,
            "object.import_svg",
            json!({ "svg": squares(fills), "name": "flower" }),
        );
        let said = r["colour_steps"].as_u64().unwrap() as usize;
        let done = split(&mut s, &[r["id"].as_u64().unwrap()]);
        assert_eq!(done["steps"].as_array().unwrap().len(), said);
        assert_eq!(
            done["colours_found"],
            r["colours"].as_array().unwrap().len()
        );
    }
}

#[test]
fn a_photo_offers_nothing_and_is_refused() {
    let mut fills: Vec<String> = Vec::new();
    for r in [0u8, 60, 120, 180, 240] {
        for g in [0u8, 60, 120, 180, 240] {
            for b in [0u8, 60, 120, 180, 240] {
                fills.push(flatcraft_core::colour::to_hex([r, g, b])[1..].into());
            }
        }
    }
    let fills: Vec<&str> = fills.iter().map(String::as_str).collect();
    let d = dirs();
    let mut s = session(&d);
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": squares(&fills), "name": "photo" }),
    );
    assert!(r.get("colours").is_none(), "{r}");
    assert_refused(&mut s, &[r["id"].as_u64().unwrap()], TOO_MANY_COLOURS);
}

#[test]
fn an_agent_may_split() {
    let d = dirs();
    let (mut s, id) = flower(&d);
    let reply = s
        .execute(
            "object.split_by_colour",
            json!({ "ids": [id] }),
            Origin::Agent,
        )
        .unwrap();
    assert_eq!(names(&reply), ["Yellow", "Red", "Blue"]);
    let c = flatcraft_engine::registry::get("object.split_by_colour").unwrap();
    assert_eq!(c.title(), "Split by colour");
    for word in [
        "colours_found",
        "skipped",
        "material_colour",
        "ask the person",
        "dropped_hidden",
        "An object of one colour is only moved and keeps its file link.",
        "Each group in place",
    ] {
        assert!(c.description().contains(word), "{word}");
    }
    for id in ["object.import", "object.import_svg", "object.paste_data"] {
        let d = flatcraft_engine::registry::get(id).unwrap().description();
        assert!(
            d.contains("colour_steps (how many steps object.split_by_colour would use)"),
            "{id}"
        );
    }
}

/// Reads the project file `path`, lets `change` edit its `project.json`, and
/// writes it back.
fn edit_project(path: &std::path::Path, change: impl FnOnce(&mut Value)) {
    let mut archive = Archive::read(path).unwrap();
    change(&mut archive.project);
    archive.write(path).unwrap();
}

/// The cut points of every step of `s`, each planned as a job plans it.
fn points_per_step(s: &Session) -> Vec<Vec<Vec<Point>>> {
    let machine = s.machines.list[0].clone();
    let job = flatcraft_engine::jobs::freeze(s, s.doc().id(), &machine, None, None)
        .unwrap_or_else(|e| panic!("freeze failed: {e}"));
    let plan = |step: &flatcraft_engine::jobs::FrozenStep| {
        let plan = &step.result.as_ref().expect("a plotter step").plan;
        plan.toolpaths.iter().map(|t| t.points.clone()).collect()
    };
    job.steps.iter().map(plan).collect()
}

/// FlatCraft 0.1.0 to 0.3.0 read the file and drop the colour: they cut the
/// same, step by step.
#[test]
fn an_older_flatcraft_cuts_the_same() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", &coloured_donkey());
    move_in(&mut s, id);
    split(&mut s, &[id]);
    let was = points_per_step(&s);
    assert_eq!(was.len(), 3);
    assert!(was.iter().all(|step| !step.is_empty()));
    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));
    edit_project(&path, |p| {
        for step in p["job"]["steps"].as_array_mut().unwrap() {
            let dropped = step.as_object_mut().unwrap().remove("material_colour");
            assert!(dropped.is_some(), "{step}");
        }
    });
    let mut old = session(&d);
    let r = run(&mut old, "project.open", json!({ "path": path }));
    assert_eq!(r["warnings"], json!([]));
    assert!(steps(&old).iter().all(|s| s.material_colour.is_none()));
    assert_eq!(points_per_step(&old), was);
}

/// A project as 0.1.0 wrote it (see `projects_of_0_1_0_and_0_3_0_load_without_a_material_colour`
/// in flatcraft-core), with its one object read from `SOURCE`.
const PROJECT_0_1_0: &str = r#"{"format_version":1,"objects":[{"id":1,"name":"flower","source":{"Svg":{"name":"flower.svg","file":"SOURCE"}},"transform":{"center_mm":{"x":50.0,"y":40.0},"scale_x":1.0,"scale_y":1.0,"rotation_deg":0.0,"mirror":false},"visible":true}],"job":{"plotter_id":"silhouette-cameo-2","media_id":"mat-12x12","steps":[{"id":1,"name":"Step 1","material_id":"cardstock-light","speed":null,"force":null,"passes":null,"strategy":"quality"}]},"next_id":2}"#;

#[test]
fn a_project_of_0_1_0_splits() {
    let d = dirs();
    let path = d.out.path().join("old.flatcraft");
    let svg = squares(&["FF0000", "0000FF"]);
    let bytes: std::sync::Arc<[u8]> = svg.as_bytes().into();
    let name = project::source_file(&Source::Svg {
        name: "flower.svg".into(),
        bytes: bytes.clone(),
    });
    Archive {
        project: serde_json::from_str(&PROJECT_0_1_0.replace("SOURCE", &name)).unwrap(),
        sources: [(name, bytes)].into(),
        thumbnail: None,
    }
    .write(&path)
    .unwrap();
    let mut s = session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    assert_eq!(steps(&s).len(), 1);
    assert_eq!(steps(&s)[0].material_colour, None);
    let rings = placed_rings(&s, 1);
    assert_eq!(rings.len(), 2);
    let reply = split(&mut s, &[1]);
    assert_eq!(names(&reply), ["Red", "Blue"]);
    assert_same_rings(&rings, &rings_of(&s, &all_objects(&reply)), "split");
    let colours: Vec<_> = steps(&s).iter().map(|s| s.material_colour).collect();
    assert_eq!(colours, [Some(rgb("FF0000")), Some(rgb("0000FF"))]);
    // Saved, it is still a file 0.1.0 opens.
    run(&mut s, "project.save", json!({ "path": path }));
    assert_eq!(Archive::read(&path).unwrap().project["format_version"], 1);
}
