//! Which style each ring of an object has, and how its exceptions stay
//! with their rings through shape edits, retraces, opens and projections.

use crate::common;
use std::path::Path;
use std::sync::Arc;

use common::*;
use flatcraft_core::document::{Object, ObjectId, StepId};
use flatcraft_core::line_style::{LineStyle, RingId, StyleBasis};
use flatcraft_core::shapes::{RingKey, ShapeRef};
use flatcraft_engine::line_styles::{
    LINE_RESET_KEY, cut_elsewhere, cut_nowhere, family, resolve, ring_in, style_of_ring,
};
use flatcraft_engine::session::Session;
use kurbo::Affine;
use serde_json::{Value, json};

/// The hole of `LETTER_O`: ring 1, shape 1 hole 1.
const O_HOLE: usize = 1;
/// The rings of `DONKEY`, each a path of its own.
const WINDOW: usize = 1;
const BELLY: usize = 3;
const LINE: usize = 4;

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

fn obj_mut(s: &mut Session, id: u64) -> &mut Object {
    s.doc_mut().document.get_mut(ObjectId(id)).unwrap()
}

/// Sets the style of base ring `ring` of `id` straight in the document,
/// keyed by the ring's key.
fn set_ring(s: &mut Session, id: u64, ring: usize, style: LineStyle) {
    let o = obj_mut(s, id);
    let key = flatcraft_engine::shapes::view::index_now(o).rings[ring].key;
    let object = o.line_style.clone();
    o.line_styles.set(RingId::Ring(key), Some(style), &object);
}

/// Runs a command that changes nothing of the styles, so the end pass runs.
fn touch(s: &mut Session, id: u64) -> Value {
    let name = obj(s, id).name.clone();
    run(s, "object.rename", json!({ "id": id, "name": name }))
}

fn add_step(s: &mut Session) -> u64 {
    run(s, "steps.add", json!({}))["id"].as_u64().unwrap()
}

/// Projects `id` into a new step; the projection.
fn project(s: &mut Session, id: u64) -> u64 {
    let step = add_step(s);
    run(s, "object.project", json!({ "ids": [id], "step": step }))["projections"][0]
        .as_u64()
        .unwrap()
}

fn up(mm: f64) -> [f64; 6] {
    Affine::translate((0.0, -mm)).as_coeffs()
}

fn move_o_hole(s: &mut Session, id: u64, dx: f64) -> Value {
    run(
        s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 1 }], "dx_mm": dx }),
    )
}

#[test]
fn resolve_gives_each_subpath_its_style() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    assert!(
        resolve(obj(&s, id)).is_none(),
        "all Cut: nothing to resolve"
    );
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    let styles = resolve(obj(&s, id)).unwrap();
    assert_eq!(styles.object, LineStyle::Cut);
    assert_eq!(
        styles.per_path,
        vec![vec![(0, LineStyle::Cut), (1, LineStyle::fold())]]
    );
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::fold());
    assert_eq!(style_of_ring(obj(&s, id), 0), LineStyle::Cut);
}

#[test]
fn resolve_follows_shape_edits() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    move_o_hole(&mut s, id, 2.0);
    let o = obj(&s, id);
    assert!(o.shapes.is_some(), "the move is a shape edit");
    let styles = resolve(o).unwrap();
    assert_eq!(
        styles.per_path,
        vec![vec![(0, LineStyle::Cut), (1, LineStyle::fold())]]
    );
    assert_eq!(style_of_ring(o, O_HOLE), LineStyle::fold());
}

/// Pixels per mm at the 300 dpi a PNG without a dpi is traced at.
const PX_PER_MM: f64 = 300.0 / 25.4;

/// A body with a window hole and a small speck of about 4.5 mm² beside it.
fn picture_png(path: &Path) {
    let mut img = image::GrayImage::from_pixel(500, 320, image::Luma([255]));
    for (x0, y0, w, h, v) in [
        (25u32, 25u32, 400u32, 250u32, 0u8),
        (50, 50, 100, 100, 255),
        (450, 50, 25, 25, 0),
    ] {
        for y in y0..y0 + h {
            for x in x0..x0 + w {
                img.put_pixel(x, y, image::Luma([v]));
            }
        }
    }
    img.save(path).unwrap();
}

/// The smallest base ring of `id` whose box holds the pixel `px`.
fn ring_at(s: &Session, id: u64, px: (f64, f64)) -> usize {
    let index = flatcraft_engine::shapes::view::index_now(obj(s, id));
    let p = kurbo::Point::new(px.0 / PX_PER_MM, px.1 / PX_PER_MM);
    (0..index.rings.len())
        .filter(|&r| index.rings[r].bounds.contains(p))
        .min_by(|&a, &b| {
            let area = |r: usize| index.rings[r].bounds.area();
            area(a).total_cmp(&area(b))
        })
        .expect("no ring there")
}

