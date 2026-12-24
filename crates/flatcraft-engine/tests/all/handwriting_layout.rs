//! Handwriting as an object: the strokes of its lines placed on a page,
//! the page kept or fitted on the mat, and the strokes found again.

use crate::common;

use std::sync::Arc;

use common::{dirs, run, session};
use flatcraft_core::document::{
    CutMode, Document, GroupId, JobSettings, Object, ObjectId, Source, StrokeMode,
};
use flatcraft_core::handwriting::{Handwriting, Line};
use flatcraft_core::text::Align;
use flatcraft_core::transform::Transform;
use flatcraft_engine::handwriting::{
    Fit, LINE_PITCH, Placed, SOURCE_NAME, Seat, Strokes, estimate, kept_box, on_mat, place, set,
    size_now, strokes_of,
};
use flatcraft_engine::session::Session;
use kurbo::{PathEl, Point, Rect};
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

/// A written line of these strokes.
fn ink(paths: Vec<Vec<[f64; 2]>>) -> Strokes {
    let width = paths.iter().flatten().map(|p| p[0]).fold(0.0, f64::max);
    Strokes {
        paths: Arc::new(paths),
        width,
        hard_to_read: false,
    }
}

/// A made-up word `width` letter heights wide: a wave from a capital's top
/// to below the baseline, and a dash.
fn word(width: f64) -> Strokes {
    ink(vec![
        vec![
            [0.0, -1.0],
            [width * 0.31, 0.0],
            [width * 0.47, -0.61],
            [width * 0.9, 0.33],
        ],
        vec![[width * 0.55, -0.7], [width, -0.52]],
    ])
}

fn doc() -> Document {
    Document::new(JobSettings::single("cameo2", "cardstock-light", "a4"))
}

/// A new object in `doc` with its starting point at `at`, nothing in it.
fn add(doc: &mut Document, at: [f64; 2]) -> ObjectId {
    let source = Source::Svg {
        name: String::new(),
        bytes: Arc::from(Vec::new()),
    };
    let id = doc.add_shared("New".into(), source, Arc::default());
    doc.get_mut(id).unwrap().transform.center_mm = Point::new(at[0], at[1]);
    id
}

fn new_object(at: [f64; 2]) -> Object {
    let mut doc = doc();
    let id = add(&mut doc, at);
    doc.remove(id).unwrap()
}

/// [`set`] for the one object `o`, in a document of its own.
fn put(o: &mut Object, h: Handwriting, placed: &Placed, fit: &Fit) -> Result<(), String> {
    let mut doc = doc();
    let id = o.id;
    doc.objects.push(o.clone());
    let done = set(&mut doc, id, h, placed, fit);
    *o = doc.objects.remove(0);
    done
}

/// Places `lines` and sets them in `o`.
fn write(o: &mut Object, lines: &[Strokes], align: Align, fit: Fit) -> Placed {
    let placed = place(lines, 1.0, align, fit);
    put(o, words_for(lines, align), &placed, &fit).unwrap();
    placed
}

/// Words with as many lines as `lines`.
fn words_for(lines: &[Strokes], align: Align) -> Handwriting {
    let words: Vec<&str> = lines
        .iter()
        .map(|l| if l.paths.is_empty() { "" } else { "word" })
        .collect();
    Handwriting {
        align,
        ..hand(&words)
    }
}

/// Handwriting with its starting point at 50, 60.
fn written(lines: &[Strokes], align: Align, fit: Fit) -> Object {
    let mut o = new_object([50.0, 60.0]);
    write(&mut o, lines, align, fit);
    o
}

fn boxed(o: &Object) -> Fit {
    let (width, height) = kept_box(o);
    Fit::Box { width, height }
}

fn to_mat(o: &Object, p: Point) -> Point {
    o.transform.affine(o.local_bounds) * p
}

fn start(o: &Object) -> Point {
    let [x, y] = o.handwriting.as_ref().unwrap().baseline;
    to_mat(o, Point::new(x, y))
}

fn page_centre(o: &Object) -> Point {
    to_mat(o, o.frame.center())
}

/// The box of the paths `paths` of `o` on the mat.
fn mat_box(o: &Object, paths: std::ops::Range<usize>) -> Rect {
    let placed = o.placed_paths();
    flatcraft_core::geometry::bounds(&placed[paths]).unwrap()
}

