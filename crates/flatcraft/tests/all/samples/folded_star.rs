//! Folded paper star: nine equal leaves with a lace edge. Sixteen of them,
//! glued in pairs and fanned open, make a star with 8 points, 18 cm wide.
//! Nobody has folded it yet, so `the_star_closes` folds it by calculation.

use super::*;

pub const DESIGNS: &[Design] = &[Design::new("folded-paper-star", folded_star)];

/// A leaf in its own millimetres: x to the right, y up, 0,0 the middle of
/// the straight bottom edge, the tip at (0, LENGTH). The side that lies up
/// on the mat ends up inside the star.
const LENGTH: f64 = 90.0;
/// Half the width, and the length of the straight side edges.
const HALF: f64 = 40.0;
const SIDE: f64 = 55.0;
/// The flap on the right, from the bottom to the top. The long slant at its
/// lower end keeps it off the slanted fold line, also after folding.
const FLAP: [(f64, f64); 4] = [(HALF, 3.0), (47.0, 22.0), (47.0, 50.0), (HALF, 54.0)];
/// The corners of the three round bows of the lace edge, right half.
const BOWS: [(f64, f64); 4] = [(HALF, SIDE), (30.5, 64.5), (20.5, 73.5), (9.5, 81.5)];
/// How far a bow stands out.
const BOW: f64 = 2.6;
/// The hole for the thread: its height and radius.
const THREAD: (f64, f64) = (82.5, 1.25);
/// The fold lines end this far from the bottom corner and from the tip,
/// measured along the slanted line.
const FOLD_ENDS: (f64, f64) = (2.5, 5.5);
/// The flap folds along the side edge, from and to these heights.
const FLAP_FOLD: (f64, f64) = (6.0, 52.8);

/// Where the sheet starts on the mat, the room between two leaves and how
/// many stand side by side.
const MARGIN: f64 = 5.0;
const GAP: f64 = 3.0;
const COLUMNS: u32 = 3;
const LEAVES: u32 = 9;

/// The middle of the bottom edge of the first leaf, on the mat.
const AT: (f64, f64) = (MARGIN + HALF, MARGIN + LENGTH);

/// A point of the first leaf on the mat.
fn on_mat((x, y): (f64, f64)) -> (f64, f64) {
    (AT.0 + x, AT.1 - y)
}

/// The points of the round bow from `p` to `q` that stands `out` mm to the
/// right of the way there, ends included.
fn bow(p: (f64, f64), q: (f64, f64), out: f64) -> Vec<(f64, f64)> {
    let (dx, dy) = (q.0 - p.0, q.1 - p.1);
    let chord = dx.hypot(dy);
    let r = (chord * chord / 4.0 + out * out) / (2.0 * out);
    let normal = (dy / chord, -dx / chord);
    let c = (
        (p.0 + q.0) / 2.0 - normal.0 * (r - out),
        (p.1 + q.1) / 2.0 - normal.1 * (r - out),
    );
    let angle = |(x, y): (f64, f64)| (y - c.1).atan2(x - c.0);
    let a0 = angle(p);
    let turn = (angle(q) - a0 + std::f64::consts::PI).rem_euclid(std::f64::consts::TAU)
        - std::f64::consts::PI;
    arc(c.0, c.1, r, a0, a0 + turn)
}

/// The outline: bottom edge, flap, lace edge over the tip, left side.
fn outline() -> Vec<(f64, f64)> {
    let mut lace = Vec::new();
    for w in BOWS.windows(2) {
        lace.extend(bow(w[0], w[1], BOW));
        lace.pop();
    }
    let top = BOWS[BOWS.len() - 1];
    let mut points = vec![(-HALF, 0.0), (HALF, 0.0)];
    points.extend(FLAP);
    points.extend(&lace);
    points.extend(bow(top, (-top.0, top.1), LENGTH - top.1));
    points.extend(lace.iter().rev().map(|&(x, y)| (-x, y)));
    points
}

/// A teardrop with its middle at `at`, `long` mm from the round end to the
/// point and `wide` mm wide. At 0 degrees the point is on top.
fn drop_hole(at: (f64, f64), long: f64, wide: f64, degrees: f64) -> Vec<(f64, f64)> {
    let r = wide / 2.0;
    let side = (r / (long - r)).asin();
    let centre = r - long / 2.0;
    let mut points = arc(
        0.0,
        centre,
        r,
        std::f64::consts::PI - side,
        std::f64::consts::TAU + side,
    );
    points.push((0.0, long / 2.0));
    turned(points, at, degrees)
}