#[test]
fn a_retrace_keeps_a_matching_exception_and_resets_a_lost_one() {
    let d = dirs();
    let mut s = session(&d);
    let path = d.out.path().join("picture.png");
    picture_png(&path);
    let id = run(&mut s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let window = ring_at(&s, id, (60.0, 60.0));
    let speck = ring_at(&s, id, (462.0, 62.0));
    set_ring(&mut s, id, window, LineStyle::fold());
    set_ring(&mut s, id, speck, LineStyle::dashed());
    let r = touch(&mut s, id);
    assert!(r.get(LINE_RESET_KEY).is_none(), "{r}");

    let r = run(
        &mut s,
        "object.retrace",
        json!({ "id": id, "settings": { "despeckle_mm2": 8.0 } }),
    );
    assert_eq!(
        r[LINE_RESET_KEY],
        json!([{ "id": id, "reset": 1, "kept": 1 }]),
        "{r}"
    );
    let o = obj(&s, id);
    assert_eq!(o.line_styles.list.len(), 1);
    let window = ring_at(&s, id, (60.0, 60.0));
    assert_eq!(style_of_ring(obj(&s, id), window), LineStyle::fold());

    run(&mut s, "edit.undo", json!({}));
    assert_eq!(obj(&s, id).line_styles.list.len(), 2, "undo brings it back");
}

#[test]
fn the_rematch_pass_changes_nothing_when_nothing_changed() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let proj = project(&mut s, id);
    move_o_hole(&mut s, id, 1.0);
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    set_ring(&mut s, proj, O_HOLE, LineStyle::dashed());
    touch(&mut s, id);
    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));

    let mut s = session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    assert!(!s.doc().dirty);
    let undo = s.doc().undo.undo_len();
    let lists: Vec<*const _> = [id, proj]
        .map(|i| obj(&s, i).line_styles.list.as_ptr())
        .to_vec();
    // As opened, then with no basis, then with a stale one: the keys are
    // all found as they were, so nothing is written.
    let bases = [None, Some(None), Some(Some(Arc::new(Vec::new())))];
    for basis in bases {
        if let Some(basis) = basis {
            for i in [id, proj] {
                obj_mut(&mut s, i).line_styles.basis = StyleBasis(basis.clone());
            }
        }
        run(&mut s, "object.select", json!({ "ids": [id] }));
        // A rename to its own name runs the end pass and changes nothing.
        touch(&mut s, id);
        assert_eq!(s.doc().undo.undo_len(), undo, "no undo step");
        assert!(!s.doc().dirty, "not dirty");
        for (i, list) in [id, proj].iter().zip(&lists) {
            assert_eq!(obj(&s, *i).line_styles.list.as_ptr(), *list, "the same Vec");
        }
    }
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::fold());
    assert_eq!(style_of_ring(obj(&s, proj), O_HOLE), LineStyle::dashed());
}

#[test]
fn project_into_step_copies_styles() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    set_ring(&mut s, id, O_HOLE, LineStyle::dashed());
    let proj = project(&mut s, id);
    assert_eq!(style_of_ring(obj(&s, proj), O_HOLE), LineStyle::dashed());
    assert_eq!(style_of_ring(obj(&s, proj), 0), LineStyle::Cut);
    assert_eq!(
        family(&s.doc().document, ObjectId(proj)),
        [ObjectId(id), ObjectId(proj)]
    );
}

#[test]
fn project_into_step_keeps_styles_of_moved_shapes() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    move_o_hole(&mut s, id, 3.0);
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    let proj = project(&mut s, id);
    let p = obj(&s, proj);
    assert_eq!(style_of_ring(p, O_HOLE), LineStyle::fold());
    // Keyed on the projection's own base: the original's moved hole.
    let key = flatcraft_engine::shapes::view::index_now(p).rings[O_HOLE].key;
    assert_eq!(p.line_styles.list[0].at, RingId::Ring(key));
}

#[test]
fn a_projection_keeps_its_own_styles() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let proj = project(&mut s, id);
    obj_mut(&mut s, proj).line_style = LineStyle::None;
    touch(&mut s, id);
    assert_eq!(obj(&s, id).line_style, LineStyle::Cut);
    assert_eq!(obj(&s, proj).line_style, LineStyle::None);

    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    move_o_hole(&mut s, id, 1.0);
    assert!(
        obj(&s, proj).line_styles.is_empty(),
        "never copied on follow"
    );
    assert_eq!(style_of_ring(obj(&s, proj), O_HOLE), LineStyle::None);
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::fold());
}

/// An "O" whose hole is cut only in a projection, as Move lines leaves
/// it: None in the original, Fold in a projection of object style None.
fn hole_moved_to_projection(s: &mut Session) -> (u64, u64) {
    let id = import_svg(s, "o", LETTER_O);
    let proj = project(s, id);
    obj_mut(s, proj).line_style = LineStyle::None;
    set_ring(s, proj, O_HOLE, LineStyle::fold());
    set_ring(s, id, O_HOLE, LineStyle::None);
    let r = touch(s, id);
    assert!(r.get(LINE_RESET_KEY).is_none(), "{r}");
    (id, proj)
}

