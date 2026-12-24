//! Handwriting as an object: the strokes of its lines placed on a page,
//! the page kept or fitted on the mat, and the strokes found again.

use crate::common;

use common::{dirs, run, session};
use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::handwriting::{Handwriting, Line};
use flatcraft_core::text::Align;
use flatcraft_engine::session::Session;
use serde_json::json;

/// The words `words` at 8 mm, left aligned, with no strokes counted yet.
fn hand(words: &[&str]) -> Handwriting {
    Handwriting {
        lines: words
            .iter()
            .map(|w| Line {
                words: (*w).into(),
                strokes: 0,
                model: if w.is_empty() { "" } else { "made-up" }.into(),
                hard_to_read: false,
            })
            .collect(),
        size_mm: 8.0,
        line_spacing: 1.0,
        align: Align::Left,
        neatness: 0.5,
        baseline: [0.0, 0.0],
    }
}

fn obj(s: &Session, id: u64) -> &Object {
    s.doc().document.get(ObjectId(id)).unwrap()
}

#[test]
fn strokes_that_do_not_match_the_paths_still_load() {
    let d = dirs();
    let mut s = session(&d);
    let svg = r##"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="10mm" viewBox="0 0 20 10" fill="none" stroke="#000000"><path d="M0 0L5 8"/><path d="M8 0L20 10"/></svg>"##;
    let id = common::import_svg(&mut s, "Card", svg);
    for strokes in [0, 1, 7, usize::MAX] {
        let mut h = hand(&["Liebe Marta", "alles Gute"]);
        h.lines[0].strokes = strokes;
        h.lines[1].strokes = strokes;
        let doc = &mut s.doc_mut().document;
        doc.get_mut(ObjectId(id)).unwrap().handwriting = Some(h.clone());
        let before = obj(&s, id).clone();
        let path = d.out.path().join("card.flatcraft");
        run(&mut s, "project.save", json!({ "path": path }));
        run(&mut s, "project.open", json!({ "path": path }));
        let o = obj(&s, id);
        assert_eq!(o.handwriting, Some(h), "{strokes} strokes");
        assert_eq!(o.geometry, before.geometry);
        assert_eq!(o.transform, before.transform);
    }
}