/// `points` around 0,0 turned against the clock and moved to `at`.
fn turned(points: Vec<(f64, f64)>, at: (f64, f64), degrees: f64) -> Vec<(f64, f64)> {
    let (sin, cos) = degrees.to_radians().sin_cos();
    points
        .into_iter()
        .map(|(x, y)| (at.0 + x * cos - y * sin, at.1 + x * sin + y * cos))
        .collect()
}

/// The holes of the right half: the wing outside the slanted fold, then the
/// half of the middle triangle.
fn holes() -> Vec<Vec<(f64, f64)>> {
    let star = |x: f64, y: f64, r: f64| {
        (0..10)
            .map(|i| {
                let r = if i % 2 == 0 { r } else { r * 0.45 };
                let a = f64::from(i) * std::f64::consts::PI / 5.0;
                (x + r * a.sin(), y + r * a.cos())
            })
            .collect()
    };
    let dot = |x: f64, y: f64, r: f64| {
        let mut points = arc(x, y, r, 0.0, std::f64::consts::TAU);
        points.pop();
        points
    };
    // The holes beside the fold lean as the fold does.
    let lean = (HALF / LENGTH).atan().to_degrees();
    vec![
        star(23.3, 56.5, 6.6),
        drop_hole((14.2, 70.6), 11.0, 5.0, 48.0),
        dot(28.6, 46.0, 1.6),
        drop_hole((28.7, 35.8), 9.0, 3.4, 190.0),
        drop_hole((19.5, 24.5), 13.0, 6.0, lean),
        turned(
            vec![(-2.2, 0.0), (0.0, -4.0), (2.2, 0.0), (0.0, 4.0)],
            (13.5, 40.5),
            lean,
        ),
        dot(8.6, 51.6, 1.5),
        dot(28.4, 15.6, 1.4),
    ]
}

/// The three fold lines: slanted right, slanted left, flap.
fn folds() -> [[(f64, f64); 2]; 3] {
    let long = HALF.hypot(LENGTH);
    let along = |d: f64| (HALF - HALF * d / long, LENGTH * d / long);
    let (a, b) = (along(FOLD_ENDS.0), along(long - FOLD_ENDS.1));
    [
        [a, b],
        [(-a.0, a.1), (-b.0, b.1)],
        [(HALF, FLAP_FOLD.0), (HALF, FLAP_FOLD.1)],
    ]
}

/// The first leaf as SVG: the outline, the holes and the fold lines.
fn leaf() -> String {
    let shape =
        |points: &[(f64, f64)]| poly(&points.iter().map(|&p| on_mat(p)).collect::<Vec<_>>());
    let mut body = shape(&outline());
    for hole in holes() {
        body += &shape(&hole);
        body += &shape(&hole.iter().map(|&(x, y)| (-x, y)).collect::<Vec<_>>());
    }
    let (x, y) = on_mat((0.0, THREAD.0));
    body += &circle(x, y, THREAD.1);
    for [a, b] in folds() {
        let (a, b) = (on_mat(a), on_mat(b));
        body += &format!(
            r##"<path d="M{:.3} {:.3} L{:.3} {:.3}" fill="none" stroke="#000" stroke-width="0.2"/>"##,
            a.0, a.1, b.0, b.1
        );
    }
    body
}

/// One object per leaf, the eight others linked copies of the first: a
/// change of one changes all, and each can be deleted on its own.
fn folded_star(s: &Session) {
    run(s, "job.set_material", json!({ "id": "copy-paper" }));
    run(
        s,
        "steps.set",
        json!({ "id": 1, "name": "Leaves",
            "note": "Put the paper on the mat, the nicer side down, and the blade in the holder." }),
    );
    let first = import(s, "Leaf 1", &leaf());
    // The open lines are the fold lines.
    let listed = run(s, "object.shapes", json!({ "id": first }));
    let open: Vec<_> = listed["shapes"]
        .as_array()
        .unwrap()
        .iter()
        .filter(|x| x["kind"] == "line")
        .map(|x| json!({ "shape": x["shape"] }))
        .collect();
    assert_eq!(open.len(), 3, "{listed}");
    run(
        s,
        "shape.set_line_style",
        json!({ "id": first, "shapes": open, "style": "fold" }),
    );
    let made = run(
        s,
        "object.copies",
        json!({ "id": first, "count": LEAVES - 1, "linked": true,
            "layout": { "grid": { "columns": COLUMNS } }, "gap_mm": GAP }),
    );
    for (number, id) in (2..).zip(made["ids"].as_array().unwrap()) {
        run(
            s,
            "object.rename",
            json!({ "id": id, "name": format!("Leaf {number}") }),
        );
    }
    run(
        s,
        "document.set_notes",
        json!({ "description": DESCRIPTION, "notes": NOTES }),
    );
    run(s, "object.select", json!({ "ids": [] }));
}

