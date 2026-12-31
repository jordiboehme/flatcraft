//! DXF drawings, each written here as short text: `code value` pairs with
//! a comma between them.

use std::f64::consts::PI;

use flatcraft_core::geometry::CutPath;
use flatcraft_import::dxf::{self, Drawing, LeftOut};
use flatcraft_import::fonts::plex_fonts;
use flatcraft_import::svg::{FileDash, import_svg};
use flatcraft_import::{ImportError, ImportWarning};
use kurbo::{BezPath, ParamCurve, PathEl, Point, Rect, Shape, Vec2};

const MM: &str = "9 $INSUNITS, 70 4";
const INCH: f64 = 25.4;

/// The lines of a DXF for `code value` pairs with a comma between them.
fn pairs(short: &str) -> String {
    short
        .split(',')
        .map(str::trim)
        .filter(|p| !p.is_empty())
        .map(|p| {
            let (code, value) = p.split_once(' ').unwrap_or((p, ""));
            format!("{code}\n{value}\n")
        })
        .collect()
}

fn section(name: &str, body: &str) -> String {
    pairs(&format!("0 SECTION, 2 {name}, {body}, 0 ENDSEC"))
}

/// A whole file with its header, layers, blocks and entities.
fn file(header: &str, layers: &str, blocks: &str, entities: &str) -> String {
    [
        section("HEADER", header),
        section(
            "TABLES",
            &format!("0 TABLE, 2 LAYER, 70 1, {layers}, 0 ENDTAB"),
        ),
        section("BLOCKS", blocks),
        section("ENTITIES", entities),
        pairs("0 EOF"),
    ]
    .concat()
}

fn read(text: &str) -> Drawing {
    dxf::read(text.as_bytes()).unwrap_or_else(|e| panic!("{e}\n{text}"))
}

/// A drawing in mm with only entities.
fn drawing(entities: &str) -> Drawing {
    read(&file(MM, "", "", entities))
}

/// What lands on the mat, one unit being `mm`.
fn cut_paths(d: &Drawing, mm: f64) -> Vec<CutPath> {
    let svg = d.svg(mm).unwrap();
    import_svg(svg.as_bytes(), plex_fonts())
        .unwrap_or_else(|e| panic!("{e}\n{svg}"))
        .paths
}

fn mat(entities: &str) -> Vec<BezPath> {
    on_mat(&drawing(entities))
}

fn on_mat(d: &Drawing) -> Vec<BezPath> {
    cut_paths(d, 1.0).into_iter().map(|p| p.path).collect()
}

fn near(a: Point, b: Point) -> bool {
    (a - b).hypot() < 0.01
}

fn points(path: &BezPath) -> Vec<Point> {
    let mut out = Vec::new();
    for seg in path.segments() {
        out.extend((0..=16).map(|i| seg.eval(f64::from(i) / 16.0)));
    }
    out
}

fn ends(path: &BezPath) -> [Point; 2] {
    let p = points(path);
    [p[0], p[p.len() - 1]]
}

#[track_caller]
fn assert_ends(path: &BezPath, a: (f64, f64), b: (f64, f64)) {
    let [from, to] = ends(path);
    let (a, b) = (Point::from(a), Point::from(b));
    assert!(
        near(from, a) && near(to, b),
        "{from:?} {to:?}, not {a:?} {b:?}"
    );
}

#[track_caller]
fn assert_corners(path: &BezPath, corners: &[(f64, f64)]) {
    let got: Vec<Point> = path
        .elements()
        .iter()
        .filter_map(|e| e.end_point())
        .collect();
    assert_eq!(got.len(), corners.len(), "{got:?}");
    for (g, c) in got.iter().zip(corners) {
        assert!(near(*g, Point::from(*c)), "{got:?}, not {corners:?}");
    }
}

#[track_caller]
fn assert_circle(path: &BezPath, centre: (f64, f64), radius: f64) {
    for p in points(path) {
        let r = (p - Point::from(centre)).hypot();
        assert!((r - radius).abs() < 0.01, "{p:?} is {r} away");
    }
}

#[track_caller]
fn assert_box(path: &BezPath, x0: f64, y0: f64, x1: f64, y1: f64) {
    let b = path.bounding_box();
    let want = Rect::new(x0, y0, x1, y1);
    assert!(
        near(b.origin(), want.origin())
            && near(Point::new(b.x1, b.y1), Point::new(want.x1, want.y1)),
        "{b:?}, not {want:?}"
    );
}

fn is_closed(path: &BezPath) -> bool {
    matches!(path.elements().last(), Some(PathEl::ClosePath))
}

fn error(text: &str) -> String {
    match dxf::read(text.as_bytes()) {
        Ok(d) => panic!("it was read: {d:?}"),
        Err(e) => e.to_string(),
    }
}

/// A frame of 100 x 100 mm, so that other parts keep their place: a point
/// (x, y) of the drawing lands on (x, 100 - y).
const FRAME: &str = "0 LINE, 8 0, 10 0, 20 0, 11 100, 21 100";

#[test]
fn line_arc_circle_ellipse() {
    let paths = mat(&format!(
        "{FRAME},
         0 LINE, 8 0, 10 10, 20 20, 30 5, 11 40, 21 20, 31 9,
         0 CIRCLE, 8 0, 10 50, 20 50, 40 40,
         0 ARC, 8 0, 10 50, 20 50, 40 30, 50 30, 51 90,
         0 ARC, 8 0, 10 50, 20 50, 40 30, 50 300, 51 60,
         0 ELLIPSE, 8 0, 10 50, 20 50, 11 30, 21 0, 40 0.5, 41 0, 42 6.283185307,
         0 ELLIPSE, 8 0, 10 50, 20 50, 11 0, 21 40, 40 0.25, 41 0, 42 1.570796327"
    ));
    assert_eq!(paths.len(), 7);
    // A level line has no height and still comes in.
    assert_ends(&paths[1], (10.0, 80.0), (40.0, 80.0));

    assert_circle(&paths[2], (50.0, 50.0), 40.0);
    assert_box(&paths[2], 10.0, 10.0, 90.0, 90.0);
    assert!(is_closed(&paths[2]));

    let c30 = 30.0 * (PI / 6.0).cos();
    assert_circle(&paths[3], (50.0, 50.0), 30.0);
    assert_ends(&paths[3], (50.0 + c30, 35.0), (50.0, 20.0));
    assert!(!is_closed(&paths[3]));
    // Over 0 degrees: the short way round on the right.
    assert_circle(&paths[4], (50.0, 50.0), 30.0);
    assert_ends(&paths[4], (65.0, 50.0 + c30), (65.0, 50.0 - c30));
    assert_box(&paths[4], 65.0, 50.0 - c30, 80.0, 50.0 + c30);

    assert_box(&paths[5], 20.0, 35.0, 80.0, 65.0);
    assert!(is_closed(&paths[5]));
    for p in points(&paths[5]) {
        let on = ((p.x - 50.0) / 30.0).hypot((p.y - 50.0) / 15.0);
        assert!((on - 1.0).abs() < 0.0005, "{p:?}");
    }
    // The long axis points up, so a quarter turn ends on the left.
    assert_ends(&paths[6], (50.0, 10.0), (40.0, 50.0));
}

