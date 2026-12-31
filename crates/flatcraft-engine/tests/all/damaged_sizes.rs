//! A damaged file can have any number for the width of a stroke or for a place.
//! The object may be drawn and cut as it can be, but nothing panics.

use crate::common;

use common::{dirs, import_svg, run, session};
use flatcraft_core::document::ObjectId;
use flatcraft_engine::cutgeom::{Knife, cut_bounds, cut_outline, loose_object_bounds};
use flatcraft_engine::{job, report};
use kurbo::BezPath;
use serde_json::json;

#[test]
fn an_object_of_no_sensible_size_stops_nothing() {
    let d = dirs();
    let square = "M10 10h20v20h-20z";
    for (line, width_mm) in [
        (square, 1e300),
        (square, f64::MAX),
        (square, 1e7),
        ("M10 10h5M50 60z", 1e300),
        ("M10 10h1e300v20h-20z", 2.0),
        ("M10 10h20C1e30 1e30 1e30 0 20 20z", 2.0),
        ("M1e300 1e300z", 2.0),
    ] {
        for mode in [
            "all_lines",
            "object_outlines",
            "merged_outline",
            "visible_outline",
        ] {
            let mut s = session(&d);
            let svg = format!(
                r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="100mm" viewBox="0 0 100 100"><path d="{square}" fill="none" stroke="#000" stroke-width="2"/></svg>"##
            );
            let id = import_svg(&mut s, "damaged", &svg);
            run(
                &mut s,
                "object.set_cut_options",
                json!({ "ids": [id], "mode": mode, "strokes": "outline" }),
            );
            let o = &mut s.doc_mut().document.objects[0];
            let mut paths = o.geometry.to_vec();
            paths[0].path = BezPath::from_svg(line).unwrap();
            paths[0].paint.stroke.as_mut().unwrap().width_mm = width_mm;
            o.geometry = std::sync::Arc::new(paths);
            // Each of them may refuse or leave something out.
            let o = s.doc().document.get(ObjectId(id)).unwrap();
            let _ = (loose_object_bounds(o), cut_bounds(o, Knife::default()));
            let _ = cut_outline(o, Knife::default());
            let _ = s.cut_geometry().unwrap();
            let _ = job::build(&s);
            let _ = report::check(&job::JobInput::of_the_design(&s).unwrap(), None);
        }
    }
}
