//! A sheet of stickers by shape, all the way into the file that is written: it
//! is read back, and what it cuts is held against the design.

use std::path::{Path, PathBuf};

use flatcraft_device::gpgl::decode;
use flatcraft_engine::jobs::runner::DeviceTransports;
use kurbo::{Line, ParamCurveNearest as _, Point, Rect, Vec2};
use serde_json::{Value, json};

use crate::by_shape::{all, cee};
use crate::common::{dirs, session};
use crate::cut_list_sheet::Shop;
use crate::earlier::{MAT, ROLL, VINYL, on, values};
use crate::earlier_place::{at, read};

/// The plotter counts in steps of this many millimetres.
const UNIT_MM: f64 = 0.05;

/// How much nearer two lines may be once every point is on such a step.
const ROUNDED_MM: f64 = 0.1;

fn stickers() -> PathBuf {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    root.join("assets/samples/space-stickers.flatcraft")
}

/// The lines the file at `path` cuts, in mm.
fn lines_in(path: &Path) -> Vec<Vec<Point>> {
    let mut lines: Vec<Vec<Point>> = Vec::new();
    let bytes = std::fs::read(path).unwrap();
    for c in decode(&bytes) {
        let (head, rest) = c.raw.split_at(1);
        if head != "M" && head != "D" {
            continue;
        }
        let n: Vec<f64> = rest.split(',').map(|t| t.parse().unwrap()).collect();
        let points = n
            .chunks(2)
            .map(|p| Point::new(UNIT_MM * p[1], UNIT_MM * p[0]));
        match head {
            "M" => lines.push(points.collect()),
            _ => lines.last_mut().unwrap().extend(points),
        }
    }
    lines.retain(|l| l.len() > 1);
    lines
}

fn bounds(line: &[Point]) -> Rect {
    let first = Rect::from_points(line[0], line[0]);
    line.iter().fold(first, |b, p| b.union_pt(*p))
}

/// The least distance between two lines that do not cross, by brute force: the
/// test is not to trust what packed them.
fn apart(a: &[Point], b: &[Point]) -> f64 {
    let to = |points: &[Point], line: &[Point]| {
        let mut least = f64::MAX;
        for w in line.windows(2) {
            let line = Line::new(w[0], w[1]);
            for p in points {
                least = least.min(line.nearest(*p, 1e-9).distance_sq);
            }
        }
        least.sqrt()
    };
    to(a, b).min(to(b, a))
}

/// Whether `p` lies inside of the closed `line`, which the blade runs on a
/// little further than once around.
fn holds(line: &[Point], p: Point) -> bool {
    let back = |q: &Point| q.distance(line[0]) < 1.5 * UNIT_MM;
    let end = line.iter().rposition(back).unwrap();
    let line = &line[..=end];
    let mut inside = false;
    for w in line.windows(2) {
        let (a, b) = (w[0], w[1]);
        if (a.y > p.y) != (b.y > p.y) && p.x < a.x + (p.y - a.y) / (b.y - a.y) * (b.x - a.x) {
            inside = !inside;
        }
    }
    inside
}

/// Holds the file at `path` against the design of `shop`: every object is cut
/// once where it lies, and no two are nearer than `spacing`. Gives its lines.
fn check(shop: &Shop, path: &Path, spacing: f64) -> Vec<Vec<Point>> {
    let lines = lines_in(path);
    let boxes: Vec<Rect> = all(shop).iter().map(|id| at(&shop.s, *id)).collect();
    // Where the job puts the corner of the design.
    let corner = |all: &[Rect]| {
        let all = all.iter().copied().reduce(|a, b| a.union(b)).unwrap();
        all.origin()
    };
    let there: Vec<Rect> = lines.iter().map(|l| bounds(l)).collect();
    // The same line again, whichever way round, has the same box.
    for (n, a) in there.iter().enumerate() {
        let again = |b: &Rect| {
            let off = [a.x0 - b.x0, a.y0 - b.y0, a.x1 - b.x1, a.y1 - b.y1];
            off.iter().all(|d| d.abs() < 1.5 * UNIT_MM)
        };
        assert!(!there[..n].iter().any(again), "{a:?} is cut twice");
    }
    let by: Vec2 = corner(&there) - corner(&boxes);
    // The lines of each object: an outer one fills its box, the others lie in
    // that one.
    let same = |o: &Rect, b: &Rect| {
        let o = *o + by;
        let off = [o.x0 - b.x0, o.y0 - b.y0, o.x1 - b.x1, o.y1 - b.y1];
        off.iter().all(|d| d.abs() < ROUNDED_MM)
    };
    let outer = |o: &Rect| {
        there
            .iter()
            .position(|b| same(o, b))
            .expect("one is missing")
    };
    let outer: Vec<usize> = boxes.iter().map(outer).collect();
    let mut pieces: Vec<Vec<&[Point]>> = outer.iter().map(|n| vec![&lines[*n][..]]).collect();
    for (n, line) in lines.iter().enumerate().filter(|(n, _)| !outer.contains(n)) {
        let own = pieces.iter_mut().find(|p| holds(p[0], line[0]));
        own.unwrap_or_else(|| panic!("{:?} is of no object", there[n]))
            .push(line);
    }
    for (n, a) in pieces.iter().enumerate() {
        for b in &pieces[n + 1..] {
            for (a, b) in a.iter().flat_map(|a| b.iter().map(move |b| (*a, *b))) {
                let gap = apart(a, b);
                assert!(gap >= spacing - ROUNDED_MM, "{gap} mm");
                assert!(!holds(a, b[0]) && !holds(b, a[0]), "one in the other");
            }
        }
    }
    lines
}