const DESCRIPTION: &str = "A paper star with 8 points from sixteen folded leaves";

const NOTES: &str = "Sixteen equal leaves make a star with 8 points, about 18 cm wide.

You need
- 2 sheets of paper, 12 x 12 inch, 100 to 120 g. Thinner paper works too, but the star gets softer.
- a glue stick
- thread, about 40 cm
- two paper clips

The values for Copy paper are for about 80 g, so cut a small shape first as a test and raise the force if the paper does not come free.

Cut
1. Put the first sheet on the mat. If one side is nicer, put that side down. It will be the outside of the star.
2. Cut the sheet. The dashed lines are cut as short dashes, so the paper folds there by itself.
3. Take the leaves off the mat slowly. Push out the small pieces in the holes.
4. Cut a second sheet the same way. Now you have 18 leaves. You need 16.
A4 or Letter: delete the three leaves in the bottom row, lay the paper on its side and cut three sheets.

Fold all 16 leaves
5. Lay a leaf in front of you, the tip away from you. The side you saw on the mat is up. The flap, the narrow strip on the side, is on the right.
6. Fold the flap up and over, so it lies on the leaf. Press it flat. It stays folded.
7. Fold the right side up along the slanted dashed line. Press the fold, then open it again.
8. Do the same with the left side.

Make 8 pairs
9. Lay two leaves side by side, tips away from you. You see the folded flap on the right of both.
10. Put a little glue on top of both folded flaps, down to the lower end.
11. Take the right leaf at its right edge. Turn it over to the left, like a page in a book, onto the left leaf.
12. Both tips still point away from you. One flap is now on the left and one on the right, both between the leaves.
13. Line up the bottom edges and the sides. Press along the left and the right edge. The middle stays open, no glue there.
14. Make 7 more pairs.

Stack the pairs
15. Lay a pair in front of you. Feel the two slanted folds. Glue only goes between them.
16. Put a strip of glue along the bottom edge, from fold to fold.
17. Put a second strip from the middle of the bottom edge up to the tip. Stop before the small hole. The glue looks like a T on its head.
18. Lay the next pair exactly on top, tip on tip. Press.
19. Put the same glue on the pair that is now on top. Go on until all 8 pairs are in one stack. The last one gets no glue yet.
20. Let the glue dry for about 30 minutes.

Open the star
21. The straight bottom edges will be the middle of the star. They stay together.
22. Hold the first pair in one hand and the last pair in the other. Swing the tips away from each other, round in a circle, like a fan. The slanted folds bend by themselves.
23. If a pair stays shut, push a finger in between its two leaves.
24. When the first and the last pair nearly touch, put the same glue on the outside of the last pair.
25. Press the two together, tip on tip and bottom edge on bottom edge. Hold them with the paper clips until the glue is dry.

Hang it up
26. Pull the thread through the small holes at one tip, through both leaves. Tie the ends.

If the star does not open all the way, look for glue outside the slanted folds. Loosen it carefully with a knife.";

// ---------------------------------------------------------------- checks

use flatcraft_core::line_style::LineStyle;
use kurbo::{Point, Vec2};

const ID: &str = "folded-paper-star";

/// The lines the blade cuts of leaf `number`.
fn lines_of(lines: &BladeLines, number: u32) -> Vec<&BladeLine> {
    let name = format!("Leaf {number}");
    lines.lines.iter().filter(|l| l.name == name).collect()
}

fn area(points: &[Point]) -> f64 {
    points
        .windows(2)
        .map(|w| w[0].to_vec2().cross(w[1].to_vec2()))
        .sum::<f64>()
        .abs()
        / 2.0
}

fn box_of<'a>(points: impl IntoIterator<Item = &'a Point>) -> kurbo::Rect {
    let mut points = points.into_iter();
    let first = *points.next().unwrap();
    points.fold(kurbo::Rect::from_points(first, first), |r, p| {
        r.union_pt(*p)
    })
}

/// How far `p` is from the line `points`.
fn distance(points: &[Point], p: Point) -> f64 {
    use kurbo::ParamCurveNearest as _;
    points
        .windows(2)
        .map(|w| kurbo::Line::new(w[0], w[1]).nearest(p, 1e-9).distance_sq)
        .fold(f64::MAX, f64::min)
        .sqrt()
}