#[test]
fn a_moved_line_is_cut_somewhere_after_a_shape_move() {
    let d = dirs();
    let mut s = session(&d);
    let (id, proj) = hole_moved_to_projection(&mut s);
    let r = move_o_hole(&mut s, id, 80.0);
    assert!(r.get(LINE_RESET_KEY).is_none(), "{r}");
    let (o, p) = (obj(&s, id), obj(&s, proj));
    let theirs = ring_in(&s.doc().document, ObjectId(id), O_HOLE, ObjectId(proj)).unwrap();
    assert_eq!(style_of_ring(p, theirs), LineStyle::fold(), "carried");
    assert_eq!(style_of_ring(o, O_HOLE), LineStyle::None);
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
    let step = p.step;
    assert_eq!(
        cut_elsewhere(&s.doc().document, ObjectId(id)),
        [(O_HOLE, step)]
    );

    // Back again, and again: it stays with its ring.
    move_o_hole(&mut s, id, -80.0);
    move_o_hole(&mut s, id, 40.0);
    let theirs = ring_in(&s.doc().document, ObjectId(id), O_HOLE, ObjectId(proj)).unwrap();
    assert_eq!(style_of_ring(obj(&s, proj), theirs), LineStyle::fold());
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
}

/// Makes the exceptions of `proj` on its rings `rings` lost: their keys
/// and its `basis` name a copy of its base 900 mm away, as if that copy
/// were the base they were last matched on. The other exceptions keep
/// keys of the base it has.
fn lose_rings(s: &mut Session, proj: u64, rings: &[usize]) {
    let p = obj_mut(s, proj);
    let index = flatcraft_engine::shapes::view::index_now(p);
    let mut far = (*p.geometry).clone();
    for c in &mut far {
        c.path.apply_affine(Affine::translate((900.0, 900.0)));
    }
    let far = Arc::new(far);
    let far_index = flatcraft_engine::shapes::index_of(&far);
    for &r in rings {
        let e = p
            .line_styles
            .list
            .iter_mut()
            .find(|e| e.at == RingId::Ring(index.rings[r].key))
            .expect("an exception on that ring");
        e.at = RingId::Ring(far_index.rings[r].key);
    }
    p.line_styles.basis = StyleBasis(Some(far));
}

#[test]
fn the_guard_resets_the_original_when_the_projection_loses_a_ring() {
    let d = dirs();
    let mut s = session(&d);
    let (id, proj) = hole_moved_to_projection(&mut s);
    lose_rings(&mut s, proj, &[O_HOLE]);
    let r = touch(&mut s, id);
    assert_eq!(
        r[LINE_RESET_KEY],
        json!([
            { "id": proj, "reset": 1, "kept": 0 },
            { "id": id, "reset": 1, "kept": 0 },
        ]),
        "{r}"
    );
    assert!(obj(&s, proj).line_styles.is_empty());
    assert!(obj(&s, id).line_styles.is_empty());
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::Cut);
    assert!(cut_nowhere(&s.doc().document, ObjectId(id)).is_empty());
}

#[test]
fn setting_none_on_purpose_is_left_alone() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let proj = project(&mut s, id);
    set_ring(&mut s, id, O_HOLE, LineStyle::None);
    set_ring(&mut s, proj, O_HOLE, LineStyle::None);
    let r = touch(&mut s, id);
    assert!(r.get(LINE_RESET_KEY).is_none(), "{r}");
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::None);
    assert_eq!(style_of_ring(obj(&s, proj), O_HOLE), LineStyle::None);
    assert_eq!(cut_nowhere(&s.doc().document, ObjectId(id)), [O_HOLE]);
    assert!(cut_elsewhere(&s.doc().document, ObjectId(id)).is_empty());
}

#[test]
fn convert_to_paths_keeps_a_shapes_styles() {
    let d = dirs();
    let mut s = session(&d);
    let id = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle", "x_mm": 10, "y_mm": 20,
                "settings": { "width_mm": 40, "height_mm": 30 } }),
    )["id"]
        .as_u64()
        .unwrap();
    {
        let o = obj_mut(&mut s, id);
        o.line_styles
            .set(RingId::Index(0), Some(LineStyle::fold()), &LineStyle::Cut);
    }
    touch(&mut s, id);
    assert_eq!(style_of_ring(obj(&s, id), 0), LineStyle::fold());

    run(&mut s, "object.text_to_paths", json!({ "ids": [id] }));
    let o = obj(&s, id);
    let key = flatcraft_engine::shapes::view::index_now(o).rings[0].key;
    assert_eq!(o.line_styles.list.len(), 1);
    assert_eq!(o.line_styles.list[0].at, RingId::Ring(key));
    assert_eq!(style_of_ring(o, 0), LineStyle::fold());
    // A shape edit afterwards keeps it with its ring.
    run(
        &mut s,
        "shape.move",
        json!({ "id": id, "shapes": [{ "shape": 1 }], "dx_mm": 5 }),
    );
    assert_eq!(style_of_ring(obj(&s, id), 0), LineStyle::fold());
}

