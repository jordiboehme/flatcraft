//! Window star.

use std::f64::consts::PI;

use super::*;

/// An eight-point star with three rings of inner shapes.
pub fn window_star(s: &Session) {
    let (cx, cy) = (150.0, 150.0);
    let outer: Vec<(f64, f64)> = (0..16)
        .map(|i| {
            let a = PI / 8.0 * i as f64;
            polar(cx, cy, if i % 2 == 0 { 125.0 } else { 85.0 }, a)
        })
        .collect();
    let mut body = poly(&outer);
    for k in 0..8 {
        let a = PI / 4.0 * k as f64;
        body.push_str(&diamond(cx, cy, a, 52.0, 106.0, 16.0));
        body.push_str(&diamond(cx, cy, a + PI / 8.0, 48.0, 74.0, 11.0));
        let (x, y) = polar(cx, cy, 33.0, a + PI / 8.0);
        body.push_str(&circle(x, y, 5.0));
    }
    body.push_str(&circle(cx, cy, 14.0));
    import(s, "Window star", &body);
}

#[test]
fn the_window_star_cuts_its_inner_shapes_first() {
    let sample = SAMPLES.iter().find(|x| x.id == "window-star").unwrap();
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    let mut st = s.lock().unwrap();
    flatcraft_engine::commands::project::open_bytes(&mut st, sample.bytes, "star").unwrap();
    let job = flatcraft_engine::job::build(&st).unwrap();
    let paths = &job.plan.toolpaths;
    assert_eq!(paths.len(), 8 * 3 + 2, "25 inner shapes and the star");
    // The star is the one path that reaches 125 mm from the middle.
    let reach = |i: usize| {
        paths[i]
            .points
            .iter()
            .map(|p| ((p.x - 150.0).powi(2) + (p.y - 150.0).powi(2)).sqrt())
            .fold(0.0, f64::max)
    };
    let star = (0..paths.len())
        .max_by(|&a, &b| reach(a).total_cmp(&reach(b)))
        .unwrap();
    assert_eq!(star, paths.len() - 1, "the outline is cut last");
}