fn outline_of<'a>(leaf: &[&'a BladeLine]) -> &'a [Point] {
    &leaf
        .iter()
        .filter(|l| l.closed && !l.dash)
        .max_by(|a, b| area(&a.points).total_cmp(&area(&b.points)))
        .unwrap()
        .points
}

#[test]
fn nine_leaves_are_equal_to_the_point() {
    let (_dir, s) = open(ID);
    let doc = s.lock().unwrap().doc().document.clone();
    let names: Vec<_> = doc.objects.iter().map(|o| o.name.clone()).collect();
    let wanted: Vec<_> = (1..=LEAVES).map(|n| format!("Leaf {n}")).collect();
    assert_eq!(names, wanted);
    let link = doc.objects[0].link_group;
    assert!(link.is_some() && doc.objects.iter().all(|o| o.link_group == link));
    let lines = BladeLines::of(&s);
    let first = lines_of(&lines, 1);
    // The outline, 17 holes and the dashes.
    assert_eq!(first.iter().filter(|l| !l.dash).count(), 18);
    for number in 2..=LEAVES {
        let leaf = lines_of(&lines, number);
        assert_eq!(leaf.len(), first.len(), "leaf {number}");
        // Three in a row, the next row under it.
        let (column, row) = ((number - 1) % COLUMNS, (number - 1) / COLUMNS);
        let by = box_of(outline_of(&leaf)).origin() - box_of(outline_of(&first)).origin();
        let wanted = Vec2::new(
            f64::from(column) * (47.0 + HALF + GAP),
            f64::from(row) * (LENGTH + GAP),
        );
        assert!((by - wanted).hypot() < 0.01, "leaf {number}: {by:?}");
        for (a, b) in first.iter().zip(&leaf) {
            assert_eq!(a.points.len(), b.points.len(), "leaf {number}");
            for (p, q) in a.points.iter().zip(&b.points) {
                assert!((*q - *p - by).hypot() < 1e-6, "leaf {number}: {q:?}");
            }
        }
    }
}

#[test]
fn a_change_of_the_first_leaf_changes_all() {
    let (_dir, s) = open(ID);
    let first = s.lock().unwrap().doc().document.objects[0].id.0;
    let count = |lines: &BladeLines, n| lines_of(lines, n).iter().filter(|l| !l.dash).count();
    let wide = |lines: &BladeLines, n| box_of(outline_of(&lines_of(lines, n))).width();
    let before = BladeLines::of(&s);
    let listed = run(&s, "object.shapes", json!({ "id": first }));
    let hole = json!({ "shape": 1, "hole": 1 });
    assert!(!listed["shapes"][0]["holes"].is_null(), "{listed}");
    run(&s, "shape.hide", json!({ "id": first, "shapes": [hole] }));
    run(&s, "object.scale", json!({ "ids": [first], "factor": 0.9 }));
    let after = BladeLines::of(&s);
    for number in 1..=LEAVES {
        assert_eq!(
            count(&after, number),
            count(&before, number) - 1,
            "{number}"
        );
        let ratio = wide(&after, number) / wide(&before, number);
        assert!((ratio - 0.9).abs() < 1e-3, "leaf {number}: {ratio}");
    }
}

/// The holes and the dashes of a leaf are cut while the sheet still holds
/// it, and no dash reaches the edge or runs into the tip.
#[test]
fn the_fold_lines_are_dashes_and_cut_before_the_outline() {
    let (_dir, s) = open(ID);
    let doc = s.lock().unwrap().doc().document.clone();
    for o in &doc.objects {
        let folds = o.line_styles.list.iter();
        let folds = folds.filter(|e| matches!(e.style, LineStyle::Fold { .. }));
        assert_eq!(folds.count(), 3, "{}", o.name);
    }
    let lines = BladeLines::of(&s);
    let plan = {
        let st = s.lock().unwrap();
        let input = flatcraft_engine::job::JobInput::of_step(&st, doc.job.steps[0].id).unwrap();
        flatcraft_engine::job::build_input(&input).unwrap().plan
    };
    for number in 1..=LEAVES {
        let leaf = lines_of(&lines, number);
        let outline = outline_of(&leaf);
        let dashes: Vec<_> = leaf.iter().filter(|l| l.dash).collect();
        assert!(dashes.len() > 60, "leaf {number}: {} dashes", dashes.len());
        let tip = box_of(outline);
        let tip = Point::new(tip.x0 + HALF, tip.y0);
        for dash in &dashes {
            for p in &dash.points {
                let near = distance(outline, *p);
                assert!(near >= 0.99, "leaf {number}: {near:.2} mm to the edge");
                assert!(p.distance(tip) >= 4.9, "leaf {number}: at the tip {p:?}");
            }
        }
        // Where its toolpaths stand in the job.
        let inside = box_of(outline).inflate(0.1, 0.1);
        let (mut rest, mut around) = (Vec::new(), Vec::new());
        for (i, t) in plan.toolpaths.iter().enumerate() {
            let r = box_of(&t.points);
            if inside.union(r) != inside {
                continue;
            }
            if r.width() > 80.0 && r.height() > 80.0 {
                around.push(i);
            } else {
                rest.push(i);
            }
        }
        assert_eq!(around.len(), 1, "leaf {number}");
        assert_eq!(rest.len(), leaf.len() - 1, "leaf {number}");
        assert!(rest.iter().all(|i| *i < around[0]), "leaf {number}");
    }
}