fn svg_of(o: &Object) -> String {
    let Source::Svg { name, bytes } = &o.source else {
        panic!("no SVG");
    };
    assert_eq!(name, SOURCE_NAME);
    String::from_utf8(bytes.to_vec()).unwrap()
}

#[track_caller]
fn near(a: f64, b: f64, tol: f64) {
    assert!((a - b).abs() < tol, "{a} is not {b} (within {tol})");
}

#[track_caller]
fn same_point(a: Point, b: Point, tol: f64) {
    assert!((a - b).hypot() < tol, "{a:?} is not {b:?} (within {tol})");
}

#[track_caller]
fn same_strokes(got: &[Strokes], want: &[Strokes]) {
    assert_eq!(got.len(), want.len());
    for (g, w) in got.iter().zip(want) {
        assert_eq!(g.paths.len(), w.paths.len());
        near(g.width, w.width, 1e-5);
        assert_eq!(g.hard_to_read, w.hard_to_read);
        for (a, b) in g.paths.iter().zip(w.paths.iter()) {
            assert_eq!(a.len(), b.len());
            for (p, q) in a.iter().zip(b) {
                near(p[0], q[0], 1e-5);
                near(p[1], q[1], 1e-5);
            }
        }
    }
}

#[test]
fn a_new_one_starts_at_the_point() {
    for (align, end) in [
        (Align::Left, 0.0),
        (Align::Centre, 0.5),
        (Align::Right, 1.0),
    ] {
        let first = word(5.0);
        let o = written(&[first, word(9.0)], align, Fit::Size(8.0));
        let ink = mat_box(&o, 0..2);
        near(ink.x0 + end * ink.width(), 50.0, 1e-4);
        near(ink.width(), 40.0, 1e-4);
        // The first line goes from 1 above to 0.33 below its baseline.
        near(ink.y0, 60.0 - 8.0, 1e-4);
        near(ink.y1, 60.0 + 0.33 * 8.0, 1e-4);
        same_point(start(&o), Point::new(50.0, 60.0), 1e-4);
        // The second one stands a line pitch below.
        near(mat_box(&o, 2..4).y0, 60.0 + (LINE_PITCH - 1.0) * 8.0, 1e-4);
    }
}

#[test]
fn lines_are_aligned_to_each_other() {
    let lines = [word(5.0), word(9.0)];
    for (align, end) in [
        (Align::Left, 0.0),
        (Align::Centre, 0.5),
        (Align::Right, 1.0),
    ] {
        for fit in [
            Fit::Size(8.0),
            Fit::Box {
                width: 100.0,
                height: 90.0,
            },
        ] {
            let o = written(&lines, align, fit);
            let (a, b) = (mat_box(&o, 0..2), mat_box(&o, 2..4));
            near(a.x0 + end * a.width(), b.x0 + end * b.width(), 1e-4);
        }
    }
}

#[test]
fn the_line_spacing_moves_the_lines() {
    let lines = [word(5.0), word(5.0)];
    let placed = place(&lines, 1.5, Align::Left, Fit::Size(8.0));
    let step = placed.lines[1][0][0][1] - placed.lines[0][0][0][1];
    near(step, 1.5 * LINE_PITCH * 8.0, 1e-9);
}

#[test]
fn a_box_is_kept() {
    let mut o = written(&[word(4.0)], Align::Left, Fit::Size(8.0));
    let fit = Fit::Box {
        width: 100.0,
        height: 20.0,
    };
    for lines in [
        vec![word(4.0)],
        vec![word(12.0)],
        vec![word(4.0), word(7.0), word(5.0)],
    ] {
        for align in [Align::Left, Align::Centre, Align::Right] {
            let was = page_centre(&o);
            write(&mut o, &lines, align, fit);
            let (w, h) = kept_box(&o);
            near(w, 100.0, 1e-4);
            near(h, 20.0, 1e-4);
            same_point(page_centre(&o), was, 1e-4);
            // The ink against the page: it touches one pair of sides,
            // leaves none, and stands where Align says.
            let (ink, page) = (o.local_bounds, o.frame);
            let gaps = [
                ink.x0 - page.x0,
                page.x1 - ink.x1,
                ink.y0 - page.y0,
                page.y1 - ink.y1,
            ];
            assert!(gaps.iter().all(|g| *g > -1e-4), "{gaps:?}");
            let touches = |a: f64, b: f64| a.abs() < 1e-4 && b.abs() < 1e-4;
            assert!(
                touches(gaps[0], gaps[1]) || touches(gaps[2], gaps[3]),
                "{gaps:?}"
            );
            near(gaps[2], gaps[3], 1e-4);
            match align {
                Align::Left => near(gaps[0], 0.0, 1e-4),
                Align::Centre => near(gaps[0], gaps[1], 1e-4),
                Align::Right => near(gaps[1], 0.0, 1e-4),
            }
        }
    }
}