/// Large, small and very flat curves are as exact as the others.
#[test]
fn curves_of_every_size_are_exact() {
    for r in [0.02, 0.3, 7.5, 900.0, 20_000.0] {
        let p = &mat(&format!("0 CIRCLE, 8 0, 10 {r}, 20 7, 40 {r}"))[0];
        assert_box(p, 0.0, 0.0, 2.0 * r, 2.0 * r);
        assert_circle(p, (r, r), r);
    }
    // 500 m of radius, but only 100 mm of it.
    let bulge = (0.0001f64 / 4.0).tan();
    let flat = &mat(&format!(
        "0 LWPOLYLINE, 8 0, 90 2, 70 0, 10 0, 20 0, 42 {bulge}, 10 100, 20 0"
    ))[0];
    assert_ends(flat, (0.0, 0.0), (100.0, 0.0));
    // So flat on so long a side that its radius is too large to be exact.
    for (side, bulge) in [
        (4_000, "1.1e-8"),
        (20_000, "5e-8"),
        (50_000, "1e-8"),
        (50_000, "-1e-7"),
    ] {
        let line =
            format!("0 LWPOLYLINE, 8 0, 90 2, 70 0, 10 0, 20 0, 42 {bulge}, 10 {side}, 20 0");
        for header in ["", MM] {
            let paths = on_mat(&read(&file(header, "", "", &line)));
            assert_ends(&paths[0], (0.0, 0.0), (f64::from(side), 0.0));
        }
    }
    // A side that is not flat stays refused.
    let line = "0 LWPOLYLINE, 8 0, 90 2, 70 0, 10 0, 20 0, 42 1e-6, 10 1e7, 20 0";
    assert!(error(&file("", "", "", line)).contains("too large"));
    // A thin ellipse, turned.
    let thin = &mat("0 ELLIPSE, 8 0, 10 0, 20 0, 11 80, 21 60, 40 0.0005")[0];
    assert_box(thin, 0.0, 0.0, 160.0, 120.0);
}

#[test]
fn polylines_with_bulges() {
    // A slot: two straight sides, two half turns.
    let light = "0 LWPOLYLINE, 8 0, 90 4, 70 1, 43 0, 10 20, 20 10, 10 60, 20 10, 42 1,
                 10 60, 20 30, 10 20, 20 30, 42 1";
    let old = "0 POLYLINE, 8 0, 66 1, 70 1, 10 0, 20 0, 30 0,
               0 VERTEX, 8 0, 10 20, 20 10, 0 VERTEX, 8 0, 10 60, 20 10, 42 1,
               0 VERTEX, 8 0, 10 60, 20 30, 0 VERTEX, 8 0, 10 20, 20 30, 42 1,
               0 SEQEND, 8 0";
    for kind in [light, old] {
        let slot = &mat(&format!("{FRAME}, {kind}"))[1];
        assert!(is_closed(slot));
        assert_box(slot, 10.0, 70.0, 70.0, 90.0);
        let area = slot.area().abs();
        assert!((area - (40.0 * 20.0 + PI * 100.0)).abs() < 0.2, "{area}");

        let open = &mat(&format!("{FRAME}, {}", kind.replace("70 1", "70 0")))[1];
        assert!(!is_closed(open));
        assert_ends(open, (20.0, 90.0), (20.0, 70.0));
        assert_box(open, 20.0, 70.0, 70.0, 90.0);
    }
    // To the other side, a quarter turn.
    let quarter = (PI / 8.0).tan();
    let p = &mat(&format!(
        "{FRAME}, 0 LWPOLYLINE, 8 0, 90 2, 70 0, 10 50, 20 50, 42 -{quarter}, 10 60, 20 60"
    ))[1];
    assert_circle(p, (60.0, 50.0), 10.0);

    // 3D polylines are seen from above; helper points of a smoothed one
    // are not drawn.
    let p = &mat(&format!(
        "{FRAME}, 0 POLYLINE, 8 0, 70 8, 0 VERTEX, 10 1, 20 2, 30 3, 70 32,
         0 VERTEX, 10 4, 20 5, 30 6, 70 32, 0 SEQEND"
    ))[1];
    assert_corners(p, &[(1.0, 98.0), (4.0, 95.0)]);
    let p = &mat(&format!(
        "{FRAME}, 0 POLYLINE, 8 0, 70 4, 0 VERTEX, 10 1, 20 2, 70 16,
         0 VERTEX, 10 4, 20 5, 70 8, 0 VERTEX, 10 9, 20 5, 70 8, 0 SEQEND"
    ))[1];
    assert_corners(p, &[(4.0, 95.0), (9.0, 95.0)]);
}

#[test]
fn splines() {
    // One arch of degree 2 and 3, exactly as a Bezier.
    let two = &mat(&format!(
        "{FRAME}, 0 SPLINE, 8 0, 70 8, 71 2, 72 6, 73 3, 74 0,
         40 0, 40 0, 40 0, 40 1, 40 1, 40 1, 10 0, 20 0, 10 50, 20 80, 10 100, 20 0"
    ))[1];
    assert!(
        matches!(two.elements(), [PathEl::MoveTo(a), PathEl::QuadTo(b, c)]
            if near(*a, Point::new(0.0, 100.0)) && near(*b, Point::new(50.0, 20.0))
            && near(*c, Point::new(100.0, 100.0))),
        "{two:?}"
    );
    let three = &mat(&format!(
        "{FRAME}, 0 SPLINE, 8 0, 70 8, 71 3, 72 9, 73 5, 74 0,
         40 0, 40 0, 40 0, 40 0, 40 5, 40 10, 40 10, 40 10, 40 10,
         10 0, 20 0, 10 0, 20 40, 10 50, 20 40, 10 100, 20 40, 10 100, 20 0"
    ))[1];
    // The middle, worked out by hand: (0,40) and (50,40) meet halfway at
    // (25,40), (50,40) and (100,40) at (75,40), and these at (50,40).
    assert!(
        matches!(three.elements(), [PathEl::MoveTo(_), PathEl::CurveTo(a, b, m), PathEl::CurveTo(c, _, _)]
            if near(*a, Point::new(0.0, 60.0)) && near(*b, Point::new(25.0, 60.0))
            && near(*m, Point::new(50.0, 60.0)) && near(*c, Point::new(75.0, 60.0))),
        "{three:?}"
    );

    // Weights: a whole circle of degree 2, closed.
    let w = 0.5f64.sqrt();
    let corners = [
        (90, 50),
        (90, 90),
        (50, 90),
        (10, 90),
        (10, 50),
        (10, 10),
        (50, 10),
        (90, 10),
        (90, 50),
    ];
    let mut s = String::from("0 SPLINE, 8 0, 70 13, 71 2, 72 12, 73 9");
    for k in [0, 0, 0, 1, 1, 2, 2, 3, 3, 4, 4, 4] {
        s += &format!(", 40 {k}");
    }
    for i in 0..9 {
        s += &format!(", 41 {}", if i % 2 == 0 { 1.0 } else { w });
    }
    for (x, y) in corners {
        s += &format!(", 10 {x}, 20 {y}, 30 0");
    }
    let circle = &mat(&format!("{FRAME}, {s}"))[1];
    assert_circle(circle, (50.0, 50.0), 40.0);
    assert_box(circle, 10.0, 10.0, 90.0, 90.0);
    assert!(is_closed(circle));

    // Closed without knots piled up at the ends: it starts where the knots
    // allow it, not on the first point.
    let mut s = String::from("0 SPLINE, 8 0, 70 11, 71 3, 72 11, 73 7");
    for k in 0..11 {
        s += &format!(", 40 {k}");
    }
    for (x, y) in [
        (20, 20),
        (80, 20),
        (80, 80),
        (20, 80),
        (20, 20),
        (80, 20),
        (80, 80),
    ] {
        s += &format!(", 10 {x}, 20 {y}");
    }
    let round = &mat(&format!("{FRAME}, {s}"))[1];
    assert!(is_closed(round));
    // (20,20), (80,20), (80,80) weigh 1, 4 and 1 of 6.
    assert_ends(round, (70.0, 70.0), (70.0, 70.0));

    // Degree 5 is not exact as Beziers of degree 3, but near enough:
    // y goes up as the fifth power of x.
    let mut s = String::from("0 SPLINE, 8 0, 71 5, 72 12, 73 6");
    for k in [0, 0, 0, 0, 0, 0, 1, 1, 1, 1, 1, 1] {
        s += &format!(", 40 {k}");
    }
    for i in 0..6 {
        s += &format!(", 10 {}, 20 {}", i * 20, if i == 5 { 100 } else { 0 });
    }
    for p in points(&mat(&format!("{FRAME}, {s}"))[1]) {
        let y = 100.0 - 100.0 * (p.x / 100.0).powi(5);
        // 5 is the steepest it gets.
        assert!((p.y - y).abs() < 0.03, "{p:?} {y}");
    }
}