#[test]
fn the_upper_two_rows_fit_a4_and_letter_on_their_side() {
    let (_dir, s) = open(ID);
    let doc = s.lock().unwrap().doc().document.clone();
    let bottom: Vec<u64> = doc.objects[6..].iter().map(|o| o.id.0).collect();
    run(&s, "object.delete", json!({ "ids": bottom }));
    let lines = BladeLines::of(&s);
    let ink = box_of(lines.lines.iter().flat_map(|l| &l.points));
    for (w, h) in [(297.0, 210.0), (279.4, 215.9)] {
        let paper = kurbo::Rect::new(0.0, 0.0, w, h).inflate(-4.0, -4.0);
        assert_eq!(paper.union(ink), paper, "{w} x {h}: {ink:?}");
    }
    plans_on(&s, "silhouette-cameo-2", "mat-12x12");
}

// ---------------------------------------------------------------- folding

/// A point or a direction in the star: x from the axis out along point 0, y
/// to the next point, z along the axis to the front.
type Space = [f64; 3];

fn sub(a: Space, b: Space) -> Space {
    [a[0] - b[0], a[1] - b[1], a[2] - b[2]]
}

fn dot(a: Space, b: Space) -> f64 {
    a[0] * b[0] + a[1] * b[1] + a[2] * b[2]
}

fn cross(a: Space, b: Space) -> Space {
    [
        a[1] * b[2] - a[2] * b[1],
        a[2] * b[0] - a[0] * b[2],
        a[0] * b[1] - a[1] * b[0],
    ]
}

fn unit(a: Space) -> Space {
    let long = dot(a, a).sqrt();
    a.map(|v| v / long)
}

/// A flat leaf, read from the cut lines: x to the right, y up, 0,0 on the
/// axis under the tip.
struct Flat {
    outline: Vec<Point>,
    /// The two slanted folds, right then left: their lower end and their
    /// direction up to the tip.
    folds: [(Point, Vec2); 2],
    /// The edges that are glued, right then left, bottom end then top end.
    /// The right one is where the flap is folded.
    seams: [[Point; 2]; 2],
    tip: Point,
}