#[test]
fn ring_in_maps_across_shape_edits() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let belly = ShapeRef {
        shape: 1,
        hole: Some(2),
    };
    put_edit(&mut s, id, belly, up(0.0), true);
    let a = project(&mut s, id);
    let b = project(&mut s, id);
    let doc = &s.doc().document;
    let (o, a, b) = (ObjectId(id), ObjectId(a), ObjectId(b));
    // The hidden belly is not written: the line is path 3 there.
    assert_eq!(ring_in(doc, o, LINE, a), Some(3));
    assert_eq!(ring_in(doc, a, 3, o), Some(LINE));
    assert_eq!(ring_in(doc, o, BELLY, a), None);
    assert_eq!(ring_in(doc, o, WINDOW, a), Some(WINDOW));
    assert_eq!(ring_in(doc, a, 3, b), Some(3));
    assert_eq!(ring_in(doc, o, LINE, o), Some(LINE));
    assert_eq!(family(doc, b), [o, a, b]);
}

#[test]
fn a_hide_in_the_original_keeps_the_projections_styles() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    let proj = project(&mut s, id);
    set_ring(&mut s, proj, LINE, LineStyle::fold());
    touch(&mut s, id);
    let belly = ShapeRef {
        shape: 1,
        hole: Some(2),
    };
    put_edit(&mut s, id, belly, up(0.0), true);
    let line = ring_in(&s.doc().document, ObjectId(id), LINE, ObjectId(proj)).unwrap();
    assert_eq!(line, 3);
    assert_eq!(style_of_ring(obj(&s, proj), line), LineStyle::fold());
    for r in 0..line {
        assert_eq!(style_of_ring(obj(&s, proj), r), LineStyle::Cut, "ring {r}");
    }
}

#[test]
fn cut_nowhere_lists_rings_none_everywhere() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    // A hidden ring is no line: None in the original, yet not listed.
    let window = ShapeRef {
        shape: 1,
        hole: Some(1),
    };
    put_edit(&mut s, id, window, up(0.0), true);
    let proj = project(&mut s, id);
    let theirs =
        |s: &Session, ring| ring_in(&s.doc().document, ObjectId(id), ring, ObjectId(proj)).unwrap();
    let (belly, line) = (theirs(&s, BELLY), theirs(&s, LINE));
    set_ring(&mut s, id, BELLY, LineStyle::None);
    set_ring(&mut s, proj, belly, LineStyle::None);
    set_ring(&mut s, id, LINE, LineStyle::None);
    set_ring(&mut s, proj, line, LineStyle::fold());
    set_ring(&mut s, id, WINDOW, LineStyle::None);
    let r = touch(&mut s, id);
    assert!(r.get(LINE_RESET_KEY).is_none(), "{r}");
    let doc = &s.doc().document;
    assert_eq!(cut_nowhere(doc, ObjectId(id)), [BELLY]);
    let step = obj(&s, proj).step;
    assert_ne!(step, StepId(1));
    assert_eq!(cut_elsewhere(doc, ObjectId(id)), [(LINE, step)]);
}

#[test]
fn the_guard_resets_only_the_lines_the_projection_lost() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let proj = project(&mut s, id);
    // The hole was moved to the projection (Fold there, None in the
    // original); the outer line is None in both, on purpose.
    obj_mut(&mut s, proj).line_style = LineStyle::None;
    set_ring(&mut s, proj, O_HOLE, LineStyle::fold());
    set_ring(&mut s, id, O_HOLE, LineStyle::None);
    set_ring(&mut s, id, 0, LineStyle::None);
    let r = touch(&mut s, id);
    assert!(r.get(LINE_RESET_KEY).is_none(), "{r}");
    assert_eq!(cut_nowhere(&s.doc().document, ObjectId(id)), [0]);

    lose_rings(&mut s, proj, &[O_HOLE]);
    let r = touch(&mut s, id);
    assert_eq!(
        r[LINE_RESET_KEY],
        json!([
            { "id": proj, "reset": 1, "kept": 0 },
            { "id": id, "reset": 1, "kept": 1 },
        ]),
        "{r}"
    );
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::Cut, "reset");
    assert_eq!(style_of_ring(obj(&s, id), 0), LineStyle::None, "on purpose");
    assert_eq!(
        style_of_ring(obj(&s, proj), 0),
        LineStyle::None,
        "on purpose"
    );
    assert_eq!(cut_nowhere(&s.doc().document, ObjectId(id)), [0]);
}

#[test]
fn the_guard_leaves_a_line_it_cannot_tell() {
    let d = dirs();
    let mut s = session(&d);
    let (id, proj) = hole_moved_to_projection(&mut s);
    {
        let p = obj_mut(&mut s, proj);
        let lost = RingKey {
            hole: true,
            closed: true,
            centre_mm: [900.0, 900.0],
            size_mm: [1.0, 1.0],
            measure: 1.0,
        };
        p.line_styles.list[0].at = RingId::Ring(lost);
        // A base it was never on: which ring it was cannot be told.
        p.line_styles.basis = StyleBasis(Some(Arc::new(Vec::new())));
    }
    let r = touch(&mut s, id);
    assert_eq!(
        r[LINE_RESET_KEY],
        json!([{ "id": proj, "reset": 1, "kept": 0 }]),
        "{r}"
    );
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::None);
    assert_eq!(cut_nowhere(&s.doc().document, ObjectId(id)), [O_HOLE]);
}