/// An own L-shaped block: from (1,1) to (3,1) and up to (3,2), base (1,1).
const ELL: &str = "0 BLOCK, 8 0, 2 Ell, 70 0, 10 1, 20 1, 3 Ell,
    0 LWPOLYLINE, 8 0, 90 3, 70 0, 10 1, 20 1, 10 3, 20 1, 10 3, 20 2, 0 ENDBLK, 8 0";

fn placed(blocks: &str, entities: &str) -> Vec<BezPath> {
    let d = read(&file(MM, "", blocks, &format!("{FRAME}, {entities}")));
    on_mat(&d).split_off(1)
}

#[test]
fn blocks_are_placed() {
    // Names match whatever their case.
    let p = placed(ELL, "0 INSERT, 8 0, 2 ELL, 10 50, 20 50");
    assert_corners(&p[0], &[(50.0, 50.0), (52.0, 50.0), (52.0, 49.0)]);
    // Uneven, then turned to the left.
    let p = placed(
        ELL,
        "0 INSERT, 8 0, 2 Ell, 10 50, 20 50, 41 10, 42 5, 50 90",
    );
    assert_corners(&p[0], &[(50.0, 50.0), (50.0, 30.0), (45.0, 30.0)]);
    // Mirrored.
    let p = placed(ELL, "0 INSERT, 8 0, 2 Ell, 10 50, 20 50, 41 -10, 42 10");
    assert_corners(&p[0], &[(50.0, 50.0), (30.0, 50.0), (30.0, 40.0)]);

    // Two columns 10 apart, three rows 20 apart, turned as a whole; the
    // scale does not change the distances.
    let p = placed(
        ELL,
        "0 INSERT, 8 0, 2 Ell, 10 50, 20 10, 41 2, 42 2, 50 90, 70 2, 71 3, 44 10, 45 20",
    );
    let starts: Vec<Point> = p.iter().map(|p| ends(p)[0]).collect();
    let want = [(50, 90), (50, 80), (30, 90), (30, 80), (10, 90), (10, 80)];
    assert_eq!(starts.len(), want.len());
    for ((x, y), start) in want.into_iter().zip(starts) {
        assert!(near(start, Point::new(x.into(), y.into())), "{start:?}");
    }

    // A block in a block, each with its own place, turn and size.
    let nested = format!(
        "{ELL}, 0 BLOCK, 8 0, 2 Outer, 10 0, 20 0,
         0 INSERT, 8 0, 2 Ell, 10 10, 20 0, 50 90, 0 ENDBLK"
    );
    let p = placed(&nested, "0 INSERT, 8 0, 2 Outer, 10 20, 20 20, 41 2, 42 3");
    assert_corners(&p[0], &[(40.0, 80.0), (40.0, 74.0), (38.0, 74.0)]);

    // A circle in a block that is scaled unevenly becomes an ellipse, also
    // when an outer block turns and scales it again.
    let round = "0 BLOCK, 2 Dot, 10 0, 20 0, 0 CIRCLE, 8 0, 10 0, 20 0, 40 1, 0 ENDBLK,
         0 BLOCK, 2 Turned, 10 0, 20 0, 0 INSERT, 8 0, 2 Dot, 10 0, 20 0, 41 20, 42 5, 50 45,
         0 ENDBLK";
    let p = placed(round, "0 INSERT, 8 0, 2 Dot, 10 50, 20 50, 41 20, 42 5");
    assert_box(&p[0], 30.0, 45.0, 70.0, 55.0);
    let p = placed(round, "0 INSERT, 8 0, 2 Turned, 10 50, 20 50, 41 2, 42 1");
    let half = ((20.0f64.powi(2) + 5.0f64.powi(2)) / 2.0).sqrt();
    assert_box(
        &p[0],
        50.0 - 2.0 * half,
        50.0 - half,
        50.0 + 2.0 * half,
        50.0 + half,
    );
    for p in points(&p[0]) {
        // Back into the circle.
        let v = Vec2::new((p.x - 50.0) / 2.0, 50.0 - p.y);
        let (s, c) = (PI / 4.0).sin_cos();
        let on = ((v.x * c + v.y * s) / 20.0).hypot((v.y * c - v.x * s) / 5.0);
        assert!((on - 1.0).abs() < 0.002, "{p:?} {on}");
    }

    // Arcs in a block that is mirrored, scaled unevenly and turned, in a
    // frame of 200 mm. All values are worked out by hand.
    let in_block = |shape: &str, base: &str, insert: &str| {
        let block = format!("0 BLOCK, 8 0, 2 A, {base}, {shape}, 0 ENDBLK");
        let entities = format!(
            "0 LINE, 8 0, 10 0, 20 0, 11 200, 21 200,
             0 INSERT, 8 0, 2 A, 10 100, 20 100, 41 -2, 42 3, {insert}"
        );
        on_mat(&read(&file(MM, "", &block, &entities))).remove(1)
    };
    let arc = "0 ARC, 8 0, 10 0, 20 0, 40 10, 50 0, 51 90";
    let bulge = format!(
        "0 LWPOLYLINE, 8 0, 90 2, 70 0, 10 10, 20 0, 42 {}, 10 0, 20 10",
        (PI / 8.0).tan()
    );
    for shape in [arc, bulge.as_str()] {
        let p = in_block(shape, "10 0, 20 0", "50 90");
        assert_ends(&p, (100.0, 120.0), (70.0, 100.0));
        // Its middle, and nothing beyond the ends.
        let middle = Point::new(78.787, 114.142);
        assert!(points(&p).iter().any(|p| (*p - middle).hypot() < 1.0));
        assert_box(&p, 70.0, 100.0, 100.0, 120.0);
        for p in points(&p) {
            let on = ((p.x - 100.0) / 30.0).hypot((p.y - 100.0) / 20.0);
            assert!((on - 1.0).abs() < 0.0005, "{p:?}");
        }
    }
    let p = in_block(
        "0 ELLIPSE, 8 0, 10 5, 20 5, 11 10, 21 0, 40 0.5, 41 0.5, 42 1.5",
        "10 1, 20 2",
        "50 30",
    );
    assert_ends(&p, (69.776, 98.754), (79.865, 83.955));

    // A block that is not in the file cannot be drawn, so it is named.
    let d = read(&file(MM, "", ELL, "0 INSERT, 8 0, 2 Gone, 10 0, 20 0"));
    assert_eq!(d.left_out, [(LeftOut::Other, 1)]);
}