#[test]
fn a_new_size_keeps_the_starting_point() {
    let lines = [word(4.0), word(7.0)];
    for align in [Align::Left, Align::Centre, Align::Right] {
        let mut o = written(&lines, Align::Left, Fit::Size(8.0));
        o.transform.rotation_deg = 30.0;
        o.transform.mirror = true;
        let was = start(&o);
        write(&mut o, &lines, align, Fit::Size(12.5));
        same_point(start(&o), was, 1e-4);
        near(size_now(&o), 12.5, 1e-9);
        assert_eq!(o.handwriting.as_ref().unwrap().size_mm, 12.5);
        assert_eq!((o.transform.rotation_deg, o.transform.mirror), (30.0, true));
        for (page, ink) in [
            (o.frame.x0, o.local_bounds.x0),
            (o.frame.y0, o.local_bounds.y0),
            (o.frame.x1, o.local_bounds.x1),
            (o.frame.y1, o.local_bounds.y1),
        ] {
            near(page, ink, 1e-4);
        }
    }
}

/// Two linked copies of one handwriting, scaled by 2, each with its own
/// centre, rotation and mirror.
fn copies() -> (Document, ObjectId, ObjectId) {
    let mut doc = doc();
    let a = add(&mut doc, [50.0, 60.0]);
    let o = doc.get_mut(a).unwrap();
    write(o, &[word(4.0)], Align::Left, Fit::Size(8.0));
    o.link_group = Some(GroupId(1));
    o.transform.scale_x = 2.0;
    o.transform.scale_y = 2.0;
    let mut copy = o.clone();
    copy.transform = Transform {
        center_mm: Point::new(180.0, 140.0),
        rotation_deg: 75.0,
        mirror: true,
        ..copy.transform
    };
    copy.id = add(&mut doc, [0.0, 0.0]);
    let b = copy.id;
    *doc.get_mut(b).unwrap() = copy;
    (doc, a, b)
}

#[test]
fn each_copy_keeps_its_own_place() {
    let lines = [word(4.0), word(6.0), word(3.0)];
    // From either copy.
    for lead in [0, 1] {
        for align in [Align::Left, Align::Right] {
            let (mut doc, a, b) = copies();
            // The same drawing and name, but no copy.
            let bystander = add(&mut doc, [0.0, 0.0]);
            let alone = Object {
                id: bystander,
                link_group: None,
                ..doc.get(b).unwrap().clone()
            };
            *doc.get_mut(bystander).unwrap() = alone.clone();
            let id = [a, b][lead];
            let was = [a, b].map(|id| doc.get(id).unwrap().clone());
            let fit = boxed(&was[0]);
            let placed = place(&lines, 1.0, align, fit);
            let words = Handwriting {
                align,
                ..hand(&["Liebe Marta", "alles", "Gute"])
            };
            set(&mut doc, id, words, &placed, &fit).unwrap();
            for (id, was) in [a, b].into_iter().zip(&was) {
                let o = doc.get(id).unwrap();
                assert_eq!((&*was.name, &*o.name), ("word", "Liebe Marta"));
                same_point(page_centre(o), page_centre(was), 1e-4);
                near(kept_box(o).0, kept_box(was).0, 1e-4);
                near(kept_box(o).1, kept_box(was).1, 1e-4);
                assert_eq!(o.transform.rotation_deg, was.transform.rotation_deg);
                assert_eq!(o.transform.mirror, was.transform.mirror);
                assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
            }
            assert!(doc.get(a).unwrap().shares_with(doc.get(b).unwrap()));

            let was = [a, b].map(|id| start(doc.get(id).unwrap()));
            let fit = Fit::Size(20.0);
            let placed = place(&lines, 1.0, align, fit);
            set(&mut doc, id, words_for(&lines, align), &placed, &fit).unwrap();
            for (id, was) in [a, b].into_iter().zip(was) {
                let o = doc.get(id).unwrap();
                same_point(start(o), was, 1e-4);
                near(size_now(o), 20.0, 1e-9);
            }
            assert!(doc.get(a).unwrap().shares_with(doc.get(b).unwrap()));
            let o = doc.get(bystander).unwrap();
            assert!(o.shares_with(&alone));
            assert_eq!((&o.name, o.transform), (&alone.name, alone.transform));
        }
    }
}

