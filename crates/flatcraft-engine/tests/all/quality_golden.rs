//! Task 16: the golden quality suite. The test pattern of
//! `tools.test_patterns` with every test, 280 mm wide, cut by a host compensated plotter (the File
//! Output preset with `Host { offset_mm = 0.3, pivot_threshold_deg = 0 }`
//! and a 0.3 mm blade), simulated through the engine's own three steps
//! (`simulate::snapshot`, `compute`) in float and on the device grid, and
//! measured per pattern group (the `<g id>` label of each path).
//!
//! - Float (the algorithm alone, planned and simulated without rounding):
//!   every group within `ALGORITHM_LIMIT_MM`.
//! - Device (planned for and snapped to the device units, what is sent):
//!   every group within `DEVICE_LIMIT_MM`, with every strategy.
//! - Upstream: the intended path against the source shapes, and the
//!   device cut against the source shapes end to end.
//!
//! Run with `--nocapture` for the tables; `task-16-report.md` holds them.

use std::collections::BTreeMap;
use std::sync::Arc;

use flatcraft_core::document::CutStrategy;
use flatcraft_device::ProfileStore;
use flatcraft_engine::bench::SHEET_TESTS;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use flatcraft_engine::simulate::{self, STRATEGIES, SimGrid, SimMode, SimRun, strategy_name};
use flatcraft_path::ToolpathKind;
use flatcraft_sim::{
    ALGORITHM_LIMIT_MM, DEVICE_LIMIT_MM, END_TO_END_LIMIT_MM, PathMetrics, SimResult, source,
};
use kurbo::{BezPath, Point};
use serde_json::{Value, json};

/// The extra the upstream error may have over the flatten tolerance: the
/// booleans of the cut geometry (at most t/2) and the joins.
const UPSTREAM_EXTRA_MM: f64 = 0.005;

/// The pattern groups with corners (turns of 30 deg and more).
fn is_corner_group(label: &str) -> bool {
    [
        "flatcraft-sheet-1-peel",
        "flatcraft-sheet-2-offset",
        "flatcraft-sheet-4-f",
        "flatcraft-sheet-7-overcut-0",
        "flatcraft-sheet-7-overcut-material",
    ]
    .contains(&label)
        || label.starts_with("flatcraft-sheet-6-tip-")
}

struct Sheet {
    _config: tempfile::TempDir,
    _out: tempfile::TempDir,
    session: Session,
}

/// The test sheet on a user plotter that inherits File Output with
/// `knife` compensation and a blade of `blade` mm.
fn sheet(knife: &str, blade: f64) -> Sheet {
    let config = tempfile::tempdir().unwrap();
    let out = tempfile::tempdir().unwrap();
    let plotters = config.path().join("plotters");
    std::fs::create_dir_all(&plotters).unwrap();
    std::fs::write(
        plotters.join("golden.toml"),
        format!(
            "id = \"golden\"\nname = \"golden\"\ninherits = \"file-output-gpgl-cameo2\"\nknife_compensation = {knife}\nblade_offset_mm = {blade:?}\n"
        ),
    )
    .unwrap();
    let profiles = ProfileStore::load(config.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(out.path().to_path_buf()))
        .save(config.path())
        .unwrap();
    let prefs = Preferences::default();
    let mut session = Session::new(profiles, prefs, false, config.path().to_path_buf());
    run(&mut session, "job.set_plotter", json!({ "id": "golden" }));
    run(
        &mut session,
        "tools.test_patterns",
        json!({ "tests": SHEET_TESTS, "width_mm": 280 }),
    );
    Sheet {
        _config: config,
        _out: out,
        session,
    }
}

fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}

const HOST: &str = "{ Host = { offset_mm = 0.3, pivot_threshold_deg = 0.0 } }";
const NONE: &str = "\"None\"";

/// One simulation of the sheet, with what the groups need.
struct Golden {
    run: Arc<SimRun>,
    /// The pattern group of each simulated toolpath.
    group: Vec<String>,
    /// The source shapes of each group, in mat mm.
    source: BTreeMap<String, Vec<BezPath>>,
    flatten_tolerance_mm: f64,
}

impl Golden {
    fn result(&self) -> &SimResult {
        self.run.result.as_ref().expect("simulated")
    }

    /// The simulated toolpaths (the ones the trace indexes).
    fn toolpaths(&self) -> Vec<flatcraft_path::Toolpath> {
        self.run
            .plan_index
            .iter()
            .map(|&i| self.run.job.plan.toolpaths[i].clone())
            .collect()
    }
}