impl Flat {
    fn of(s: &Session) -> Self {
        let lines = BladeLines::of(s);
        let leaf = lines_of(&lines, 1);
        // The dashes by the line they are on.
        let mut found: Vec<(Point, Vec2, Vec<Point>)> = Vec::new();
        for dash in leaf.iter().filter(|l| l.dash) {
            let (a, b) = (dash.points[0], dash.points[dash.points.len() - 1]);
            let mut dir = (b - a).normalize();
            if dir.y > 0.0 {
                dir = -dir;
            }
            let line = found
                .iter_mut()
                .find(|(p, d, _)| d.cross(dir).abs() < 0.01 && d.cross(a - *p).abs() < 0.05);
            match line {
                Some(line) => line.2.extend([a, b]),
                None => found.push((a, dir, vec![a, b])),
            }
        }
        assert_eq!(found.len(), 3, "two slanted folds and the flap");
        found.sort_by(|a, b| a.1.x.total_cmp(&b.1.x));
        let outline = outline_of(&leaf).to_vec();
        // Mat y points down: up and to the left is the right slanted fold.
        let (right, flap, left) = (&found[0], &found[1], &found[2]);
        let meet = {
            let t = (left.0 - right.0).cross(left.1) / right.1.cross(left.1);
            right.0 + right.1 * t
        };
        let bottom = box_of(&outline).y1;
        let own = |p: Point| Point::new(p.x - meet.x, bottom - p.y);
        let outline: Vec<Point> = outline.iter().map(|&p| own(p)).collect();
        let fold = |l: &(Point, Vec2, Vec<Point>)| {
            let low = l.2.iter().max_by(|a, b| a.y.total_cmp(&b.y)).unwrap();
            (own(*low), Vec2::new(l.1.x, -l.1.y))
        };
        // The ends of the straight edge along `at` in `dir`.
        let ends = |at: Point, dir: Vec2| {
            let on: Vec<Point> = outline
                .iter()
                .copied()
                .filter(|p| dir.cross(*p - at).abs() < 0.01)
                .collect();
            let by = |a: &&Point, b: &&Point| a.y.total_cmp(&b.y);
            [
                *on.iter().min_by(by).unwrap(),
                *on.iter().max_by(by).unwrap(),
            ]
        };
        let (at, dir) = fold(flap);
        let right_seam = ends(at, dir);
        // The left edge: the longest steep straight piece on the left.
        let steep = outline
            .windows(2)
            .filter(|w| w[0].x < 0.0 && w[1].x < 0.0)
            .filter(|w| (w[1] - w[0]).y.abs() > (w[1] - w[0]).x.abs())
            .max_by(|a, b| a[0].distance(a[1]).total_cmp(&b[0].distance(b[1])))
            .unwrap();
        let left_seam = ends(steep[0], (steep[1] - steep[0]).normalize());
        let tip_at = outline.iter().map(|p| p.y).fold(f64::MIN, f64::max);
        Self {
            folds: [fold(right), fold(left)],
            seams: [right_seam, left_seam],
            tip: Point::new(0.0, tip_at),
            outline,
        }
    }

    /// How far `p` lies outside the slanted fold `side` (0 right, 1 left).
    fn beyond(&self, side: usize, p: Point) -> f64 {
        let (at, dir) = self.folds[side];
        let out = dir.cross(p - at);
        if side == 0 { -out } else { out }
    }

    /// The point `p` of a leaf with the wing `side` folded up by `by`
    /// radians, towards the face that ends up inside.
    fn folded(&self, side: usize, p: Point, by: f64) -> Space {
        let space = |p: Point| [p.y, 0.0, p.x];
        let (at, dir) = self.folds[side];
        let axis = unit(space(dir.to_point()));
        let axis = if side == 0 { axis } else { axis.map(|v| -v) };
        let v = sub(space(p), space(at));
        let (sin, cos) = (-by).sin_cos();
        let across = cross(axis, v);
        let along = dot(v, axis) * (1.0 - cos);
        let o = space(at);
        [0, 1, 2].map(|i| o[i] + v[i] * cos + across[i] * sin + axis[i] * along)
    }

    /// Any point of the leaf, folded by `by` (right, left).
    fn point(&self, p: Point, by: [f64; 2]) -> Space {
        match (0..2).find(|&side| self.beyond(side, p) > 1e-9) {
            Some(side) => self.folded(side, p, by[side]),
            None => [p.y, 0.0, p.x],
        }
    }

    /// The angle of the top of the seam `side` from the middle of the leaf,
    /// in degrees, when its wing is folded by `by`.
    fn opening(&self, side: usize, by: f64) -> f64 {
        let q = self.folded(side, self.seams[side][1], by);
        q[1].atan2(q[0]).to_degrees()
    }

    /// The most the wing `side` can open, and the fold that opens it by
    /// `wanted` degrees, or the fold that opens it most.
    fn solve(&self, side: usize, wanted: f64) -> (f64, f64) {
        let folds = (0..=900).map(|i| f64::from(i).to_radians() / 10.0);
        let best = folds
            .max_by(|a, b| self.opening(side, *a).total_cmp(&self.opening(side, *b)))
            .unwrap();
        let most = self.opening(side, best);
        let (mut low, mut high) = (0.0, best);
        for _ in 0..60 {
            let middle = (low + high) / 2.0;
            if self.opening(side, middle) < wanted {
                low = middle;
            } else {
                high = middle;
            }
        }
        (most, if most < wanted { best } else { low })
    }

    /// The flat parts that fold: the middle triangle and the two wings. The
    /// flap is left out: it is glued flat inside the other leaf of its pair.
    fn parts(&self) -> [Vec<Point>; 3] {
        let flap = self.seams[0];
        let along = (flap[1] - flap[0]).normalize();
        let body = clipped(&self.outline, |p| along.cross(p - flap[0]));
        let middle = clipped(&clipped(&body, |p| -self.beyond(0, p)), |p| {
            -self.beyond(1, p)
        });
        [
            middle,
            clipped(&body, |p| self.beyond(0, p)),
            clipped(&body, |p| self.beyond(1, p)),
        ]
    }
}