#[test]
fn a_refused_write_changes_no_copy() {
    let (mut doc, a, b) = copies();
    let was = [a, b].map(|id| doc.get(id).unwrap().clone());
    let lines = [word(4.0)];
    let fit = Fit::Size(9.0);
    let placed = place(&lines, 1.0, Align::Left, fit);
    let mut h = words_for(&lines, Align::Left);
    h.neatness = f64::NAN;
    assert!(set(&mut doc, a, h, &placed, &fit).is_err());
    for (id, was) in [a, b].into_iter().zip(&was) {
        let o = doc.get(id).unwrap();
        assert!(o.shares_with(was) && o.transform == was.transform);
    }
}

#[test]
fn a_stretched_box_is_written_undistorted() {
    let square = ink(vec![vec![
        [0.0, 0.0],
        [0.0, -1.0],
        [1.0, -1.0],
        [1.0, 0.0],
        [0.0, 0.0],
    ]]);
    let mut o = written(std::slice::from_ref(&square), Align::Left, Fit::Size(8.0));
    let was = o.frame.size();
    o.transform.scale_x = 3.0;
    let fit = boxed(&o);
    write(&mut o, &[square], Align::Centre, fit);
    assert_eq!((o.transform.scale_x, o.transform.scale_y), (1.0, 1.0));
    near(o.frame.width(), 3.0 * was.width, 1e-4);
    near(o.frame.height(), was.height, 1e-4);
    let ink = mat_box(&o, 0..1);
    near(ink.width(), ink.height(), 1e-4);
    near(ink.height(), 8.0, 1e-4);
}

#[test]
fn repeated_fits_do_not_drift() {
    let mut o = written(&[word(4.0), word(7.0)], Align::Left, Fit::Size(8.0));
    o.transform.rotation_deg = 17.0;
    o.transform.scale_x = 1.3;
    let fit = boxed(&o);
    let lines = strokes_of(&o).unwrap();
    write(&mut o, &lines, Align::Left, fit);
    let first = o.clone();
    for i in 0..10 {
        let align = if i % 2 == 0 {
            Align::Centre
        } else {
            Align::Left
        };
        let fit = boxed(&o);
        let lines = strokes_of(&o).unwrap();
        write(&mut o, &lines, align, fit);
    }
    let size = |o: &Object| o.handwriting.as_ref().unwrap().size_mm;
    near(size(&o), size(&first), 1e-3);
    near(kept_box(&o).0, kept_box(&first).0, 1e-3);
    near(kept_box(&o).1, kept_box(&first).1, 1e-3);
    same_point(page_centre(&o), page_centre(&first), 1e-3);
    same_point(start(&o), start(&first), 1e-3);
}