fn simulate_sheet(s: &Session, strategy: Option<CutStrategy>, grid: SimGrid) -> Golden {
    let input = simulate::snapshot(s, strategy, grid).unwrap();
    let job_input = input.input.clone();
    let run = Arc::new(simulate::compute(input).unwrap());
    let cut = job_input.cut_geometry();
    let group = run
        .plan_index
        .iter()
        .map(|&i| {
            let t = &run.job.plan.toolpaths[i];
            cut.pieces(t.source.object)[t.source.path_index]
                .label
                .clone()
                .unwrap_or_default()
        })
        .collect();
    let mut source: BTreeMap<String, Vec<BezPath>> = BTreeMap::new();
    for o in &job_input.objects {
        let affine = o.transform.affine(o.local_bounds);
        for g in o.geometry.iter() {
            source
                .entry(g.label.clone().unwrap_or_default())
                .or_default()
                .push(affine * g.path.clone());
        }
    }
    Golden {
        run,
        group,
        source,
        flatten_tolerance_mm: job_input.plotter.flatten_tolerance_mm,
    }
}

/// The worst values of one pattern group.
#[derive(Debug, Default, Clone, Copy)]
struct Worst {
    /// The larger of the two-sided Hausdorff distance and the
    /// correspondence deviation (Task 10's `deviation`).
    deviation: f64,
    corner: f64,
    span_frechet: f64,
    start: f64,
    closure_gap: f64,
    uncut: f64,
    pushed: usize,
    paths: usize,
}

impl Worst {
    fn add(&mut self, m: &PathMetrics) {
        self.deviation = self
            .deviation
            .max(m.hausdorff_mm)
            .max(m.max_correspondence_mm);
        self.corner = self.corner.max(m.max_corner_deviation_mm);
        self.span_frechet = self.span_frechet.max(m.max_span_frechet_mm);
        self.start = self.start.max(m.max_start_deviation_mm);
        self.closure_gap = self.closure_gap.max(m.closure_gap_mm.unwrap_or(0.0));
        self.uncut += m.uncut_mm;
        self.pushed += m.pushed;
        self.paths += 1;
    }