// ---------------------------------------------------------------- commands

fn undo_len(s: &Session) -> usize {
    s.doc().undo.undo_len()
}

/// The text of a refusal of `id`; panics when it runs or fails otherwise.
fn refusal(s: &mut Session, id: &str, params: Value) -> String {
    match s.execute(id, params, flatcraft_engine::session::Origin::User) {
        Ok(v) => panic!("{id} was not refused: {v}"),
        Err(flatcraft_engine::session::CommandError::Refused(why)) => why,
        Err(e) => panic!("{id}: not a refusal: {e:?}"),
    }
}

fn shape_style(s: &mut Session, id: u64, shapes: Value, style: &str) -> Value {
    run(
        s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": shapes, "style": style }),
    )
}

fn add_basic(s: &mut Session, kind: &str) -> u64 {
    run(
        s,
        "object.add_basic_shape",
        json!({ "kind": kind, "center_mm": [60, 60] }),
    )["id"]
        .as_u64()
        .unwrap()
}

#[test]
fn set_line_style_sets_and_keeps_presets() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let before = undo_len(&s);
    let r = run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold" }),
    );
    assert_eq!(r["ids"], json!([id]));
    assert_eq!(obj(&s, id).line_style, LineStyle::fold());
    assert_eq!(undo_len(&s), before + 1, "one undo step");

    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "tear_off", "gap_mm": 1.0 }),
    );
    assert_eq!(
        obj(&s, id).line_style,
        LineStyle::TearOff {
            cut_mm: 2.0,
            gap_mm: 1.0
        },
        "a missing length takes the preset"
    );
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "dashed", "pattern_mm": [4, 1, 1, 1], "offset_mm": 0.5 }),
    );
    assert_eq!(
        obj(&s, id).line_style,
        LineStyle::Dashed {
            pattern_mm: vec![4.0, 1.0, 1.0, 1.0],
            offset_mm: 0.5
        }
    );
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "cut" }),
    );
    assert_eq!(obj(&s, id).line_style, LineStyle::Cut);

    // A length the style does not have, and one out of range.
    let why = refusal(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "cut", "gap_mm": 1.0 }),
    );
    assert!(why.contains("gap_mm"), "{why}");
    let why = refusal(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "dashed", "pattern_mm": [1, 2, 3] }),
    );
    assert_eq!(why, flatcraft_core::line_style::PATTERN_RANGE);
}

#[test]
fn set_line_style_drops_equal_exceptions() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    set_ring(&mut s, id, O_HOLE, LineStyle::fold());
    set_ring(&mut s, id, 0, LineStyle::dashed());
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold" }),
    );
    let o = obj(&s, id);
    assert_eq!(o.line_style, LineStyle::fold());
    assert_eq!(
        o.line_styles.list.len(),
        1,
        "the Fold hole is the object now"
    );
    assert_eq!(style_of_ring(o, 0), LineStyle::dashed());
    assert_eq!(style_of_ring(o, O_HOLE), LineStyle::fold());
}

#[test]
fn set_line_style_is_shared_by_linked_copies() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let r = run(
        &mut s,
        "object.copies",
        json!({ "id": id, "count": 1, "linked": true }),
    );
    let copy = r["ids"][0].as_u64().unwrap();
    let r = run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "none" }),
    );
    let mut ids: Vec<u64> = r["ids"]
        .as_array()
        .unwrap()
        .iter()
        .map(|v| v.as_u64().unwrap())
        .collect();
    ids.sort_unstable();
    assert_eq!(ids, [id, copy]);
    assert_eq!(obj(&s, copy).line_style, LineStyle::None);

    let before = undo_len(&s);
    shape_style(&mut s, copy, json!([{ "shape": 1, "hole": 1 }]), "fold");
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    assert_eq!(style_of_ring(obj(&s, id), O_HOLE), LineStyle::fold());
}

#[test]
fn set_line_style_refuses_a_lone_pattern() {
    let d = dirs();
    let mut s = session(&d);
    let pattern = run(
        &mut s,
        "tools.test_patterns",
        json!({ "preset": "peel_test" }),
    )["id"]
        .as_u64()
        .unwrap();
    let why = refusal(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [pattern], "style": "fold" }),
    );
    assert_eq!(why, flatcraft_engine::commands::line_styles::PATTERN_STYLE);
    let b = run(
        &mut s,
        "object.add_bridge",
        json!({ "points_mm": [[10, 10], [20, 10]] }),
    )["id"]
        .as_u64()
        .unwrap();
    let why = refusal(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [b], "style": "fold" }),
    );
    assert_eq!(why, flatcraft_engine::commands::bridge::NO_CUT);
    // Named with something else, both are passed by.
    let id = import_svg(&mut s, "o", LETTER_O);
    let r = run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [pattern, b, id], "style": "fold" }),
    );
    assert_eq!(r["ids"], json!([id]));
    assert_eq!(obj(&s, pattern).line_style, LineStyle::Cut);
    assert_eq!(obj(&s, b).line_style, LineStyle::Cut);
}