#[test]
fn lone_signs_have_a_page() {
    let signs = [
        ("-", vec![[0.0, -0.4], [0.5, -0.4]]),
        ("1", vec![[0.0, -1.0], [0.0, 0.0]]),
        (".", vec![[0.0, 0.0]]),
        // Points that repeat are one point.
        (".", vec![[0.0, -0.02], [0.0, -0.02], [0.0, -0.02]]),
    ];
    for (sign, stroke) in signs {
        let d = dirs();
        let mut s = session(&d);
        let id = add(&mut s.doc_mut().document, [50.0, 60.0]);
        let lines = [ink(vec![stroke])];
        // As made, then fitted into its own box.
        for fitted in [false, true] {
            let o = s.doc_mut().document.get_mut(id).unwrap();
            let fit = if fitted { boxed(o) } else { Fit::Size(8.0) };
            let placed = place(&lines, 1.0, Align::Left, fit);
            put(o, hand(&[sign]), &placed, &fit).unwrap();
            let was = o.clone();
            assert_eq!(was.geometry.len(), 1, "{sign}");
            assert!(was.frame.width() >= 1.0 - 1e-6, "{sign} {:?}", was.frame);
            assert!(was.frame.height() >= 1.0 - 1e-6, "{sign} {:?}", was.frame);
            if !fitted {
                same_point(was.frame.center(), was.local_bounds.center(), 1e-4);
            }
            let path = d.out.path().join("sign.flatcraft");
            run(&mut s, "project.save", json!({ "path": path }));
            run(&mut s, "project.open", json!({ "path": path }));
            let o = obj(&s, id.0);
            assert_eq!(o.geometry, was.geometry, "{sign}");
            assert_eq!(o.frame, was.frame, "{sign}");
            assert_eq!(o.transform, was.transform, "{sign}");
            assert_eq!(strokes_of(o).unwrap()[0].paths.len(), 1, "{sign}");
        }
    }
}

#[test]
fn a_point_becomes_a_short_line() {
    let placed = place(
        // Points that repeat are one point.
        &[ink(vec![vec![[0.0, 0.0]], vec![[2.0, 0.0]; 3]])],
        1.0,
        Align::Left,
        Fit::Size(8.0),
    );
    for stroke in &placed.lines[0] {
        assert_eq!(stroke.len(), 2);
        near(stroke[1][0] - stroke[0][0], 0.05 * 8.0, 1e-9);
        near(stroke[1][1], stroke[0][1], 1e-9);
    }
    // It lies on the page.
    near(placed.page.x1, placed.lines[0][1][1][0], 1e-9);
}

#[test]
fn strokes_come_back() {
    let mut last = word(3.0);
    last.hard_to_read = true;
    let lines = [word(5.0), Strokes::default(), last];
    for align in [Align::Left, Align::Centre, Align::Right] {
        let mut h = words_for(&lines, align);
        h.lines[2].hard_to_read = true;
        h.line_spacing = 1.4;
        let fit = Fit::Size(8.0);
        let placed = place(&lines, 1.4, align, fit);
        let mut o = new_object([50.0, 60.0]);
        put(&mut o, h, &placed, &fit).unwrap();
        same_strokes(&strokes_of(&o).unwrap(), &lines);
        // A turn or a resize of the object changes nothing in it.
        o.transform.scale_x = 3.0;
        o.transform.rotation_deg = 40.0;
        same_strokes(&strokes_of(&o).unwrap(), &lines);
    }
}

#[test]
fn counts_that_do_not_match_give_no_strokes() {
    let o = written(&[word(5.0), word(3.0)], Align::Left, Fit::Size(8.0));
    assert!(strokes_of(&o).is_some());
    for counts in [
        [2, 1],
        [2, 3],
        [0, 0],
        [usize::MAX, 1],
        [usize::MAX, 5],
        [5, usize::MAX],
    ] {
        let mut o = o.clone();
        let lines = &mut o.handwriting.as_mut().unwrap().lines;
        lines[0].strokes = counts[0];
        lines[1].strokes = counts[1];
        assert!(strokes_of(&o).is_none(), "{counts:?}");
    }
    let mut plain = o;
    plain.handwriting = None;
    assert!(strokes_of(&plain).is_none());
}

#[test]
fn a_ring_stays_one_open_path() {
    let ring = vec![[0.0, 0.0], [0.4, -1.0], [0.8, 0.0], [0.0, 0.0]];
    let lines = [ink(vec![ring, vec![[1.0, 0.0], [1.5, -1.0]]])];
    let o = written(&lines, Align::Left, Fit::Size(8.0));
    let svg = svg_of(&o);
    assert_eq!(svg.matches("<path").count(), 2);
    assert!(!svg.contains(['Z', 'z']), "{svg}");
    assert_eq!(o.geometry.len(), 2);
    for p in o.geometry.iter() {
        assert!(!p.path.elements().contains(&PathEl::ClosePath));
    }
    assert_eq!(o.handwriting.as_ref().unwrap().lines[0].strokes, 2);
    same_strokes(&strokes_of(&o).unwrap(), &lines);
}