#[test]
fn a_block_in_itself_is_refused() {
    let block =
        |name: &str, holds: &str| format!("0 BLOCK, 2 {name}, 10 0, 20 0, {holds}, 0 ENDBLK");
    let insert = |name: &str| format!("0 INSERT, 8 0, 2 {name}, 10 1, 20 1, 70 50, 71 50");
    let direct = block("A", &insert("A"));
    let round = [
        block("A", &format!("{}, {}", insert("B"), insert("B"))),
        block("B", &format!("{}, {}", insert("C"), insert("C"))),
        block("C", &insert("a")),
    ]
    .join(",");
    for blocks in [direct, round] {
        let e = error(&file(MM, "", &blocks, &insert("A")));
        assert_eq!(
            e,
            "The file could not be parsed: the block \"A\" is placed inside itself."
        );
    }
}

#[test]
fn y_goes_up_in_a_dxf() {
    // An arrow to the upper right: on the mat, y goes down and the drawing
    // starts at 0,0.
    let d = drawing("0 LINE, 8 0, 10 -20, 20 100, 11 30, 21 130");
    assert_eq!(d.size, [50.0, 30.0]);
    assert_corners(&on_mat(&d)[0], &[(0.0, 30.0), (50.0, 0.0)]);
    // Turning left stays turning left: an F is not mirrored.
    let p = &mat("0 LWPOLYLINE, 8 0, 90 3, 70 0, 10 0, 20 0, 10 0, 20 50, 10 30, 20 50")[0];
    assert_corners(p, &[(0.0, 50.0), (0.0, 0.0), (30.0, 0.0)]);
}

#[test]
fn mirrored_extrusion() {
    let down = "210 0, 220 0, 230 -1";
    let paths = mat(&format!(
        "{FRAME},
         0 CIRCLE, 8 0, 10 -30, 20 40, 40 5, {down},
         0 ARC, 8 0, 10 -30, 20 40, 40 5, 50 0, 51 90, {down},
         0 LWPOLYLINE, 8 0, 90 2, 70 0, 10 -30, 20 40, 42 1, 10 -40, 20 40, {down},
         0 POLYLINE, 8 0, 70 0, {down}, 0 VERTEX, 10 -30, 20 40, 42 1,
         0 VERTEX, 10 -40, 20 40, 0 SEQEND,
         0 ELLIPSE, 8 0, 10 30, 20 40, 11 10, 21 0, 40 0.5, 41 0, 42 1.570796327, {down},
         0 LINE, 8 0, 10 30, 20 40, 11 35, 21 40, {down}"
    ));
    assert_circle(&paths[1], (30.0, 60.0), 5.0);
    assert_box(&paths[1], 25.0, 55.0, 35.0, 65.0);
    assert_ends(&paths[2], (25.0, 60.0), (30.0, 55.0));
    for p in [&paths[3], &paths[4]] {
        assert_ends(p, (30.0, 60.0), (40.0, 60.0));
        // From -30 to -40 the arc goes over the top, and stays there.
        assert_box(p, 30.0, 55.0, 40.0, 60.0);
    }
    // Its place is not mirrored, only the way round.
    assert_ends(&paths[5], (40.0, 60.0), (30.0, 65.0));
    assert_ends(&paths[6], (30.0, 60.0), (35.0, 60.0));

    let p = placed(
        ELL,
        &format!("0 INSERT, 8 0, 2 Ell, 10 -50, 20 50, 41 10, 42 10, {down}"),
    );
    assert_corners(&p[0], &[(50.0, 50.0), (30.0, 50.0), (30.0, 40.0)]);

    // Seen from the side it would be drawn wrong, so it is named.
    let side = "210 1, 220 0, 230 0";
    let d = read(&file(
        MM,
        "",
        ELL,
        &format!(
            "0 CIRCLE, 8 0, 10 0, 20 0, 40 5, {side}, 0 INSERT, 8 0, 2 Ell, 10 0, 20 0, {side},
             0 LWPOLYLINE, 8 0, 90 2, 10 0, 20 0, 10 5, 20 5, {side}"
        ),
    ));
    assert_eq!(d.left_out, [(LeftOut::Solid3d, 3)]);
    assert!(on_mat(&d).is_empty());
}

#[test]
fn units() {
    let line = "0 LINE, 8 0, 10 0, 20 0, 11 2, 21 1";
    for (code, mm) in [(4, 1.0), (5, 10.0), (6, 1000.0), (1, INCH), (2, 304.8)] {
        let d = read(&file(&format!("9 $INSUNITS, 70 {code}"), "", "", line));
        assert_eq!(d.unit, Some(mm), "{code}");
        assert_eq!(d.size, [2.0, 1.0]);
        let b = cut_paths(&d, mm)[0].path.bounding_box();
        assert!((b.width() - 2.0 * mm).abs() < 0.01 && (b.height() - mm).abs() < 0.01);
    }
    for header in ["9 $INSUNITS, 70 0", "9 $ACADVER, 1 AC1009, 9 $LUNITS, 70 4"] {
        let d = read(&file(header, "", "", line));
        assert_eq!(d.unit, None, "{header}");
        // The person picks one of these.
        for mm in [1.0, INCH] {
            let b = cut_paths(&d, mm)[0].path.bounding_box();
            assert!((b.width() - 2.0 * mm).abs() < 0.01, "{b:?}");
        }
    }
    // A file with nothing but entities is a DXF too.
    let d = read(&[section("ENTITIES", line), pairs("0 EOF")].concat());
    assert_eq!((d.unit, d.size), (None, [2.0, 1.0]));
}

/// Nothing in a second section of the same kind is lost.
#[test]
fn sections_can_come_twice() {
    let line = |x: &str| {
        section(
            "ENTITIES",
            &format!("0 LINE, 8 0, 10 0, 20 0, 11 {x}, 21 5"),
        )
    };
    let d = read(&[line("10"), line("20"), pairs("0 EOF")].concat());
    assert_eq!((on_mat(&d).len(), d.size), (2, [20.0, 5.0]));
    let layer = |name: &str| section("TABLES", &format!("0 LAYER, 2 {name}, 70 1"));
    let d = read(
        &[
            layer("A"),
            section("BLOCKS", ELL),
            layer("B"),
            section("BLOCKS", &ELL.replace("Ell", "Two")),
            section("ENTITIES", "0 INSERT, 8 0, 2 Ell, 10 0, 20 0, 0 TEXT, 8 A"),
            section("ENTITIES", "0 INSERT, 8 0, 2 Two, 10 9, 20 0, 0 TEXT, 8 B"),
            pairs("0 EOF"),
        ]
        .concat(),
    );
    assert_eq!(on_mat(&d).len(), 2);
    assert_eq!(d.left_out, [(LeftOut::Hidden, 2)]);
}