#[test]
fn shape_set_line_style_sets_one_hole() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let before = undo_len(&s);
    let r = shape_style(&mut s, id, json!([{ "shape": 1, "hole": 1 }]), "tear_off");
    assert_eq!(r["id"], json!(id));
    assert_eq!(r["shapes"], json!([{ "shape": 1, "hole": 1 }]));
    assert_eq!(r["style"]["kind"], "tear_off");
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    let o = obj(&s, id);
    assert_eq!(style_of_ring(o, O_HOLE), LineStyle::tear_off());
    assert_eq!(style_of_ring(o, 0), LineStyle::Cut);
    let key = flatcraft_engine::shapes::view::index_now(o).rings[O_HOLE].key;
    assert_eq!(o.line_styles.list[0].at, RingId::Ring(key));

    let why = refusal(
        &mut s,
        "shape.set_line_style",
        json!({ "id": id, "shapes": [{ "shape": 1, "hole": 2 }], "style": "fold" }),
    );
    assert!(why.starts_with("There is no hole 2"), "{why}");
}

#[test]
fn shape_set_line_style_sets_an_outer_ring_and_its_hole() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let r = shape_style(
        &mut s,
        id,
        json!([{ "shape": 1 }, { "shape": 1, "hole": 1 }]),
        "dashed",
    );
    assert_eq!(
        r["shapes"],
        json!([{ "shape": 1 }, { "shape": 1, "hole": 1 }])
    );
    let o = obj(&s, id);
    assert_eq!(style_of_ring(o, 0), LineStyle::dashed());
    assert_eq!(style_of_ring(o, O_HOLE), LineStyle::dashed());
    // The outer ring alone leaves its hole as it is.
    shape_style(&mut s, id, json!([{ "shape": 1 }]), "fold");
    let o = obj(&s, id);
    assert_eq!(style_of_ring(o, 0), LineStyle::fold());
    assert_eq!(style_of_ring(o, O_HOLE), LineStyle::dashed());
}

#[test]
fn shape_set_line_style_object_removes_the_exception() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    shape_style(&mut s, id, json!([{ "shape": 1, "hole": 1 }]), "fold");
    assert_eq!(obj(&s, id).line_styles.list.len(), 1);
    let before = undo_len(&s);
    let r = shape_style(&mut s, id, json!([{ "shape": 1, "hole": 1 }]), "object");
    assert_eq!(r["style"], "object");
    assert!(obj(&s, id).line_styles.is_empty());
    assert_eq!(undo_len(&s), before + 1, "one undo step");
    // A style equal to the object's keeps no exception either.
    shape_style(&mut s, id, json!([{ "shape": 1, "hole": 1 }]), "cut");
    assert!(obj(&s, id).line_styles.is_empty());
}

#[test]
fn shape_set_line_style_works_inside_a_basic_shape() {
    let d = dirs();
    let mut s = session(&d);
    let star = add_basic(&mut s, "star");
    shape_style(&mut s, star, json!([{ "shape": 1 }]), "none");
    let o = obj(&s, star);
    assert_eq!(o.line_styles.list[0].at, RingId::Index(0));
    assert_eq!(style_of_ring(o, 0), LineStyle::None);
    // A text still has no lines of its own to style.
    let mut s = text_session(&d);
    let t = run(
        &mut s,
        "object.text",
        json!({ "text": "O", "at": { "x": 20.0, "y": 30.0 } }),
    )["id"]
        .as_u64()
        .unwrap();
    let why = refusal(
        &mut s,
        "shape.set_line_style",
        json!({ "id": t, "shapes": [{ "shape": 1 }], "style": "fold" }),
    );
    assert_eq!(why, flatcraft_engine::text::TEXT_NO_SHAPES);
}

#[test]
fn object_shapes_lists_a_basic_shapes_rings() {
    let d = dirs();
    let mut s = session(&d);
    let rect = add_basic(&mut s, "rectangle");
    let r = run(&mut s, "object.shapes", json!({ "id": rect }));
    let shapes = r["shapes"].as_array().unwrap();
    assert_eq!(shapes.len(), 1, "{r}");
    assert_eq!(shapes[0]["kind"], "shape");
    let line = add_basic(&mut s, "line");
    let r = run(&mut s, "object.shapes", json!({ "id": line }));
    assert_eq!(r["shapes"][0]["kind"], "line");
}

#[test]
fn shape_move_still_refuses_a_basic_shape() {
    let d = dirs();
    let mut s = session(&d);
    let star = add_basic(&mut s, "star");
    for (cmd, extra) in [
        ("shape.move", json!({ "dx_mm": 1.0 })),
        ("shape.scale", json!({ "factor": 2.0 })),
        ("shape.rotate", json!({ "degrees": 10.0 })),
        ("shape.hide", json!({})),
    ] {
        let mut p = json!({ "id": star, "shapes": [{ "shape": 1 }] });
        for (k, v) in extra.as_object().unwrap() {
            p[k] = v.clone();
        }
        assert_eq!(
            refusal(&mut s, cmd, p),
            flatcraft_engine::basic_shape::CONVERT_FIRST,
            "{cmd}"
        );
    }
}