/// Opens the stickers, `factor` as large, for the machine and sheet of `shop`.
fn open(shop: &mut Shop, preset: &str, media: &str, factor: f64) {
    shop.run("project.open", json!({ "path": stickers() }));
    shop.run("job.set_plotter", json!({ "id": preset }));
    shop.run("job.set_media", json!({ "id": media }));
    shop.run("job.set_material", json!({ "id": VINYL }));
    values(shop, 1);
    let ids = all(shop);
    assert_eq!(ids.len(), 24);
    let each = json!({ "ids": ids, "factor": factor });
    shop.run("object.scale", each);
}

/// Arranges the stickers by shape, `spacing` apart, once or as a group.
fn arrange(shop: &mut Shop, once: bool, spacing: f64, frame: Value) {
    let mut p =
        json!({ "ids": all(shop), "spacing_mm": spacing, "fit": "shapes", "allow_turning": true });
    let done = match once {
        true => shop.run("arrange.auto", p),
        false => {
            p["frame"] = frame;
            shop.run("group.auto_arrange", p)
        }
    };
    assert_eq!(done["fit_used"], "shapes", "{done}");
    for left in ["did_not_fit", "overflow"] {
        assert!(done[left].as_array().is_none_or(Vec::is_empty), "{done}");
    }
}

#[test]
fn stickers_beside_an_earlier_cut_are_all_in_the_file() {
    let mut shop = Shop::new(MAT);
    shop.s
        .use_transports(Box::new(crate::stored_jobs::Ends::default()));
    values(&mut shop, 1);
    shop.shape(
        "earlier",
        [20.0, 20.0, 120.0, 90.0],
        &cee(120.0, 90.0, 15.0),
    );
    let save = |shop: &mut Shop, name: &str| {
        let path = shop.d.out.path().join(name);
        shop.run("job.save_file", json!({ "path": path }));
        path
    };
    let earlier = save(&mut shop, "earlier.gpgl");
    let earlier = lines_in(&earlier);
    on(&mut shop.s);
    crate::earlier::cut(&mut shop.s);
    for (once, spacing) in [(true, 3.0), (false, 2.0)] {
        open(&mut shop, "silhouette-cameo-2", MAT, 0.6);
        read(&mut shop.s);
        let distance = crate::earlier::now(&shop.s).distance_mm;
        let frame = json!({ "x": 5.0, "y": 5.0, "w": 290.0, "h": 290.0 });
        arrange(&mut shop, once, spacing, frame);
        let path = save(&mut shop, &format!("stickers-{once}.gpgl"));
        let lines = check(&shop, &path, spacing);
        for line in &lines {
            for cut in &earlier {
                let gap = apart(line, cut);
                assert!(
                    gap >= distance - ROUNDED_MM,
                    "{gap} mm from the earlier cut"
                );
                assert!(!holds(cut, line[0]) && !holds(line, cut[0]));
            }
        }
    }
}

#[test]
fn stickers_on_a_roll_are_all_in_the_file() {
    const FILE: &str = "file-output-gpgl-cameo2";
    let d = dirs();
    let s = session(&d);
    let mut shop = Shop::on(d, s, FILE, ROLL);
    let file = shop.s.machines.file_output(&shop.s.profiles).unwrap();
    let file = file.id.clone();
    shop.s.use_transports(Box::new(DeviceTransports));
    for (once, spacing) in [(true, 2.0), (false, 4.0)] {
        open(&mut shop, FILE, ROLL, 1.0);
        let frame = json!({ "x": 5.0, "y": 5.0, "w": 280.0, "h": 400.0 });
        arrange(&mut shop, once, spacing, frame);
        let name = format!("stickers-{once}");
        let what = json!({ "machine_id": file, "name": name });
        shop.run("job.send", what);
        let folder = std::fs::read_dir(shop.d.out.path()).unwrap();
        let mut files = folder.map(|f| f.unwrap().path());
        let of_it = |p: &PathBuf| {
            let own = p.file_name().unwrap().to_string_lossy().starts_with(&name);
            own && p.extension().is_some_and(|e| e == "gpgl")
        };
        let path = files.find(of_it).expect("a file");
        check(&shop, &path, spacing);
    }
}