const LINE_TYPES: &str = "0 LTYPE, 2 Continuous, 70 0, 73 0, 40 0,
    0 LTYPE, 2 Dash, 70 0, 72 65, 73 2, 40 5, 49 3, 74 0, 49 -2, 74 0,
    0 LTYPE, 2 DashDot, 73 4, 40 8, 49 4, 49 -2, 49 0, 49 -2,
    0 LTYPE, 2 Gas, 73 3, 40 9, 49 5, 49 -2, 74 2, 75 0, 46 1, 50 0, 44 -1, 45 -5, 9 GAS, 49 -2,
    0 LTYPE, 2 GapFirst, 73 2, 40 5, 49 -2, 49 3,
    0 LTYPE, 2 Middle, 73 3, 40 6, 49 1, 49 -2, 49 3,
    0 LTYPE, 2 Broken, 73 3, 40 5, 49 3, 49 -2,
    0 LTYPE, 2 Worse, 73 2, 40 5, 49 3, 49 x,
    0 LAYER, 2 Fold, 70 0, 62 1, 6 Dash";

/// Dashes and gaps, and where the line starts along them.
type Dash = (Vec<f64>, f64);

/// The dashes and gaps on the mat with where they start, for each line, and
/// how many patterns the import could not use.
fn dashes(d: &Drawing, mm: f64) -> (Vec<Option<Dash>>, usize) {
    let i = import_svg(d.svg(mm).unwrap().as_bytes(), plex_fonts()).unwrap();
    let unusable = i.warnings.iter().map(|w| match w {
        ImportWarning::DashesUnusable { count } => *count,
        _ => 0,
    });
    let round = |v: f64| (v * 1000.0).round() / 1000.0;
    let dash = |d: FileDash| {
        let lengths = d.pattern_mm.into_iter().map(round).collect();
        (lengths, round(d.offset_mm))
    };
    let unusable = unusable.sum();
    (
        i.dashes.into_iter().map(|d| d.map(dash)).collect(),
        unusable,
    )
}

#[test]
fn dashes_follow_the_line_type() {
    let line = |more: &str| format!("0 LINE, 10 0, 20 0, 11 90, 21 50, {more}");
    let of = |entity: &str| {
        let blocks = format!(
            "0 BLOCK, 2 B, 10 0, 20 0, {}, {}, 0 ENDBLK",
            line("8 0, 6 ByBlock"),
            line("8 0, 6 Dash, 48 2")
        );
        dashes(&read(&file(MM, LINE_TYPES, &blocks, entity)), 1.0)
    };
    let dash = |lengths: &[f64], offset: f64| (vec![Some((lengths.to_vec(), offset))], 0);
    let whole = |unusable: usize| (vec![None], unusable);
    for (more, want) in [
        ("8 0", whole(0)),
        ("8 0, 6 CONTINUOUS", whole(0)),
        ("8 0, 6 ByLayer", whole(0)),
        ("8 0, 6 ByBlock", whole(0)),
        ("8 0, 6 dash", dash(&[3.0, 2.0], 0.0)),
        ("8 Fold", dash(&[3.0, 2.0], 0.0)),
        ("8 Fold, 6 BYLAYER, 48 0.5", dash(&[1.5, 1.0], 0.0)),
        ("8 Fold, 6 Continuous", whole(0)),
        // A dot is as short as a dash can be; the pattern stays as long.
        ("8 0, 6 DashDot", dash(&[4.0, 2.0, 0.101, 1.899], 0.0)),
        // Only the lengths of a line with texts in it.
        ("8 0, 6 Gas", dash(&[5.0, 4.0], 0.0)),
        // Dash and gap in turn, whatever comes first.
        ("8 0, 6 GapFirst", dash(&[3.0, 2.0], 3.0)),
        ("8 0, 6 Middle", dash(&[4.0, 2.0], 3.0)),
        // Whole lines, but the report says that they had dashes.
        ("8 0, 6 Broken", whole(1)),
        ("8 0, 6 Worse", whole(1)),
        ("8 0, 6 NotInTheTable", whole(1)),
        ("8 0, 6 Dash, 48 0.01", whole(1)),
    ] {
        assert_eq!(of(&line(more)), want, "{more}");
    }
    // The line type of a placed block is for its lines that ask for it. Its
    // size changes no dashes, as in AutoCAD.
    let two = Some((vec![6.0, 4.0], 0.0));
    let insert = "0 INSERT, 2 B, 10 0, 20 0, 41 3, 42 3";
    let (fold, _) = of(&format!("{insert}, 8 Fold"));
    assert_eq!(fold, [Some((vec![3.0, 2.0], 0.0)), two.clone()]);
    let (plain, _) = of(&format!("{insert}, 8 Fold, 6 Continuous"));
    assert_eq!(plain, [None, two]);
}

#[test]
fn dashes_have_their_true_size() {
    let line = "0 LINE, 8 0, 6 Dash, 48 0.5, 10 0, 20 0, 11 90, 21 50";
    // The scale for new lines is already in each line.
    let scales = "9 $LTSCALE, 40 0.2, 9 $CELTSCALE, 40 7";
    for (unit, sizes) in [
        ("9 $INSUNITS, 70 4,", &[1.0][..]),
        ("9 $INSUNITS, 70 1,", &[INCH]),
        ("", &[1.0, INCH]),
    ] {
        let d = read(&file(&format!("{unit} {scales}"), LINE_TYPES, "", line));
        for mm in sizes {
            let (got, unusable) = dashes(&d, *mm);
            let (lengths, offset) = got[0].clone().unwrap();
            assert_eq!((got.len(), unusable, offset), (1, 0, 0.0));
            for (got, want) in lengths.iter().zip([0.3 * mm, 0.2 * mm]) {
                assert!((got - want).abs() < 0.002, "{lengths:?} {mm}");
            }
        }
    }
}

#[test]
fn colours_come_from_line_layer_or_block() {
    let layers = "0 LAYER, 2 0, 70 0, 62 7, 0 LAYER, 2 Cut, 70 0, 62 1,
                  0 LAYER, 2 True, 70 0, 62 1, 420 1193046";
    let line = |more: &str| format!("0 LINE, 10 0, 20 0, 11 5, 21 5, {more}");
    let blocks = format!(
        "0 BLOCK, 2 B, 10 0, 20 0, {}, {}, {}, {}, 0 ENDBLK",
        line("8 0, 62 0"),
        line("8 0"),
        line("8 Cut"),
        line("8 0, 62 3")
    );
    let entities = [
        line("8 Cut"),
        line("8 Cut, 62 5"),
        line("8 cut, 62 256"),
        line("8 True"),
        line("8 Cut, 62 1, 420 255"),
        line("8 0"),
        line("8 0, 62 255"),
        line("8 NotInTheTable"),
        "0 INSERT, 8 Cut, 62 4, 2 B, 10 0, 20 0".into(),
    ]
    .join(",");
    let d = read(&file(MM, layers, &blocks, &entities));
    let got: Vec<_> = cut_paths(&d, 1.0)
        .iter()
        .map(|p| p.color.unwrap())
        .collect();
    let (red, black) = ([255, 0, 0], [0, 0, 0]);
    let want = [
        red,
        [0, 0, 255],
        red,
        [0x12, 0x34, 0x56],
        [0, 0, 255],
        // White on a dark screen is black on paper.
        black,
        black,
        black,
        // In the block: the block's own colour, its layer's for layer 0,
        // the line's layer, the line's colour.
        [0, 255, 255],
        red,
        red,
        [0, 255, 0],
    ];
    assert_eq!(got, want);
}