    /// The limited values, as (name, value).
    fn limited(&self) -> [(&'static str, f64); 5] {
        [
            ("deviation", self.deviation),
            ("corner", self.corner),
            ("span frechet", self.span_frechet),
            ("start", self.start),
            ("closure gap", self.closure_gap),
        ]
    }
}

/// The worst values of each pattern group, over the `Cut` toolpaths.
fn by_group(g: &Golden) -> BTreeMap<String, Worst> {
    let toolpaths = g.toolpaths();
    let mut out: BTreeMap<String, Worst> = BTreeMap::new();
    for m in &g.result().metrics.per_path {
        if toolpaths[m.toolpath].kind != ToolpathKind::Cut {
            continue;
        }
        out.entry(g.group[m.toolpath].clone()).or_default().add(m);
    }
    out
}

fn mm(v: f64) -> String {
    format!("{v:.4}")
}

/// The tables are printed on purpose: with `--nocapture` this file is
/// the quality report (docs and reviews quote it); a normal run hides them.
fn table_header(cols: &[&str]) {
    println!();
    println!("| {} |", cols.join(" | "));
    println!(
        "|{}|",
        cols.iter().map(|_| "---").collect::<Vec<_>>().join("|")
    );
}

fn row(cells: &[String]) {
    println!("| {} |", cells.join(" | "));
}

/// Prints the group table of `g` and returns every value over `limit`,
/// every uncut length, push and cut into kept material.
fn check_groups(what: &str, g: &Golden, limit: f64) -> Vec<String> {
    table_header(&[
        "group",
        "paths",
        "deviation",
        "corner",
        "span frechet",
        "start",
        "closure gap",
        "uncut",
        "pushed",
    ]);
    let groups = by_group(g);
    let mut fails = Vec::new();
    for (label, w) in &groups {
        row(&[
            label.clone(),
            w.paths.to_string(),
            mm(w.deviation),
            mm(w.corner),
            mm(w.span_frechet),
            mm(w.start),
            mm(w.closure_gap),
            mm(w.uncut),
            w.pushed.to_string(),
        ]);
        for (name, v) in w.limited() {
            if v > limit {
                fails.push(format!("{what} {label}: {name} {v:.5} > {limit}"));
            }
        }
        if w.uncut != 0.0 {
            fails.push(format!("{what} {label}: uncut {}", w.uncut));
        }
        if w.pushed != 0 {
            fails.push(format!("{what} {label}: pushed {}", w.pushed));
        }
    }
    let m = &g.result().metrics;
    println!(
        "\n{what}: max into kept {}, uncut {}, pushed {}, score {:.1}",
        m.max_into_kept_mm, m.uncut_mm, m.pushed, m.score
    );
    if m.max_into_kept_mm != 0.0 {
        fails.push(format!("{what}: into kept {}", m.max_into_kept_mm));
    }
    if m.uncut_mm != 0.0 {
        fails.push(format!("{what}: uncut {}", m.uncut_mm));
    }
    if m.pushed != 0 {
        fails.push(format!("{what}: pushed {}", m.pushed));
    }
    // Every group of the sheet is there.
    for label in g.source.keys() {
        if !groups.contains_key(label) {
            fails.push(format!("{what}: group {label} was not cut"));
        }
    }
    fails
}

/// The pattern's groups: the distinct `<g id>` labels of its SVG
/// (`patterns::pattern_svg`), one per test part and one per number.
fn groups(s: &Session) -> usize {
    let p = s
        .doc()
        .document
        .objects
        .iter()
        .find_map(|o| o.test_pattern.clone())
        .expect("a test pattern");
    let (svg, _) = flatcraft_engine::patterns::pattern_svg(&p);
    svg.split(r#"<g id=""#)
        .skip(1)
        .filter_map(|rest| rest.split('"').next())
        .collect::<std::collections::BTreeSet<_>>()
        .len()
}

#[test]
fn test_sheet_meets_algorithm_limit() {
    let s = sheet(HOST, 0.3);
    let g = simulate_sheet(&s.session, None, SimGrid::Float);
    assert_eq!(g.run.mode, SimMode::Host);
    assert_eq!(g.source.len(), groups(&s.session), "{:?}", g.source.keys());
    // The float run plans in floats: points off the device grid, so it
    // measures the algorithm and not the rounding.
    let media = s
        .session
        .profiles
        .plotter("golden")
        .unwrap()
        .media_or_first(&s.session.doc().document.job.media_id)
        .unwrap()
        .0
        .clone();
    let grid = simulate::device_grid(&s.session.profiles.plotter("golden").unwrap(), &media);
    let off_grid = g.toolpaths().iter().flat_map(|t| t.runs()).any(|r| {
        r.points.iter().any(|&q| {
            let (u, v) = (grid.to_units(q), grid.rounded_units(q));
            (u.x - v.x).abs() > 1e-6 || (u.y - v.y).abs() > 1e-6
        })
    });
    assert!(off_grid, "the float run was planned for the device grid");
    let fails = check_groups("float", &g, ALGORITHM_LIMIT_MM);
    assert!(fails.is_empty(), "STOP: {fails:#?}");
}

#[test]
fn test_sheet_meets_device_limit() {
    let s = sheet(HOST, 0.3);
    let g = simulate_sheet(&s.session, None, SimGrid::Device);
    assert_eq!(g.source.len(), groups(&s.session));
    let fails = check_groups("device", &g, DEVICE_LIMIT_MM);
    assert!(fails.is_empty(), "STOP: {fails:#?}");
}

#[test]
fn every_strategy_meets_device_limit() {
    let s = sheet(HOST, 0.3);
    let mut fails = Vec::new();
    for strategy in STRATEGIES {
        let g = simulate_sheet(&s.session, Some(strategy), SimGrid::Device);
        assert_eq!(g.run.strategy, strategy);
        println!("\nstrategy {}", strategy_name(strategy));
        fails.extend(check_groups(strategy_name(strategy), &g, DEVICE_LIMIT_MM));
    }
    assert!(fails.is_empty(), "STOP: {fails:#?}");
}

/// The upstream error: the intended path (the first lap of each `Cut`
/// toolpath, without overcut) against the source shapes flattened at
/// 1e-4 mm, both ways, within the flatten tolerance plus
/// [`UPSTREAM_EXTRA_MM`]. Then the device cut against the source shapes,
/// both ways (Task 10's check), within `END_TO_END_LIMIT_MM`, and the
/// device deviation plus the upstream error within it too.
#[test]
fn upstream_error_fits_the_end_to_end_budget() {
    let s = sheet(HOST, 0.3);
    let g = simulate_sheet(&s.session, None, SimGrid::Device);
    let toolpaths = g.toolpaths();
    let device = by_group(&g);
    let upstream_limit = g.flatten_tolerance_mm + UPSTREAM_EXTRA_MM;
    table_header(&[
        "group",
        "upstream: intended to source",
        "upstream: source to intended",
        "device deviation",
        "device + upstream",
        "end to end: cut to source",
        "end to end: source to cut",
    ]);
    let mut fails = Vec::new();
    for (label, paths) in &g.source {
        let src = source::source_segments(paths);
        let of = |i: usize| g.group[i] == *label && toolpaths[i].kind == ToolpathKind::Cut;
        let intended: Vec<(Point, Point)> = (0..toolpaths.len())
            .filter(|&i| of(i) && toolpaths[i].pass == 1)
            .flat_map(|i| source::polyline_segments(toolpaths[i].lap()).collect::<Vec<_>>())
            .collect();
        let (up_over, up_under) = source::two_sided(&src, &intended);
        let upstream = up_over.max(up_under);
        let dev = device.get(label).map_or(f64::INFINITY, |w| w.deviation);
        let moves = source::cut_moves_where(&toolpaths, &g.result().trace, of);
        let (over, under) = source::two_sided(&src, &moves);
        row(&[
            label.clone(),
            mm(up_over),
            mm(up_under),
            mm(dev),
            mm(dev + upstream),
            mm(over),
            mm(under),
        ]);
        if upstream > upstream_limit {
            fails.push(format!(
                "{label}: upstream {upstream:.5} > {upstream_limit}"
            ));
        }
        if over.max(under) > END_TO_END_LIMIT_MM {
            fails.push(format!(
                "{label}: end to end {:.5} > {END_TO_END_LIMIT_MM}",
                over.max(under)
            ));
        }
        if dev + upstream > END_TO_END_LIMIT_MM {
            fails.push(format!(
                "{label}: device + upstream {:.5} > {END_TO_END_LIMIT_MM}",
                dev + upstream
            ));
        }
    }
    assert!(fails.is_empty(), "STOP: {fails:#?}");
}

/// Host compensation against none at all (a knife on a plotter set to
/// "None", so the tip trails 0.3 mm around every corner): on every corner
/// group the host corner deviation is at most a fifth of the other's.
#[test]
fn host_beats_uncompensated_on_every_corner_pattern() {
    let host = sheet(HOST, 0.3);
    let none = sheet(NONE, 0.3);
    let h = by_group(&simulate_sheet(&host.session, None, SimGrid::Device));
    let n_run = simulate_sheet(&none.session, None, SimGrid::Device);
    assert_eq!(n_run.run.mode, SimMode::Pen);
    let n = by_group(&n_run);
    table_header(&["group", "host corner", "none corner", "ratio"]);
    let mut corner_groups = 0;
    for (label, hw) in &h {
        if !is_corner_group(label) {
            continue;
        }
        corner_groups += 1;
        let nw = n[label];
        row(&[
            label.clone(),
            mm(hw.corner),
            mm(nw.corner),
            format!("{:.3}", hw.corner / nw.corner),
        ]);
        assert!(
            nw.corner > 0.0,
            "{label}: no corner deviation without compensation"
        );
        assert!(
            hw.corner <= nw.corner / 5.0,
            "{label}: host {} vs none {}",
            hw.corner,
            nw.corner
        );
    }
    assert_eq!(
        corner_groups,
        5 + flatcraft_engine::patterns::TIP_ANGLES.len()
    );
}

/// Report only (R4): the sheet planned for 0.3 mm, cut by a blade of
/// 0.27, 0.3 and 0.33 mm (the real d 10 % off either way).
#[test]
fn offset_sensitivity_table() {
    table_header(&[
        "group",
        "real d",
        "float deviation",
        "float corner",
        "float start",
        "device deviation",
        "device corner",
        "pushed (device)",
    ]);
    struct Real {
        d: f64,
        float: BTreeMap<String, Worst>,
        device: BTreeMap<String, Worst>,
        float_kept: f64,
        device_kept: f64,
    }
    let runs: Vec<Real> = [0.27, 0.3, 0.33]
        .into_iter()
        .map(|d| {
            let s = sheet(HOST, d);
            let f = simulate_sheet(&s.session, None, SimGrid::Float);
            let g = simulate_sheet(&s.session, None, SimGrid::Device);
            Real {
                d,
                float: by_group(&f),
                device: by_group(&g),
                float_kept: f.result().metrics.max_into_kept_mm,
                device_kept: g.result().metrics.max_into_kept_mm,
            }
        })
        .collect();
    for label in runs[0].float.keys() {
        for r in &runs {
            let (f, d) = (r.float[label], r.device[label]);
            row(&[
                label.clone(),
                format!("{}", r.d),
                mm(f.deviation),
                mm(f.corner),
                mm(f.start),
                mm(d.deviation),
                mm(d.corner),
                d.pushed.to_string(),
            ]);
        }
    }
    println!();
    for r in &runs {
        println!(
            "real d {}: max into kept {} (float), {} (device)",
            r.d, r.float_kept, r.device_kept
        );
    }
}

/// Every object of `s` set to `mode`, and the flaws of every cut piece
/// (`source::outline_flaws`): zero-area spurs, edges with fill on both
/// sides (an edge cut twice) and back-and-forth segments.
fn cross_object_flaws(s: &mut Session, mode: &str) -> Vec<String> {
    let ids: Vec<u64> = s.doc().document.objects.iter().map(|o| o.id.0).collect();
    run(
        s,
        "object.set_cut_options",
        json!({ "ids": ids, "mode": mode }),
    );
    let g = s.cut_geometry().unwrap();
    let paths: Vec<BezPath> = s
        .doc()
        .document
        .objects
        .iter()
        .flat_map(|o| g.pieces(o.id))
        .map(|p| p.path.clone())
        .collect();
    assert!(!paths.is_empty(), "{mode}: nothing is cut");
    let mut flaws = source::outline_flaws(&paths);
    // What is kept of a visible outline (its region, read by the plan for
    // weeding) holds no slit or spur either: each object on its own.
    for (id, region) in &g.regions {
        let rings: Vec<BezPath> = region
            .iter()
            .filter(|c| c.len() >= 3)
            .map(|c| {
                let mut p = BezPath::new();
                p.move_to((c[0][0], c[0][1]));
                for q in &c[1..] {
                    p.line_to((q[0], q[1]));
                }
                p.close_path();
                p
            })
            .collect();
        flaws.extend(
            source::outline_flaws(&rings)
                .into_iter()
                .map(|f| format!("region of {}: {f}", id.0)),
        );
    }
    flaws
}

/// A rectangle: x, y, width, height.
type Rect4 = (f64, f64, f64, f64);

/// Filled rectangles (x, y, w, h), each imported as its own object, so
/// edges carry the f32 noise of the import as they do for a person.
fn rect_case(rects: &[Rect4]) -> Sheet {
    let shapes: Vec<String> = rects
        .iter()
        .map(|(x, y, w, h)| format!(r#"<rect x="{x}" y="{y}" width="{w}" height="{h}"/>"#))
        .collect();
    svg_case(&shapes)
}

/// Filled SVG shapes (one element each), each imported as its own object.
fn svg_case(shapes: &[String]) -> Sheet {
    let mut s = sheet(HOST, 0.3);
    let ids: Vec<u64> = s
        .session
        .doc()
        .document
        .objects
        .iter()
        .map(|o| o.id.0)
        .collect();
    run(&mut s.session, "object.delete", json!({ "ids": ids }));
    for (k, shape) in shapes.iter().enumerate() {
        let svg = format!(
            r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200">{shape}</svg>"#
        );
        run(
            &mut s.session,
            "object.import_svg",
            json!({ "svg": svg, "name": format!("s{k}") }),
        );
    }
    s
}

/// A path of a 20 mm square at (40, 40) with a V-notch from its top edge,
/// 10 mm deep and `deg` wide at the tip, each side made of 100 short
/// segments.
fn notch_path(deg: f64) -> String {
    let half = 10.0 * (deg.to_radians() / 2.0).tan();
    let mut d = String::from("M40,40 L60,40 L60,60");
    for k in 0..=100 {
        let f = f64::from(k) / 100.0;
        d += &format!(" L{},{}", 50.0 + half * (1.0 - f), 60.0 - 10.0 * f);
    }
    for k in 1..=100 {
        let f = f64::from(k) / 100.0;
        d += &format!(" L{},{}", 50.0 - half * f, 50.0 + 10.0 * f);
    }
    format!(r#"<path d="{d} L40,60 Z"/>"#)
}

/// Task 20c: no merged or visible outline result has a zero-area spur, an
/// edge with fill on both sides or a back-and-forth segment, over the
/// test sheet and the touching cases: edges that touch exactly, edges
/// 0.005 mm apart (within the join tolerance), a T-junction, a corner on
/// a corner, an object resting on another's edge, squares touching along
/// slanted edges, curves that overlap, rest on an edge or touch, and the
/// narrow notch and cusp of a single object.
#[test]
fn no_cross_object_result_has_zero_area_spurs() {
    let mut fails = Vec::new();
    for mode in ["merged_outline", "visible_outline"] {
        let mut s = sheet(HOST, 0.3);
        // A test pattern is always cut with All lines: its paths as a plain
        // object, so the weld sees the same shapes.
        for o in &mut s.session.doc_mut().document.objects {
            o.test_pattern = None;
        }
        for f in cross_object_flaws(&mut s.session, mode) {
            fails.push(format!("test sheet, {mode}: {f}"));
        }
    }
    let cases: [(&str, &[Rect4]); 6] = [
        (
            "touching",
            &[(20.0, 20.0, 50.0, 50.0), (70.0, 20.0, 50.0, 50.0)],
        ),
        (
            "touching with a bridge (20b)",
            &[
                (20.0, 20.0, 50.0, 50.0),
                (45.0, 45.0, 50.0, 50.0),
                (70.0, 20.0, 50.0, 50.0),
            ],
        ),
        (
            "near-touching",
            &[(20.0, 20.0, 50.0, 50.0), (70.005, 20.0, 50.0, 50.0)],
        ),
        (
            "T-junction",
            &[(20.0, 20.0, 60.0, 10.0), (45.0, 30.0, 10.0, 30.0)],
        ),
        (
            "corner on corner",
            &[(20.0, 20.0, 30.0, 30.0), (50.0, 50.0, 30.0, 30.0)],
        ),
        (
            "resting on an edge",
            &[
                (20.0, 20.0, 50.0, 50.0),
                (30.0, 70.0, 30.0, 30.0),
                (70.0, 20.0, 50.0, 50.0),
            ],
        ),
    ];
    for (name, rects) in cases {
        for mode in ["merged_outline", "visible_outline"] {
            let mut s = rect_case(rects);
            for f in cross_object_flaws(&mut s.session, mode) {
                fails.push(format!("{name}, {mode}: {f}"));
            }
        }
    }
    // Slanted and curved edges that meet, and the narrow shapes of a
    // single object (a notch, a cusp) that stay as they are.
    let rotated = |deg: f64| {
        vec![
            format!(
                r#"<rect x="60" y="60" width="20" height="20" transform="rotate({deg} 80 80)"/>"#
            ),
            format!(
                r#"<rect x="80" y="65" width="20" height="20" transform="rotate({deg} 80 80)"/>"#
            ),
        ]
    };
    let circle = |cx: f64, cy: f64| format!(r#"<circle cx="{cx}" cy="{cy}" r="10"/>"#);
    let shapes: Vec<(&str, Vec<String>)> = vec![
        ("touching, rotated 7 deg", rotated(7.0)),
        ("touching, rotated 30 deg", rotated(30.0)),
        (
            "circles overlapping 0.01 mm",
            vec![circle(60.0, 60.0), circle(79.99, 60.0)],
        ),
        (
            "circle resting on an edge",
            vec![
                r#"<rect x="40" y="70" width="40" height="20"/>"#.into(),
                circle(60.0, 60.0),
            ],
        ),
        (
            "tangent circles",
            vec![circle(60.0, 60.0), circle(80.0, 60.0)],
        ),
        ("V-notch 2 deg", vec![notch_path(2.0)]),
        ("V-notch 4 deg", vec![notch_path(4.0)]),
        (
            "cusp",
            vec![r#"<path d="M50,30 A10,10 0 0,1 48,36 L52,36 A10,10 0 0,1 50,30 Z"/>"#.into()],
        ),
    ];
    for (name, shapes) in &shapes {
        for mode in ["merged_outline", "visible_outline"] {
            let mut s = svg_case(shapes);
            for f in cross_object_flaws(&mut s.session, mode) {
                fails.push(format!("{name}, {mode}: {f}"));
            }
        }
    }
    assert!(fails.is_empty(), "{fails:#?}");
}