/// The part of the closed line `points` where `keep` is not negative.
fn clipped(points: &[Point], keep: impl Fn(Point) -> f64) -> Vec<Point> {
    let mut out = Vec::new();
    for w in points.windows(2) {
        let (a, b) = (keep(w[0]), keep(w[1]));
        if a >= 0.0 {
            out.push(w[0]);
        }
        if (a < 0.0) != (b < 0.0) {
            out.push(w[0].lerp(w[1], a / (a - b)));
        }
    }
    out.push(out[0]);
    out
}

/// Where a leaf stands in the star: at point `k`, as it is or turned over
/// (half a turn around the ray of the point).
fn placed(q: Space, k: u32, over: bool) -> Space {
    let [x, y, z] = if over { [q[0], -q[1], -q[2]] } else { q };
    let (sin, cos) = (f64::from(k) * std::f64::consts::FRAC_PI_4).sin_cos();
    [x * cos - y * sin, x * sin + y * cos, z]
}

/// How many lines on a flat part of one leaf go through a flat part of
/// another, in the star of 16 leaves folded by `by`.
fn pierced(flat: &Flat, by: [f64; 2]) -> usize {
    let parts = flat.parts();
    // The lines of each part: its edge, and lines across it, so that two
    // parts that cross only between their edges are found too.
    let lines: Vec<Vec<[Point; 2]>> = parts
        .iter()
        .map(|part| {
            let mut lines: Vec<[Point; 2]> = part.windows(2).map(|w| [w[0], w[1]]).collect();
            let bounds = box_of(part);
            let mut y = bounds.y0 + 0.4;
            while y < bounds.y1 {
                let mut x: Vec<f64> = part
                    .windows(2)
                    .filter(|w| (w[0].y > y) != (w[1].y > y))
                    .map(|w| w[0].x + (w[1].x - w[0].x) * (y - w[0].y) / (w[1].y - w[0].y))
                    .collect();
                x.sort_by(f64::total_cmp);
                for &[a, b] in x.as_chunks::<2>().0 {
                    if b - a > 0.2 {
                        lines.push([Point::new(a + 0.1, y), Point::new(b - 0.1, y)]);
                    }
                }
                y += 1.5;
            }
            lines
        })
        .collect();
    // Every part of every leaf: its lines in space, and its plane with the
    // way back from space to the flat leaf.
    let mut all = Vec::new();
    for k in 0..8 {
        for over in [false, true] {
            for (part, lines) in parts.iter().zip(&lines) {
                // Three points of the part that are no line.
                let a = part[0];
                let far = |f: &dyn Fn(Point) -> f64| {
                    *part
                        .iter()
                        .max_by(|p, q| f(**p).total_cmp(&f(**q)))
                        .unwrap()
                };
                let b = far(&|p| p.distance(a));
                let c = far(&|p| (b - a).cross(p - a).abs());
                // A point of the part folds with the part, also one on a
                // fold line.
                let side = (0..2).find(|&side| {
                    let middle = part.iter().map(|p| flat.beyond(side, *p));
                    middle.fold(f64::MIN, f64::max) > 0.01
                        && part.iter().all(|p| flat.beyond(side, *p) > -0.01)
                });
                let at = |p: Point| {
                    let q = match side {
                        Some(side) => flat.folded(side, p, by[side]),
                        None => [p.y, 0.0, p.x],
                    };
                    placed(q, k, over)
                };
                let (o, e1, e2) = (at(a), sub(at(b), at(a)), sub(at(c), at(a)));
                let normal = unit(cross(e1, e2));
                let in_space: Vec<[Space; 2]> =
                    lines.iter().map(|[p, q]| [at(*p), at(*q)]).collect();
                all.push((part, (a, b, c), (o, e1, e2, normal), in_space));
            }
        }
    }
    let mut found = 0;
    for (i, (part, (a, b, c), (o, e1, e2, normal), _)) in all.iter().enumerate() {
        for (j, other) in all.iter().enumerate() {
            if i == j {
                continue;
            }
            for [p, q] in &other.3 {
                let (d, e) = (dot(sub(*p, *o), *normal), dot(sub(*q, *o), *normal));
                if d * e >= 0.0 || d.abs() < 1e-6 || e.abs() < 1e-6 {
                    continue;
                }
                let t = d / (d - e);
                let x = [0, 1, 2].map(|n| p[n] + (q[n] - p[n]) * t - o[n]);
                let (g11, g12, g22) = (dot(*e1, *e1), dot(*e1, *e2), dot(*e2, *e2));
                let (r1, r2) = (dot(x, *e1), dot(x, *e2));
                let det = g11 * g22 - g12 * g12;
                let (u, v) = ((r1 * g22 - r2 * g12) / det, (r2 * g11 - r1 * g12) / det);
                let z = *a + (*b - *a) * u + (*c - *a) * v;
                let ring = std::slice::from_ref(*part);
                if inside(ring, z) && distance(part, z) > 0.05 {
                    found += 1;
                }
            }
        }
    }
    found
}