#[test]
fn size_now_follows_a_resize() {
    let d = dirs();
    let mut s = session(&d);
    let id = add(&mut s.doc_mut().document, [50.0, 60.0]);
    let o = s.doc_mut().document.get_mut(id).unwrap();
    write(o, &[word(4.0)], Align::Left, Fit::Size(8.0));
    let (w, h) = kept_box(o);
    run(
        &mut s,
        "object.scale",
        json!({ "ids": [id.0], "width_mm": 2.0 * w, "height_mm": 1.5 * h, "keep_aspect": false }),
    );
    let o = obj(&s, id.0);
    assert_eq!(size_now(o), 12.0);
    near(kept_box(o).0, 2.0 * w, 1e-6);
    near(kept_box(o).1, 1.5 * h, 1e-6);
    // Rounded to 0.1 mm, and never nothing.
    let mut o = o.clone();
    o.transform.scale_y = 1.26;
    assert_eq!(size_now(&o), 10.1);
    o.transform.scale_y = 0.0001;
    assert_eq!(size_now(&o), 0.1);
}

#[test]
fn it_is_drawn_once_along_its_strokes() {
    let mut o = new_object([50.0, 60.0]);
    o.cut.auto_threshold_mm = Some(2.0);
    o.cut.overcut_mm = Some(0.7);
    write(&mut o, &[word(4.0)], Align::Left, Fit::Size(8.0));
    assert_eq!(o.cut.mode, CutMode::AllLines);
    assert_eq!(o.cut.strokes, StrokeMode::CentreLine);
    assert_eq!(o.cut.auto_threshold_mm, None);
    assert_eq!(o.cut.overcut_mm, Some(0.7), "the overcut is the person's");
}

#[test]
fn the_name_follows_the_words() {
    let lines = [word(4.0)];
    let fit = Fit::Size(8.0);
    let placed = place(&lines, 1.0, Align::Left, fit);
    let mut o = new_object([50.0, 60.0]);
    put(&mut o, hand(&["Liebe Marta"]), &placed, &fit).unwrap();
    assert_eq!(o.name, "Liebe Marta");
    put(&mut o, hand(&["Liebe Nuria"]), &placed, &fit).unwrap();
    assert_eq!(o.name, "Liebe Nuria");
    o.name = "Card".into();
    put(&mut o, hand(&["Liebe Marta"]), &placed, &fit).unwrap();
    assert_eq!(o.name, "Card");
}

#[test]
fn the_name_is_the_first_line_with_words() {
    let lines = [Strokes::default(), word(4.0)];
    let fit = Fit::Size(8.0);
    let placed = place(&lines, 1.0, Align::Left, fit);
    let mut o = new_object([50.0, 60.0]);
    put(&mut o, hand(&[" ", "Liebe Marta"]), &placed, &fit).unwrap();
    assert_eq!(o.name, "Liebe Marta");
    // It is still the name its words gave it, so it follows new ones.
    put(&mut o, hand(&["", "Liebe Nuria"]), &placed, &fit).unwrap();
    assert_eq!(o.name, "Liebe Nuria");
}

/// Two lines at 8 mm and spacing 1.0 as a project holds them: baselines at
/// 8 and 24 mm of the page. Never change these numbers, cards are saved
/// with them.
const SAVED: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="4mm" height="24mm" viewBox="0 0 4 24" fill="none" stroke="#000000"><path d="M0 0L4 8"/><path d="M0 16L4 24"/></svg>"##;

#[test]
fn a_saved_card_keeps_its_line_distance() {
    let line = ink(vec![vec![[0.0, -1.0], [0.5, 0.0]]]);
    let lines = [line.clone(), line];
    let d = dirs();
    let mut s = session(&d);
    let id = common::import_svg(&mut s, "handwriting.svg", SAVED);
    let mut h = hand(&["l", "l"]);
    h.baseline = [0.0, 8.0];
    h.lines[0].strokes = 1;
    h.lines[1].strokes = 1;
    let mut o = obj(&s, id).clone();
    o.handwriting = Some(h);
    same_strokes(&strokes_of(&o).unwrap(), &lines);
    // Written today it gets the same distance.
    let placed = place(&lines, 1.0, Align::Left, Fit::Size(8.0));
    assert_eq!(placed.lines[0], [[[0.0, 0.0], [4.0, 8.0]]]);
    assert_eq!(placed.lines[1], [[[0.0, 16.0], [4.0, 24.0]]]);
    assert_eq!(placed.baseline, [0.0, 8.0]);
}

