//! Gift tags.

use super::*;

/// A tag with clipped top corners and a hole, then 5 linked copies
/// around the middle of the mat.
pub fn gift_tags(s: &Session) {
    let (x0, x1, top, bottom) = (132.0, 168.0, 30.0, 92.0);
    let tag = poly(&[
        (x0 + 11.0, top),
        (x1 - 11.0, top),
        (x1, top + 11.0),
        (x1, bottom),
        (x0, bottom),
        (x0, top + 11.0),
    ]);
    let hole = circle(150.0, top + 10.0, 3.5);
    let id = import(s, "Gift tag", &format!("{tag}{hole}"));
    run(
        s,
        "object.circular_copies",
        json!({ "ids": [id], "count": 6, "center_mm": [150.0, 150.0], "linked": true }),
    );
}

#[test]
fn the_gift_tags_cut_each_hole_before_its_tag() {
    let sample = SAMPLES.iter().find(|x| x.id == "gift-tags").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut st = s.lock().unwrap();
    flatcraft_engine::commands::project::open_bytes(&mut st, sample.bytes, "tags").unwrap();
    let job = flatcraft_engine::job::build(&st).unwrap();
    let boxes: Vec<kurbo::Rect> = job
        .plan
        .toolpaths
        .iter()
        .map(|t| {
            t.points.iter().fold(
                kurbo::Rect::from_points(t.points[0], t.points[0]),
                |r, p| r.union_pt(*p),
            )
        })
        .collect();
    let holes: Vec<usize> = (0..boxes.len())
        .filter(|&i| boxes[i].width() < 10.0)
        .collect();
    assert_eq!(holes.len(), 6, "one hole per tag");
    assert_eq!(boxes.len(), 12);
    for h in holes {
        let tag = (0..boxes.len())
            .find(|&i| i != h && boxes[i].width() >= 10.0 && boxes[i].contains(boxes[h].center()))
            .unwrap_or_else(|| panic!("hole {h} is in no tag"));
        assert!(h < tag, "hole {h} is cut after its tag {tag}");
    }
}
