//! The line styles of a document that did not change are not read again:
//! their facts, the indexes under them and the families are kept by the
//! state of each object. A test binary of its own, so no other test fills
//! the process-wide caches between two reads.

use crate::common;

use common::*;
use flatcraft_engine::line_styles::{facts_read_here, family_passes_here, resolve};
use flatcraft_engine::report::cut_nowhere_issues;
use flatcraft_engine::shapes::index::computed_here;
use serde_json::json;

/// A filled sheet `w` mm wide with a line across it, each a path of its
/// own: shape 1 and the line, shape 2.
fn sheet(w: f64) -> String {
    format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="20mm" viewBox="0 0 {w} 20"><path d="M0 0H{w}V20H0Z" fill="#000"/><path d="M0 10H{w}" fill="none" stroke="#000" stroke-width="0.5"/></svg>"##
    )
}

#[test]
fn a_second_read_of_an_unchanged_document_reads_nothing() {
    let d = dirs();
    let mut s = session(&d);
    let step = run(&mut s, "steps.add", json!({}))["id"].as_u64().unwrap();
    let mut ids = Vec::new();
    // More objects of their own geometry than the index cache holds.
    for k in 0..24 {
        let id = import_svg(&mut s, &format!("s{k}"), &sheet(30.0 + k as f64));
        ids.push(id);
    }
    run(
        &mut s,
        "object.set_line_style",
        json!({ "ids": ids[..12], "style": "tear_off" }),
    );
    // The line of the others is cut in step 2, and None in step 1.
    for &id in &ids[12..] {
        run(
            &mut s,
            "shape.move_to_step",
            json!({ "id": id, "shapes": [{ "shape": 2 }], "step": step }),
        );
    }
    // One line is cut nowhere: the moved line is None there too.
    let doc = s.doc().document.clone();
    let projection = doc
        .objects
        .iter()
        .find(|o| o.projection.is_some_and(|p| p.source.0 == ids[23]))
        .unwrap()
        .id
        .0;
    run(
        &mut s,
        "shape.set_line_style",
        json!({ "id": projection, "shapes": [{ "shape": 2 }], "style": "none" }),
    );
    let doc = s.doc().document.clone();
    let read = |doc: &flatcraft_core::document::Document| {
        let styled = doc.objects.iter().filter_map(resolve).count();
        (styled, cut_nowhere_issues(doc).len())
    };
    // Styled: 12 tear-off, 12 originals and their 12 projections.
    let first = read(&doc);
    assert_eq!(first, (36, 1));
    // Cut elsewhere: the line of 11 originals, the sheet of 12
    // projections. The window keeps these per revision.
    let elsewhere = flatcraft_engine::line_styles::cut_elsewhere_all(&doc);
    assert_eq!(elsewhere.len(), 23);
    let (index, facts, families) = (computed_here(), facts_read_here(), family_passes_here());
    assert_eq!(read(&doc), first);
    assert_eq!(
        family_passes_here() - families,
        0,
        "no family is read again"
    );
    assert_eq!(
        flatcraft_engine::line_styles::cut_elsewhere_all(&doc),
        elsewhere
    );
    assert_eq!(computed_here() - index, 0, "no index is read again");
    assert_eq!(
        facts_read_here() - facts,
        0,
        "no object's facts are read again"
    );
}