#[test]
fn hidden_layers_and_paper_space_stay_out() {
    let layers = "0 LAYER, 2 Off, 70 0, 62 -1, 0 LAYER, 2 Frozen, 70 1, 62 1,
                  0 LAYER, 2 Locked, 70 4, 62 1";
    let line = |more: &str| format!("0 LINE, 10 0, 20 0, 11 5, 21 5, {more}");
    let blocks = format!(
        "0 BLOCK, 2 B, 10 0, 20 0, {}, {}, 0 TEXT, 8 0, 0 ENDBLK",
        line("8 0"),
        line("8 Locked")
    );
    let shown = |entities: &str| {
        let d = read(&file(MM, layers, &blocks, entities));
        (on_mat(&d).len(), d.left_out)
    };
    let hidden = |n| vec![(LeftOut::Hidden, n)];
    for by in ["8 Off", "8 Frozen", "8 frozen", "8 0, 67 1", "8 0, 60 1"] {
        assert_eq!(shown(&line(by)), (0, hidden(1)), "{by}");
        assert_eq!(shown(&format!("0 TEXT, {by}")), (0, hidden(1)), "{by}");
        // Nobody drew these.
        let own = format!("0 VIEWPORT, {by}, 0 SEQEND, {by}");
        assert_eq!(shown(&own), (0, vec![]), "{by}");
    }
    assert_eq!(shown(&line("8 Locked, 67 0, 60 0")), (1, vec![]));
    // A frozen block is gone. One on a layer that is only off keeps what
    // lies on other layers.
    let insert = "0 INSERT, 2 B, 10 0, 20 0";
    assert_eq!(shown(&format!("{insert}, 8 Frozen")), (0, hidden(1)));
    assert_eq!(shown(&format!("{insert}, 8 Off")), (1, hidden(2)));
    // Each copy counts, as for all that is left out.
    assert_eq!(shown(&format!("{insert}, 8 Off, 70 3")), (3, hidden(6)));
    assert_eq!(
        shown(&format!("{insert}, 8 0")),
        (2, vec![(LeftOut::Text, 1)])
    );
    // The sheets that are not open are kept as blocks.
    let sheet = format!(
        "0 BLOCK, 2 *Paper_Space0, 10 0, 20 0, 0 VIEWPORT, 8 0, {}, 0 TEXT, 8 0, 0 ENDBLK",
        line("8 0")
    );
    assert_eq!(read(&file(MM, "", &sheet, "")).left_out, hidden(2));
}

/// Names of an old file are in the code page of the computer that wrote it.
#[test]
fn names_that_are_not_utf8_match() {
    let text = file(
        MM,
        "0 LAYER, 2 Gr#n, 70 1, 62 1",
        &ELL.replace("Ell", "St#ck"),
        "0 LINE, 8 Gr#n, 10 0, 20 0, 11 5, 21 5, 0 INSERT, 8 0, 2 St#ck, 10 0, 20 0",
    );
    let bytes: Vec<u8> = text
        .bytes()
        .map(|b| if b == b'#' { 0xfc } else { b })
        .collect();
    let d = dxf::read(&bytes).unwrap();
    assert_eq!((on_mat(&d).len(), d.size), (1, [2.0, 1.0]));
}

#[test]
fn what_is_left_out_is_counted() {
    let mesh =
        "0 POLYLINE, 8 0, 70 16, 71 1, 72 2, 0 VERTEX, 10 0, 20 0, 0 VERTEX, 10 9, 20 9, 0 SEQEND";
    let entities = format!(
        "0 TEXT, 8 0, 10 0, 20 0, 40 5, 1 Hi, 0 MTEXT, 8 0, 1 Ho, 101 Embedded Object, 70 1, 10 1,
         0 DIMENSION, 8 0, 2 *D1, 70 32, 0 LEADER, 8 0, 0 MULTILEADER, 8 0,
         0 HATCH, 8 0, 0 IMAGE, 8 0, 0 3DSOLID, 8 0, 0 3DFACE, 8 0, 0 MESH, 8 0, {mesh},
         0 POINT, 8 0, 10 1, 20 1, 0 SOMETHING_NEW, 8 0,
         0 LINE, 8 0, 10 0, 20 0, 11 9, 21 9,
         0 INSERT, 8 0, 2 Note, 66 1, 10 0, 20 0, 70 3, 0 ATTRIB, 8 0, 1 x, 0 SEQEND"
    );
    let blocks = "0 BLOCK, 2 Note, 10 0, 20 0, 0 TEXT, 8 0, 0 HATCH, 8 0, 0 ENDBLK,
                  0 BLOCK, 2 Unused, 10 0, 20 0, 0 TEXT, 8 0, 0 ENDBLK";
    let d = read(&file(MM, "", blocks, &entities));
    assert_eq!(
        d.left_out,
        [
            // Two, one in each of three placed blocks, and the one that
            // comes with the block.
            (LeftOut::Text, 6),
            (LeftOut::Dimension, 3),
            (LeftOut::Hatch, 4),
            (LeftOut::Picture, 1),
            (LeftOut::Solid3d, 4),
            (LeftOut::Point, 1),
            (LeftOut::Other, 1),
        ]
    );
    assert_eq!(on_mat(&d).len(), 1);
    // The text that comes with a block stands for the one in it. One that is
    // the same everywhere has no other, and alone it shows its name.
    let texts = |flags: u8, more: &str| {
        let block = format!("0 BLOCK, 2 N, 10 0, 20 0, 0 ATTDEF, 8 0, 2 T, 70 {flags}, 0 ENDBLK");
        read(&file(
            MM,
            "",
            &block,
            &format!("0 INSERT, 8 0, 2 N, 10 0, 20 0{more}"),
        ))
        .left_out
    };
    let one = [(LeftOut::Text, 1)];
    assert_eq!(texts(0, ", 66 1, 0 ATTRIB, 8 0, 1 hi, 0 SEQEND"), one);
    assert_eq!(texts(2, ""), one);
    // One that is marked invisible is hidden by the drawing.
    let hidden = [(LeftOut::Hidden, 1)];
    let invisible = ", 66 1, 0 ATTRIB, 8 0, 1 hi, 70 1, 0 SEQEND";
    assert_eq!(texts(1, invisible), hidden);
    assert_eq!(texts(3, ""), hidden);
    assert_eq!(texts(0, ""), []);
    assert_eq!(drawing("0 ATTDEF, 8 0, 2 T, 70 0").left_out, one);
    // Other files, only named here.
    for flags in [4, 8, 12, 36] {
        let block = format!("0 BLOCK, 2 X, 70 {flags}, 10 0, 20 0, 1 other.dwg, 0 ENDBLK");
        let d = read(&file(MM, "", &block, "0 INSERT, 8 0, 2 X, 10 0, 20 0"));
        assert_eq!(d.left_out, [(LeftOut::Other, 1)], "{flags}");
    }

    // Lines and curves that draw nothing, and a spline FlatCraft only
    // knows the way points of.
    let d = drawing(
        "0 LINE, 8 0, 10 3, 20 3, 30 0, 11 3, 21 3, 31 9, 0 CIRCLE, 8 0, 10 0, 20 0, 40 0,
         0 SPLINE, 8 0, 70 8, 71 3, 74 2, 11 0, 21 0, 11 9, 21 9",
    );
    assert_eq!((d.size, d.left_out), ([0.0; 2], vec![(LeftOut::Other, 3)]));
}

