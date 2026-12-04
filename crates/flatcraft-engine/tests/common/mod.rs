//! Helpers shared by the engine tests: a session on two tempdirs (the
//! config dir and the output folder) and a command run that panics with
//! the command's id.

#![allow(dead_code, reason = "each test file uses only some of the helpers")]

use flatcraft_device::ProfileStore;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use serde_json::Value;

/// The config dir and the output folder of a test session.
pub struct Dirs {
    pub config: tempfile::TempDir,
    pub out: tempfile::TempDir,
}

pub fn dirs() -> Dirs {
    Dirs {
        config: tempfile::tempdir().unwrap(),
        out: tempfile::tempdir().unwrap(),
    }
}

/// A session on `d`: profiles from the config dir, output to `d.out`.
pub fn session(d: &Dirs) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(d.out.path().to_path_buf()))
        .save(d.config.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, d.config.path().to_path_buf())
}

/// [`session`] with the test fonts: the shipped faces plus the fixtures,
/// ready at once. Never the fonts of this computer.
pub fn text_session(d: &Dirs) -> Session {
    let mut s = session(d);
    s.set_fonts(flatcraft_import::text::testing::fixed_library());
    s
}

/// Runs `id` as the person and returns its result.
pub fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

/// A traced-looking design: each ring is a path of its own, as `trace.rs`
/// gives. Body 0..80 x 0..50; a window hole 5..25 x 5..25 with an island
/// 10..20 x 10..20 in it; a belly hole 30..50 x 40..46, 4 mm above the
/// bottom edge; an open stroked line from 60,10 to 75,10.
pub const DONKEY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H80V50H0Z" fill="#000"/>
<path d="M5 5H25V25H5Z" fill="#000"/>
<path d="M10 10H20V20H10Z" fill="#000"/>
<path d="M30 40H50V46H30Z" fill="#000"/>
<path d="M60 10L75 10" fill="none" stroke="#000" stroke-width="0.5"/>
</svg>"##;

/// One path, two subpaths, even-odd: an "O".
pub const LETTER_O: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 0H20V20H0Z M5 5V15H15V5Z"/></svg>"#;

/// One non-zero path whose inner ring runs the same way: painted solid.
pub const SAME_WAY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z M5 5H15V15H5Z"/></svg>"#;

/// Imports `svg` as an object named `name` and returns its id.
pub fn import_svg(s: &mut Session, name: &str, svg: &str) -> u64 {
    run(
        s,
        "object.import_svg",
        serde_json::json!({ "svg": svg, "name": name }),
    )["id"]
        .as_u64()
        .unwrap()
}

/// Puts the edit of the ring `r` names straight into object `id`'s shape
/// edits, keyed by the index of its base geometry, then renames the object
/// to its own name so the end of the command writes the edited geometry.
/// An edit that is identity and shown is removed. For tests that need an
/// edit without the shape commands.
pub fn put_edit(
    s: &mut Session,
    id: u64,
    r: flatcraft_core::shapes::ShapeRef,
    affine: [f64; 6],
    hidden: bool,
) {
    use flatcraft_core::shapes::{ShapeEdit, ShapeEdits, is_identity};
    let o = s
        .doc_mut()
        .document
        .get_mut(flatcraft_core::document::ObjectId(id))
        .unwrap();
    let base = base_of(o);
    let index = flatcraft_engine::shapes::index_of(&base);
    let ring = index.rings[index.ring_of(r).expect("no such shape")].key;
    let shapes = o.shapes.get_or_insert_with(|| ShapeEdits {
        edits: Vec::new(),
        basis: Default::default(),
    });
    shapes.edits.retain(|e| e.ring != ring);
    if hidden || !is_identity(&affine) {
        shapes.edits.push(ShapeEdit {
            ring,
            affine,
            hidden,
        });
    }
    let name = o.name.clone();
    run(
        s,
        "object.rename",
        serde_json::json!({ "id": id, "name": name }),
    );
}

/// The base geometry of `o`: the one its edits were last built on, else
/// its geometry.
pub fn base_of(
    o: &flatcraft_core::document::Object,
) -> std::sync::Arc<Vec<flatcraft_core::geometry::CutPath>> {
    o.shapes
        .as_ref()
        .and_then(|s| s.basis.0.as_ref())
        .map_or_else(|| o.geometry.clone(), |b| b.base.clone())
}

/// Per ring of the base geometry, its flattened points placed on the mat,
/// read through the last build's `ring_map`; empty for a hidden ring.
/// Without edits the geometry is the base, ring for ring.
pub fn placed_rings(s: &Session, id: u64) -> Vec<Vec<kurbo::Point>> {
    placed_rings_of(
        s.doc()
            .document
            .get(flatcraft_core::document::ObjectId(id))
            .unwrap(),
    )
}

/// [`placed_rings`] of an object of any document.
pub fn placed_rings_of(o: &flatcraft_core::document::Object) -> Vec<Vec<kurbo::Point>> {
    use flatcraft_engine::shapes::subpaths;
    let index = flatcraft_engine::shapes::index_of(&base_of(o));
    let placement = o.transform.affine(o.local_bounds);
    let mut out = vec![Vec::new(); index.rings.len()];
    let built = o.shapes.as_ref().and_then(|s| s.basis.0.as_ref());
    for (p, cut) in o.geometry.iter().enumerate() {
        for (sub, (part, _)) in subpaths(&cut.path).into_iter().enumerate() {
            let ring = match built {
                Some(b) => b.ring_map[p][sub],
                None => index
                    .rings
                    .iter()
                    .position(|r| r.path == p && r.sub == sub)
                    .unwrap(),
            };
            let mut points = Vec::new();
            kurbo::flatten(&(placement * part), 0.01, |el| match el {
                kurbo::PathEl::MoveTo(a) | kurbo::PathEl::LineTo(a) => points.push(a),
                _ => {}
            });
            out[ring] = points;
        }
    }
    out
}

/// The cut toolpaths of the job, as point lists.
pub fn cut_lines(s: &Session) -> Vec<Vec<kurbo::Point>> {
    flatcraft_engine::job::build(s)
        .unwrap()
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Cut)
        .map(|t| t.points.clone())
        .collect()
}

/// Every point the cut toolpaths of the job go through.
pub fn cut_points(s: &Session) -> Vec<kurbo::Point> {
    cut_lines(s).into_iter().flatten().collect()
}

/// The weed toolpaths of the job, as point lists. The job must have room
/// for its weed box.
pub fn weed_paths(s: &Session) -> Vec<Vec<kurbo::Point>> {
    let built = flatcraft_engine::job::build(s).unwrap();
    assert!(
        !built.warnings.iter().any(|w| w.starts_with("The weed box")),
        "{:?}",
        built.warnings
    );
    built
        .plan
        .toolpaths
        .iter()
        .filter(|t| t.kind == flatcraft_path::ToolpathKind::Weed)
        .map(|t| t.points.clone())
        .collect()
}

/// Moves object `id` well inside the cutting area, so a weed box fits.
pub fn move_in(s: &mut Session, id: u64) {
    let area = &run(s, "document.state", serde_json::json!({}))["cutting_area_mm"];
    let (x, y) = (area["x0"].as_f64().unwrap(), area["y0"].as_f64().unwrap());
    run(
        s,
        "object.move",
        serde_json::json!({ "ids": [id], "x_mm": x + 20.0, "y_mm": y + 20.0 }),
    );
}