#[test]
fn a_new_line_starts_as_fold() {
    let d = dirs();
    let mut s = session(&d);
    let line = add_basic(&mut s, "line");
    assert_eq!(obj(&s, line).line_style, LineStyle::fold());
    let rect = add_basic(&mut s, "rectangle");
    assert_eq!(obj(&s, rect).line_style, LineStyle::Cut);
}

#[test]
fn document_state_lists_the_styles() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    let row = |s: &mut Session| {
        run(s, "document.state", json!({}))["objects"]
            .as_array()
            .unwrap()
            .iter()
            .find(|o| o["id"] == json!(id))
            .unwrap()
            .clone()
    };
    let o = row(&mut s);
    assert_eq!(o["line_style"], json!({ "kind": "cut" }));
    assert_eq!(o["line_styles"], json!([]));
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold" }),
    );
    shape_style(&mut s, id, json!([{ "shape": 1, "hole": 1 }]), "none");
    let o = row(&mut s);
    assert_eq!(
        o["line_style"],
        json!({ "kind": "fold", "cut_mm": 1.0, "gap_mm": 2.0 })
    );
    assert_eq!(
        o["line_styles"],
        json!([{ "shape": { "shape": 1, "hole": 1 }, "style": { "kind": "none" } }])
    );
    // A basic shape's exception names its ring too.
    let star = add_basic(&mut s, "star");
    shape_style(&mut s, star, json!([{ "shape": 1 }]), "dashed");
    let st = run(&mut s, "document.state", json!({}));
    let row = st["objects"]
        .as_array()
        .unwrap()
        .iter()
        .find(|o| o["id"] == json!(star))
        .unwrap();
    assert_eq!(row["line_styles"][0]["shape"], json!({ "shape": 1 }));
    assert_eq!(row["line_styles"][0]["style"]["kind"], "dashed");
}

#[test]
fn object_shapes_names_each_rings_style() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "donkey", DONKEY);
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "fold" }),
    );
    shape_style(&mut s, id, json!([{ "shape": 1, "hole": 2 }]), "none");
    shape_style(&mut s, id, json!([{ "shape": 3 }]), "tear_off");
    let r = run(&mut s, "object.shapes", json!({ "id": id }));
    let shapes = &r["shapes"];
    assert_eq!(shapes[0]["line_style"], "object");
    assert_eq!(shapes[0]["holes"][0]["line_style"], "object");
    assert_eq!(
        shapes[0]["holes"][1]["line_style"],
        json!({ "kind": "none" })
    );
    assert_eq!(shapes[1]["line_style"], "object");
    assert_eq!(
        shapes[2]["line_style"],
        json!({ "kind": "tear_off", "cut_mm": 2.0, "gap_mm": 0.5 })
    );
}

/// Two open lines 60 mm long, each a path of its own; `a` and `b` are
/// their dash attributes.
fn two_lines(a: &str, b: &str) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="80mm" height="40mm" viewBox="0 0 80 40"><path d="M10 10H70" fill="none" stroke="#000" stroke-width="0.2" {a}/><path d="M10 30H70" fill="none" stroke="#000" stroke-width="0.2" {b}/></svg>"##
    )
}

const FILE_DASH: &str = r#"stroke-dasharray="3 2" stroke-dashoffset="1""#;

/// `got` is Dashed with `pattern` and `offset` within 1e-6 mm.
fn assert_dashed(got: &LineStyle, pattern: &[f64], offset: f64) {
    let LineStyle::Dashed {
        pattern_mm,
        offset_mm,
    } = got
    else {
        panic!("not dashed: {got:?}");
    };
    assert_eq!(pattern_mm.len(), pattern.len(), "{got:?}");
    for (g, w) in pattern_mm.iter().zip(pattern) {
        assert!((g - w).abs() < 1e-6, "{got:?}");
    }
    assert!((offset_mm - offset).abs() < 1e-6, "{got:?}");
}

#[test]
fn an_all_dashed_file_dashes_the_object() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "lines", &two_lines(FILE_DASH, FILE_DASH));
    let o = obj(&s, id);
    assert_dashed(&o.line_style, &[3.0, 2.0], 1.0);
    assert!(o.line_styles.is_empty(), "{:?}", o.line_styles);
}

#[test]
fn one_dashed_path_gets_an_exception() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "lines", &two_lines("", FILE_DASH));
    let o = obj(&s, id);
    assert_eq!(o.line_style, LineStyle::Cut);
    assert_eq!(o.line_styles.list.len(), 1);
    assert_eq!(style_of_ring(o, 0), LineStyle::Cut);
    assert_dashed(&style_of_ring(o, 1), &[3.0, 2.0], 1.0);
}

/// The lengths of the dashes of `id`'s cut.
fn dash_lengths(s: &Session, id: u64) -> Vec<f64> {
    use kurbo::ParamCurveArclen;
    s.cut_geometry()
        .unwrap()
        .pieces(ObjectId(id))
        .iter()
        .filter(|p| p.dash)
        .map(|p| p.path.segments().map(|g| g.arclen(1e-9)).sum())
        .collect()
}