#[test]
fn broken_values_are_refused_before_anything_changes() {
    let lines = [word(4.0)];
    let was = written(&lines, Align::Left, Fit::Size(8.0));
    let fit = Fit::Size(9.0);
    let placed = place(&lines, 1.0, Align::Left, fit);
    let refused = |h: Handwriting, placed: &Placed, why: &str| {
        let mut o = was.clone();
        let got = put(&mut o, h, placed, &fit).unwrap_err();
        assert!(got.contains(why), "{got}");
        assert!(o.shares_with(&was));
        assert_eq!((&o.name, o.transform), (&was.name, was.transform));
    };
    let mut h = hand(&["word"]);
    h.neatness = f64::NAN;
    refused(h, &placed, "has a value that is not a number.");
    refused(hand(&[" "]), &placed, "has no words.");
    // A size that is no number comes with the placed lines.
    let broken = place(&lines, 1.0, Align::Left, Fit::Size(f64::NAN));
    refused(
        hand(&["word"]),
        &broken,
        "has a value that is not a number.",
    );
    // Two lines of words, one line of strokes.
    refused(hand(&["word", "more"]), &placed, "lines");
    // A stroke with a point that is no number.
    let mut bad = placed.clone();
    bad.lines[0][1][1][0] = f64::NAN;
    refused(hand(&["word"]), &bad, "read back");
    // A stroke without points is no path when it is read back.
    let mut bad = placed.clone();
    bad.lines[0].push(Vec::new());
    refused(hand(&["word"]), &bad, "read back");
}

#[test]
fn the_preview_sits_where_the_object_will() {
    let lines = [word(4.0), word(6.0)];
    // A page wider than its ink.
    let fit = Fit::Box {
        width: 100.0,
        height: 30.0,
    };
    let mut o = written(&lines, Align::Left, fit);
    o.transform.rotation_deg = 200.0;
    o.transform.mirror = true;
    o.transform.scale_x = 1.7;
    for fit in [boxed(&o), Fit::Size(5.0)] {
        let mut o = o.clone();
        let placed = place(&lines, 1.0, Align::Right, fit);
        let seat = Seat {
            transform: o.transform,
            local_bounds: o.local_bounds,
            frame: o.frame,
            baseline: Some(o.handwriting.as_ref().unwrap().baseline),
            at: None,
        };
        let shown = on_mat(seat, &placed, &fit);
        put(&mut o, words_for(&lines, Align::Right), &placed, &fit).unwrap();
        same_point(shown.center_mm, o.transform.center_mm, 1e-4);
        assert_eq!(shown.rotation_deg, 200.0);
        assert!(shown.mirror);
    }
}

#[test]
fn an_estimated_line_takes_its_room() {
    let guess = estimate("  Grüße  ");
    assert!(guess.paths.is_empty());
    near(guess.width, 5.0 * 0.7, 1e-9);
    assert_eq!(estimate("").width, 0.0);
    // Beside a written line it counts for the size.
    let fit = Fit::Box {
        width: 70.0,
        height: 500.0,
    };
    let placed = place(&[word(2.0), estimate("ten letters")], 1.0, Align::Left, fit);
    near(placed.size_mm, 70.0 / (11.0 * 0.7), 1e-9);
    assert!(placed.lines[1].is_empty());
    // It is as high as a capital: from 1 above the first baseline to 0.33
    // below the second.
    let low = Fit::Box {
        width: 500.0,
        height: 20.0,
    };
    let placed = place(&[estimate("ten letters"), word(2.0)], 1.0, Align::Left, low);
    near(placed.size_mm, 20.0 / 3.33, 1e-9);
    // Alone it has a page too.
    let placed = place(&[estimate("ten letters")], 1.0, Align::Left, fit);
    near(placed.size_mm, 70.0 / (11.0 * 0.7), 1e-9);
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