/// The same pairs as a binary file: codes of one byte (R12) or two.
fn binary(text: &str, wide: bool) -> Vec<u8> {
    let mut out = b"AutoCAD Binary DXF\r\n\x1a\0".to_vec();
    let lines: Vec<&str> = text.lines().collect();
    for pair in lines.chunks(2) {
        let code: u16 = pair[0].parse().unwrap();
        let value = pair[1];
        if wide {
            out.extend(code.to_le_bytes());
        } else if code < 255 {
            out.push(code as u8);
        } else {
            out.push(255);
            out.extend(code.to_le_bytes());
        }
        match code {
            10..=59 | 210..=239 => out.extend(value.parse::<f64>().unwrap().to_le_bytes()),
            60..=79 => out.extend(value.parse::<i16>().unwrap().to_le_bytes()),
            90..=99 | 420..=429 => out.extend(value.parse::<i32>().unwrap().to_le_bytes()),
            290..=299 => out.push(value.parse().unwrap()),
            310..=319 => {
                out.push(value.len() as u8);
                out.extend(value.as_bytes());
            }
            _ => {
                out.extend(value.as_bytes());
                out.push(0);
            }
        }
    }
    out
}

#[test]
fn binary_dxf() {
    let entities = "0 LWPOLYLINE, 5 1F, 8 Cut, 310 abc, 290 1, 90 2, 70 0, 10 -1.5, 20 2, 42 1,
                    10 4, 20 2, 1070 5, 0 LINE, 8 0, 420 255, 10 0, 20 0, 11 7, 21 9, 0 TEXT, 8 0";
    let text = file(
        "9 $INSUNITS, 70 1",
        "0 LAYER, 2 Cut, 70 0, 62 1",
        ELL,
        entities,
    );
    let plain = read(&text);
    let commented = format!("999\nmade by hand\n{text}");
    for wide in [false, true] {
        for text in [&text, &commented] {
            let bytes = binary(text, wide);
            let d = dxf::read(&bytes).unwrap();
            assert_eq!(
                (d.unit, d.size, &d.left_out),
                (Some(INCH), plain.size, &plain.left_out)
            );
            assert_eq!(d.svg(INCH).unwrap(), plain.svg(INCH).unwrap());
            // Cut off anywhere, it is refused.
            for n in 0..bytes.len() - 4 {
                assert!(dxf::read(&bytes[..n]).is_err(), "{n}");
            }
        }
    }
}

/// Lines end in different ways, and an editor may put a mark in front.
#[test]
fn line_ends_do_not_matter() {
    let text = file(MM, "", ELL, "0 INSERT, 8 0, 2 Ell, 10 0, 20 0");
    let plain = read(&text).svg(1.0).unwrap();
    assert!(plain.contains("<path"), "{plain}");
    for other in [
        text.replace('\n', "\r\n"),
        text.replace('\n', "\r"),
        format!("\u{feff}{text}"),
        text.trim_end().to_owned(),
        format!("{text}\n\n"),
    ] {
        assert_eq!(read(&other).svg(1.0).unwrap(), plain, "{other:?}");
    }
}

#[test]
fn damaged_files_give_an_error() {
    const LINE: &str = "0 LINE, 8 0, 10 0, 20 0, 11 5, 21 5";
    let poly = "0 POLYLINE, 8 0, 70 0, 0 VERTEX, 10 0, 20 0, 0 VERTEX, 10 5, 20 5, 0 SEQEND";
    let whole = file(MM, "", ELL, &format!("{LINE}, {poly}"));
    read(&whole);
    // Cut off after any line, it is never half a drawing.
    let lines: Vec<&str> = whole.lines().collect();
    for n in 0..lines.len() {
        error(&lines[..n].join("\n"));
    }
    // The line with the damage is named.
    let first = whole.lines().position(|l| l == "LINE").unwrap();
    for bad in [
        "",
        "abc",
        "1,5",
        "nan",
        "inf",
        "-Infinity",
        "1e999",
        "1e300",
    ] {
        let mut lines = lines.clone();
        lines[first + 4] = bad;
        let e = error(&lines.join("\n"));
        assert!(e.contains(&format!("line {}", first + 5)), "{bad}: {e}");
        assert!(e.ends_with('.'), "{e}");
    }
    // What to do about it.
    let again = "Save it again as DXF in the app it comes from.";
    let no_end = whole.strip_suffix("0\nEOF\n").unwrap();
    assert_eq!(
        error(no_end),
        format!(
            "The file could not be parsed: it ends in the middle, so a part of it is missing. {again}"
        )
    );
    for count in [
        "0 LWPOLYLINE, 8 0, 90 3, 10 0, 20 0",
        "0 LINE, 8 0, 10 0, 20 0",
    ] {
        let e = error(&file(MM, "", "", count));
        assert!(e.ends_with(&format!(" is missing. {again}")), "{e}");
    }
    // A number of a block, and one line too few.
    let e = error(&whole.replace("\n70\n0\n10\n1\n", "\n70\n0\n10\none\n"));
    assert!(e.contains("line "), "{e}");
    let mut fewer = lines.clone();
    fewer.remove(first + 4);
    error(&fewer.join("\n"));

    for bad in [
        // Not all of a line, or not all points that are promised.
        "0 LINE, 8 0, 10 0, 20 0, 11 5",
        "0 CIRCLE, 8 0, 10 0, 20 0",
        "0 LWPOLYLINE, 8 0, 90 4000000000, 10 0, 20 0, 10 5, 20 5",
        "0 LWPOLYLINE, 8 0, 90 2, 10 0, 20 0, 10 5",
        "0 LWPOLYLINE, 8 0, 90 -1, 10 0, 20 0",
        "0 SPLINE, 8 0, 71 3, 72 2000000000, 73 2000000000, 40 0, 10 0, 20 0",
        "0 SPLINE, 8 0, 71 -3, 72 1, 73 1, 40 0, 10 0, 20 0",
        "0 SPLINE, 8 0, 71 1, 72 4, 73 2, 40 0, 40 5, 40 1, 40 1, 10 0, 20 0, 10 5, 20 5",
        "0 SPLINE, 8 0, 71 1, 72 4, 73 2, 40 1, 40 1, 40 1, 40 1, 10 0, 20 0, 10 5, 20 5",
        "0 INSERT, 8 0, 2 Ell, 10 0, 20 0, 70 -5",
        "0 INSERT, 8 0, 10 0, 20 0",
        "0 POLYLINE, 8 0, 0 VERTEX, 10 0, 20 0, 0 LINE, 8 0, 10 0, 20 0, 11 5, 21 5",
        "0 LINE, 8 0, 102 {ACAD, 10 0, 20 0, 11 5, 21 5",
        "0 BLOCK, 2 X",
        "0 EOF",
    ] {
        error(&file(MM, "", ELL, bad));
    }
    for no_dxf in [
        "",
        "\n\n\n",
        "0\n",
        "Hello",
        "AC1032\0\0",
        "%PDF-1.7\n",
        "0\nEOF\n",
    ] {
        assert_eq!(
            error(no_dxf),
            "The file could not be parsed: it is not a DXF drawing FlatCraft can read."
        );
    }
}