#[test]
fn a_scaled_object_scales_file_dashes() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(
        &mut s,
        "lines",
        &two_lines(r#"stroke-dasharray="3 2""#, r#"stroke-dasharray="3 2""#),
    );
    // 60 mm of 3 mm dashes and 2 mm gaps: 12 dashes per line.
    let before = dash_lengths(&s, id);
    assert_eq!(before.len(), 24, "{before:?}");
    assert!(before.iter().all(|l| (l - 3.0).abs() < 1e-6), "{before:?}");
    run(&mut s, "object.scale", json!({ "ids": [id], "factor": 2 }));
    let after = dash_lengths(&s, id);
    assert_eq!(after.len(), 24, "{after:?}");
    assert!(after.iter().all(|l| (l - 6.0).abs() < 1e-6), "{after:?}");
}

#[test]
fn a_project_with_file_dashes_reopens() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "lines", &two_lines("", FILE_DASH));
    let styles = obj(&s, id).line_styles.list.clone();
    let path = d.out.path().join("p.flatcraft");
    run(&mut s, "project.save", json!({ "path": path }));

    let mut s = session(&d);
    run(&mut s, "project.open", json!({ "path": path }));
    let o = obj(&s, id);
    assert_eq!(o.line_style, LineStyle::Cut);
    assert_eq!(o.line_styles.list, styles);
    assert_dashed(&style_of_ring(o, 1), &[3.0, 2.0], 1.0);
}

#[test]
fn a_pdf_with_dashes_keeps_them() {
    let d = dirs();
    let mut s = session(&d);
    let pdf = flatcraft_import::pdf::testing::pdf("<< >>", b"[6 4] 0 d 10 10 m 90 10 l S", &[]);
    let path = d.out.path().join("dashed.pdf");
    std::fs::write(&path, pdf).unwrap();
    let id = run(&mut s, "object.import", json!({ "path": path }))["id"]
        .as_u64()
        .unwrap();
    let pt = 25.4 / 72.0;
    assert_dashed(&obj(&s, id).line_style, &[6.0 * pt, 4.0 * pt], 0.0);
}

#[test]
fn an_unusable_file_dash_is_cut_with_a_warning() {
    let d = dirs();
    let mut s = session(&d);
    let svg = two_lines(r#"stroke-dasharray="0 2""#, r#"stroke-dasharray="0.05 1""#);
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "lines" }),
    );
    let id = r["id"].as_u64().unwrap();
    assert_eq!(obj(&s, id).line_style, LineStyle::Cut);
    assert!(obj(&s, id).line_styles.is_empty());
    let issue = r["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "dashes_unusable")
        .unwrap_or_else(|| panic!("{r}"))
        .clone();
    assert_eq!(issue["severity"], "warning");
    assert_eq!(issue["paths"], 2);
    assert_eq!(
        issue["message"],
        "'lines': 2 dashed lines have a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so they are cut as whole lines."
    );
    assert_eq!(
        issue["hint"],
        "Give each dash and gap 0.1 to 100 mm, with at most 16 lengths, in your drawing app, or pick a line style here."
    );
    // One such line has a message of its own.
    let svg = two_lines(r#"stroke-dasharray="0 2""#, "");
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "line" }),
    );
    let issue = r["report"]["issues"]
        .as_array()
        .unwrap()
        .iter()
        .find(|i| i["code"] == "dashes_unusable")
        .unwrap_or_else(|| panic!("{r}"))
        .clone();
    assert_eq!(issue["paths"], 1);
    assert_eq!(
        issue["message"],
        "'line': 1 dashed line has a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so it is cut as a whole line."
    );
}

#[test]
fn a_dash_over_100_mm_is_unusable_too() {
    let d = dirs();
    let mut s = session(&d);
    let svg = two_lines(r#"stroke-dasharray="150 2""#, "");
    let r = run(
        &mut s,
        "object.import_svg",
        json!({ "svg": svg, "name": "long" }),
    );
    let id = r["id"].as_u64().unwrap();
    assert_eq!(obj(&s, id).line_style, LineStyle::Cut);
    assert!(
        r["report"]["issues"]
            .as_array()
            .unwrap()
            .iter()
            .any(|i| i["code"] == "dashes_unusable" && i["paths"] == 1),
        "{r}"
    );
}

#[test]
fn a_line_given_the_objects_pattern_at_90_percent_keeps_no_exception() {
    let d = dirs();
    let mut s = session(&d);
    let id = import_svg(&mut s, "o", LETTER_O);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id], "factor": 0.9 }),
    );
    let pattern = json!([3, 2]);
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": [id], "style": "dashed", "pattern_mm": pattern }),
    );
    run(
        &mut s,
        "shape.set_line_style",
        json!({
            "id": id,
            "shapes": [{ "shape": 1, "hole": 1 }],
            "style": "dashed",
            "pattern_mm": pattern,
        }),
    );
    let o = obj(&s, id);
    assert!(
        o.line_styles.is_empty(),
        "the hole has the object's style: {:?} vs {:?}",
        o.line_styles.list,
        o.line_style
    );
}