/// Nobody has folded this star, so it is folded here, from the cut lines of
/// the saved project: each wing turns around its fold line, the leaves
/// stand side by side, and the glued edges must meet all the way round.
#[test]
fn the_star_closes() {
    let (_dir, s) = open(ID);
    let flat = Flat::of(&s);
    // The paper finds the fold that closes a point of the star.
    let wings = [0, 1].map(|side| flat.solve(side, 22.5));
    let by = wings.map(|w| w.1);
    let most = 8.0 * (wings[0].0 + wings[1].0);
    assert!(
        most >= 380.0,
        "the points open to {most:.0} of 360 degrees at most"
    );

    let long = [0, 1].map(|side| flat.seams[side][0].distance(flat.seams[side][1]));
    assert!(
        long[0] > 40.0 && (long[0] - long[1]).abs() < 0.05,
        "glued edges {long:?}"
    );

    // They start on the axis, else the star has a hole in the middle.
    for (side, seam) in flat.seams.iter().enumerate() {
        let start = flat.point(seam[0], by);
        let off = start[0].hypot(start[1]);
        assert!(
            off <= 0.5,
            "glued edge {side} starts {off:.1} mm off the axis"
        );
    }

    // Between point k and the next one the right edge of the leaf at k is
    // glued to the left edge of the next leaf, turned over, at the front,
    // and the other way round at the back.
    let mut sum = 0.0;
    for k in 0..8 {
        for (near, far) in [(0, 1), (1, 0)] {
            let edge = |side: usize, k: u32, over: bool, t: f64| {
                let p = flat.seams[side][0].lerp(flat.seams[side][1], t);
                placed(flat.point(p, by), k % 8, over)
            };
            for i in 0..=20 {
                let t = f64::from(i) / 20.0;
                let gap = sub(edge(near, k, false, t), edge(far, k + 1, true, t));
                let gap = dot(gap, gap).sqrt();
                assert!(gap <= 0.5, "point {k}: the edges are {gap:.2} mm apart");
            }
            // The angle of each of the two leaves, from its middle to the seam.
            for (side, at, over) in [(near, k, false), (far, k + 1, true)] {
                let seam = edge(side, at, over, 1.0);
                let middle = placed([1.0, 0.0, 0.0], at % 8, over);
                let turn = (middle[0] * seam[1] - middle[1] * seam[0])
                    .atan2(middle[0] * seam[0] + middle[1] * seam[1]);
                sum += turn.abs().to_degrees() / 2.0;
            }
        }
    }
    assert!(
        (sum - 360.0).abs() <= 0.1,
        "the angles add up to {sum:.2} degrees"
    );

    let tips = [0, 4].map(|k| placed(flat.point(flat.tip, by), k, false));
    let wide = sub(tips[0], tips[1]);
    let wide = dot(wide, wide).sqrt();
    assert!((wide - 180.0).abs() <= 1.0, "{wide:.1} mm wide");

    assert_eq!(pierced(&flat, by), 0, "a leaf goes through another one");
    // The check itself: folded much too far, the leaves must cross.
    let wrong = 85f64.to_radians();
    assert!(pierced(&flat, [wrong, wrong]) > 0, "no crossing is found");
}

/// The paper of the list is heavier than the paper the values are for, so
/// the notes ask for a test cut right after the list.
#[test]
fn the_notes_ask_for_a_test_cut_first() {
    let (_dir, s) = open("folded-paper-star");
    let st = s.lock().unwrap();
    let notes = &st.doc().document.notes;
    let at = |text: &str| notes.find(text).unwrap_or_else(|| panic!("no {text:?}"));
    let hint = at(
        "The values for Copy paper are for about 80 g, so cut a small shape first as a test and raise the force if the paper does not come free.",
    );
    assert!(at("- two paper clips") < hint && hint < at("\nCut\n"));
    let material = &st.doc().document.job.primary().material_name;
    assert!(material.starts_with("Copy paper"), "{material}");
}