#[test]
fn larger_than_the_limits_is_refused() {
    assert!(matches!(
        dxf::read(&vec![b' '; 50 * 1024 * 1024 + 1]),
        Err(ImportError::TooLarge)
    ));
    let too_many = |blocks: &str, entities: &str| {
        let r = dxf::read(file(MM, "", blocks, entities).as_bytes());
        assert!(matches!(r, Err(ImportError::TooManySegments)), "{r:?}");
    };
    let grid = "0 INSERT, 8 0, 2 Ell, 10 0, 20 0, 44 1, 45 1, 70 32767, 71 32767";
    too_many(ELL, grid);
    // Numbers that cannot be multiplied, and a block with nothing in it.
    let huge = grid.replace("32767", "999999999999999");
    too_many(ELL, &huge);
    too_many("0 BLOCK, 2 Ell, 10 0, 20 0, 0 ENDBLK", &huge);
    // 10 blocks, each with ten of the next one.
    let mut blocks = ELL.replace("Ell", "B0");
    for n in 1..=10 {
        blocks += &format!(
            ", 0 BLOCK, 2 B{n}, 10 0, 20 0, 0 INSERT, 8 0, 2 B{}, 10 0, 20 0, 70 10, 44 1, 0 ENDBLK",
            n - 1
        );
    }
    too_many(&blocks, "0 INSERT, 8 0, 2 B10, 10 0, 20 0");
    // The same without anything to draw at the bottom.
    let nothing = blocks.replace("0 LWPOLYLINE", "0 POINT");
    too_many(&nothing, "0 INSERT, 8 0, 2 B10, 10 0, 20 0");

    // Blocks in blocks, deeper than anybody draws.
    let deep = |levels: usize| {
        let mut blocks = ELL.replace("Ell", "B0");
        for n in 1..levels {
            blocks += &format!(
                ", 0 BLOCK, 2 B{n}, 10 0, 20 0, 0 INSERT, 8 0, 2 B{}, 10 0, 20 0, 0 ENDBLK",
                n - 1
            );
        }
        let top = format!("0 INSERT, 8 0, 2 B{}, 10 0, 20 0", levels - 1);
        dxf::read(file(MM, "", &blocks, &top).as_bytes())
    };
    assert_eq!(on_mat(&deep(dxf::MAX_DEPTH).unwrap()).len(), 1);
    assert!(deep(dxf::MAX_DEPTH + 1).is_err());
    assert!(deep(20_000).is_err());

    // Larger than 100 m, also when only blocks make it so.
    let line = |x: &str| format!("0 LINE, 8 0, 10 0, 20 0, 11 {x}, 21 5");
    assert_eq!(
        error(&file(MM, "", "", &line("100001"))),
        "The drawing is too large to import (100.1 x 0.1 m, at most 100 m per side). Check its size in the app you made it with, then try again."
    );
    read(&file(MM, "", "", &line("99999")));
    error(&file("9 $INSUNITS, 70 6", "", "", &line("101")));
    let mut blocks = ELL.replace("Ell", "B0");
    for n in 1..40 {
        blocks += &format!(
            ", 0 BLOCK, 2 B{n}, 10 0, 20 0, 0 INSERT, 8 0, 2 B{}, 10 0, 20 0, 41 1e15, 42 1e15, 0 ENDBLK",
            n - 1
        );
    }
    error(&file(MM, "", &blocks, "0 INSERT, 8 0, 2 B39, 10 0, 20 0"));
    // Far away from 0,0 is fine.
    let d = drawing("0 CIRCLE, 8 0, 10 5000000000, 20 5000000000, 40 10");
    assert_circle(&on_mat(&d)[0], (10.0, 10.0), 10.0);
}

/// What was read always goes through the SVG import, or it is refused with
/// a message.
#[test]
fn a_full_drawing_still_imports() {
    let grid = |block: &str, n: usize| {
        let entities =
            format!("0 INSERT, 8 0, 2 Ell, 10 0, 20 0, 44 7.123, 45 9.321, 70 {n}, 71 {n}");
        dxf::read(file("", "", block, &entities).as_bytes())
    };
    let d = grid(ELL, 100).unwrap();
    assert_eq!(cut_paths(&d, INCH).len(), 10_000);
    // Under 5 million lines, but its SVG would be over 50 MB.
    let coloured = ELL.replace("8 0, 90", "8 0, 62 1, 90");
    let r = grid(&coloured, 1100);
    assert!(matches!(r, Err(ImportError::DxfTooDetailed)), "{r:?}");
}

#[test]
fn angles_are_whole_turns_at_most() {
    // From 0 to 360, from 90 to 90, and more than one turn.
    for (a, b) in [
        (0.0, 360.0),
        (90.0, 90.0),
        (-350.0, 730.0),
        (0.0, 720.0),
        (0.0, 359.99999),
        (10.0, 370.00001),
    ] {
        let p = &mat(&format!("0 ARC, 8 0, 10 0, 20 0, 40 10, 50 {a}, 51 {b}"))[0];
        assert_box(p, 0.0, 0.0, 20.0, 20.0);
        assert!(is_closed(p), "{a} {b}");
    }
    let ellipse = |r: f64, a: f64, b: f64| {
        drawing(&format!(
            "0 ELLIPSE, 8 0, 10 0, 20 0, 11 {r}, 21 0, 40 0.5, 41 {a}, 42 {b}"
        ))
    };
    let p = &on_mat(&ellipse(10.0, 0.0, "6.283185".parse().unwrap()))[0];
    assert!(is_closed(p));
    assert_box(p, 0.0, 0.0, 20.0, 10.0);

    // A very short part of a very large circle is not the whole circle.
    let d = drawing("0 ARC, 8 0, 10 0, 20 0, 40 40000, 50 10, 51 10.00005");
    let length = d.size[0].hypot(d.size[1]);
    assert!((length - 40_000.0 * 0.00005f64.to_radians()).abs() < 1e-6);
    let d = ellipse(40_000.0, 1.0, 1.0 + 1e-6);
    assert!(d.size[0].hypot(d.size[1]) < 0.05, "{:?}", d.size);
    // Also when it goes over 0 degrees, where the end is the smaller number.
    for (off, a, b) in [
        (0.00001, 359.99999, 0.00001),
        (0.00002, 359.99998, 0.00002),
        (1e-7, 359.9999999, 1e-7),
    ] {
        let d = drawing(&format!("0 ARC, 8 0, 10 0, 20 0, 40 40000, 50 {a}, 51 {b}"));
        let length = 40_000.0 * f64::to_radians(2.0 * off);
        assert!((d.size[1] - length).abs() < 1e-6, "{a}: {:?}", d.size);
    }
    let d = drawing("0 ARC, 8 0, 10 0, 20 0, 40 10, 50 360, 51 0");
    assert_eq!(d.size, [20.0, 20.0]);
    // And all but a very short part is not a short arc.
    let d = drawing("0 ARC, 8 0, 10 0, 20 0, 40 10, 50 10, 51 9.9999");
    assert_eq!(d.size, [20.0, 20.0]);
}
