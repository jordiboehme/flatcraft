//! Job builders for the Cameo 2 corner-speed bench tests T1 to T8 of
//! `docs/protocol/research/corner-speed-cutters.md` section 6.1.
//!
//! This is a research tool, not part of the app. It lives under `tests/` so
//! the normal test suite checks every job (`tests/bench_jobs.rs`), and the
//! example `examples/cameo_bench.rs` includes this same file with `#[path]`
//! to send the jobs. The library itself does not change.
//!
//! Clean-room: written only from `docs/protocol/gpgl.md` (sections 2, 3
//! and 9), `docs/protocol/driving.md` and section 6.1 of the research file.
//!
//! Coordinates are mm on the physical 12 x 12 inch mat, measured from its
//! top-left corner (device `0,0`, no grid origin), sent as
//! `round(mm * 20)` in `y,x` order. Every point is absolute and rounded
//! once.

#![allow(dead_code)]

use std::fmt::Write as _;

/// A point on the mat in mm: `(x, y)`, x across the carriage, y down the mat.
pub type Mm = (f64, f64);

/// The pen (no firmware offset, `FC0`) or the blade (`FC18`).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tool {
    Pen,
    Blade,
}

impl Tool {
    pub fn fc(self) -> u8 {
        match self {
            Tool::Pen => 0,
            Tool::Blade => 18,
        }
    }

    /// The force when neither the test nor `--force` gives one.
    pub fn default_force(self) -> u8 {
        match self {
            Tool::Pen => PEN_FORCE,
            Tool::Blade => BLADE_FORCE,
        }
    }

    pub fn name(self) -> &'static str {
        match self {
            Tool::Pen => "pen",
            Tool::Blade => "blade",
        }
    }
}

/// Low, so the pen only touches the paper.
pub const PEN_FORCE: u8 = 10;
/// A middle value for vinyl; raise it with `--force` for cardstock.
pub const BLADE_FORCE: u8 = 10;
/// The speed of T8, which section 6.1 does not fix.
pub const T8_SPEED: u8 = 5;

/// The mat: 12 x 12 inch = 304.8 mm = 6096 units.
const MAT_UNITS: u32 = 6096;
/// Every point lies in this range on both axes (mm).
pub const MIN_MM: f64 = 10.0;
pub const MAX_MM: f64 = 290.0;
/// At most this many points in one `D`.
pub const D_MAX: usize = 16;

const SPEED: [u8; 2] = [1, 10];
const FORCE: [u8; 2] = [1, 33];
const FC_MAX: u8 = 100;

/// The command line options that change a job.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct Options {
    pub tool: Option<Tool>,
    pub force: Option<u8>,
}

/// The values of the job header (gpgl.md section 9, rows 2 to 4).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Header {
    pub speed: u8,
    pub force: u8,
    pub fc: u8,
}

/// One command after the header.
#[derive(Debug, Clone, PartialEq)]
pub enum Cmd {
    /// `!<s>` in the middle of the job.
    Speed(u8),
    /// `FX<f>` in the middle of the job.
    Force(u8),
    /// `M`: tool up, move to the point.
    Move(Mm),
    /// `D`: tool down, through these points (1 to 16).
    Draw(Vec<Mm>),
}

/// The part of the mat a job cuts in (mm). No two jobs share any of it.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Area {
    pub x0: f64,
    pub x1: f64,
    pub y0: f64,
    pub y1: f64,
}

impl Area {
    pub fn describe(&self) -> String {
        format!(
            "y {} to {} mm, x {} to {} mm",
            self.y0, self.y1, self.x0, self.x1
        )
    }
}

/// One bench job as `list` shows it.
#[derive(Debug, Clone, Copy)]
pub struct Spec {
    pub name: &'static str,
    /// The test of section 6.1 it belongs to.
    pub test: &'static str,
    pub summary: &'static str,
    pub default_tool: Tool,
    /// The test fixes the tool: `--tool` is refused.
    pub tool_fixed: bool,
    /// The test fixes the force: `--force` is refused.
    pub force_fixed: bool,
    /// What section 6.1 expects.
    pub expect: &'static str,
    /// What to watch (section 6.1).
    pub watch: &'static str,
    /// The sheet the job goes on: sheet 1 holds T1 to T8, sheet 2 the two
    /// large circles. No two jobs of one sheet share any of its area.
    pub sheet: u8,
    /// The test fixes the FC value whatever the tool is.
    pub fc_fixed: Option<u8>,
}

const fn spec(
    name: &'static str,
    test: &'static str,
    summary: &'static str,
    default_tool: Tool,
    expect: &'static str,
    watch: &'static str,
) -> Spec {
    Spec {
        name,
        test,
        summary,
        default_tool,
        tool_fixed: false,
        force_fixed: false,
        expect,
        watch,
        sheet: 1,
        fc_fixed: None,
    }
}

const fn sheet_3(mut s: Spec) -> Spec {
    s.sheet = 3;
    s
}

const fn with_fc0(mut s: Spec) -> Spec {
    s.fc_fixed = Some(0);
    s
}

const fn sheet_2(mut s: Spec) -> Spec {
    s.sheet = 2;
    s
}

const fn fixed_tool(mut s: Spec) -> Spec {
    s.tool_fixed = true;
    s
}

const fn fixed_force(mut s: Spec) -> Spec {
    s.force_fixed = true;
    s
}

const P: Tool = Tool::Pen;
const B: Tool = Tool::Blade;

const T1_EXPECT: &str = "With a speed change in the job: line 1 about 20 s, line 2 about 2 s. Without: both lines at the first speed.";
const T1_WATCH: &str = "Time of each 200 mm line. For T2 watch line 1: about 2 s means the new speed came one command early.";
const T4_WATCH: &str = "Total time. Dots every 2 mm.";
const T5_WATCH: &str =
    "Corner shape with a loupe: sharp, rounded, torn, swivel mark in the wrong place.";
const T6_WATCH: &str =
    "Time per circle, stutter (sound, video). Compare with the table in section 5.2.";
const CIRCLE_WATCH: &str = "Listen: the motor pitch follows the speed. Look: the head speed, a stop or ink dot at each change point.";
const T8_WATCH: &str = "Cut depth of each line: scored or cut through.";

/// Every job, in the order of the checklist.
pub const JOBS: &[Spec] = &[
    sheet_2(spec(
        "circle-passes",
        "Circle passes",
        "circle r 60 mm, 8 passes at speeds 1, 10, 3, 8, 5, 10, 1, 10, a ! before each",
        P,
        "Each pass at its own speed: the motor pitch and the head speed change at the start point.",
        CIRCLE_WATCH,
    )),
    sheet_2(spec(
        "circle-quarters",
        "Circle quarters",
        "circle r 60 mm, 2 passes, ! at each quarter point inside the run: 10, 2, 10, 2",
        P,
        "Fast and slow quarters in turn. The in-run version of T3.",
        CIRCLE_WATCH,
    )),
    spec(
        "t1",
        "T1, T2",
        "!1 line at y 20, then !10 line at y 30 (one job)",
        P,
        T1_EXPECT,
        T1_WATCH,
    ),
    spec(
        "t1-ctrl-a-slow",
        "T1 control A",
        "one 200 mm line at !1",
        P,
        "About 20 s.",
        "Time of the line.",
    ),
    spec(
        "t1-ctrl-a-fast",
        "T1 control A",
        "one 200 mm line at !10",
        P,
        "About 2 s.",
        "Time of the line.",
    ),
    spec(
        "t1-ctrl-b",
        "T1 control B",
        "T1 turned round: !10 line first, then !1 line",
        P,
        "With a speed change in the job: line 1 about 2 s, line 2 about 20 s.",
        "Time of each line. Rules out \"first ! wins\" and \"last ! wins\".",
    ),
    spec(
        "t3",
        "T3",
        "!10 half line, !1 inside the D run, second half",
        P,
        "First half about 1 s, second half about 10 s.",
        "Time of each half. Stop, dot or lift click at x = 120.",
    ),
    spec(
        "t3-ctrl",
        "T3 control",
        "the same split line, all at !10",
        P,
        "About 2 s for both halves.",
        "Time of each half. Stop or dot at x = 120.",
    ),
    spec(
        "t4",
        "T4",
        "200 mm line as 100 D of 2 mm, !10 before every D",
        P,
        "About 2 s if a ! costs nothing.",
        T4_WATCH,
    ),
    spec(
        "t4-ctrl-a",
        "T4 control A",
        "the same 100 D without any !",
        P,
        "About 2 s if a command costs nothing.",
        T4_WATCH,
    ),
    spec(
        "t4-ctrl-b",
        "T4 control B",
        "the 200 mm line as one M and one D",
        P,
        "About 2 s.",
        T4_WATCH,
    ),
    spec(
        "t4-ctrl-c",
        "T4 control C",
        "the same 100 points, 16 per D",
        P,
        "About 2 s if a collinear vertex costs nothing.",
        T4_WATCH,
    ),
    fixed_tool(spec(
        "t5-a",
        "T5 (a)",
        "three 20 mm squares at !10, no ! inside",
        B,
        "Clean corners (the reference for FC at speed 10).",
        T5_WATCH,
    )),
    fixed_tool(spec(
        "t5-b",
        "T5 (b)",
        "squares at !10, !2 before each D that ends at a corner, !10 after it",
        B,
        "Corners like t5-ref if FC survives a ! at the corner.",
        T5_WATCH,
    )),
    fixed_tool(spec(
        "t5-c",
        "T5 (c)",
        "squares at !10, an extra point 1 mm before each corner, !2 before the 1 mm D",
        B,
        "Corners like t5-ref if FC survives a ! at the corner.",
        T5_WATCH,
    )),
    fixed_tool(spec(
        "t5-ref",
        "T5 reference",
        "the same squares at plain !2",
        B,
        "Clean corners at speed 2.",
        T5_WATCH,
    )),
    sheet_3(with_fc0(fixed_tool(spec(
        "t5-c-fc0",
        "T5 (c) with FC0",
        "t5-c exactly, but FC0: does the trip to the left edge come from FC18?",
        B,
        "No trip to the left edge if FC18 causes it. Corners rounder (no firmware offset).",
        "Trips of the head to the left edge of the mat, and when they come.",
    )))),
    sheet_3(fixed_tool(spec(
        "t5-c-one",
        "T5 (c) once",
        "one square at !10, FC18, a single !2 / !10 pair at its first corner",
        B,
        "One trip to the left edge if the ! causes it, none if not.",
        "Count the trips of the head to the left edge of the mat.",
    ))),
    spec(
        "t6-r2-s10",
        "T6",
        "circle r 2 mm, 0.01 mm, speed 10",
        P,
        "Section 5.2: the intake keeps up only to about speed 2.",
        T6_WATCH,
    ),
    spec(
        "t6-r2-s3",
        "T6",
        "circle r 2 mm, 0.01 mm, speed 3",
        P,
        "Section 5.2: the intake keeps up only to about speed 2.",
        T6_WATCH,
    ),
    spec(
        "t6-r5-s10",
        "T6",
        "circle r 5 mm, 0.01 mm, speed 10",
        P,
        "Section 5.2: the intake keeps up only to about speed 4.",
        T6_WATCH,
    ),
    spec(
        "t6-r5-s3",
        "T6",
        "circle r 5 mm, 0.01 mm, speed 3",
        P,
        "Section 5.2: the intake keeps up only to about speed 4.",
        T6_WATCH,
    ),
    spec(
        "t6-r20-s10",
        "T6",
        "circle r 20 mm, 0.01 mm, speed 10",
        P,
        "Section 5.2: the intake keeps up only to about speed 8.",
        T6_WATCH,
    ),
    spec(
        "t6-r20-s3",
        "T6",
        "circle r 20 mm, 0.01 mm, speed 3",
        P,
        "Section 5.2: the intake keeps up only to about speed 8.",
        T6_WATCH,
    ),
    spec(
        "t6-r2-s10-tol05",
        "T6",
        "circle r 2 mm, 0.05 mm, speed 10",
        P,
        "Section 5.2: at 0.05 mm the intake keeps up to speed 10 for r 6 mm and more.",
        T6_WATCH,
    ),
    spec(
        "t6-r2-s3-tol05",
        "T6",
        "circle r 2 mm, 0.05 mm, speed 3",
        P,
        "Section 5.2: at 0.05 mm the intake keeps up to speed 10 for r 6 mm and more.",
        T6_WATCH,
    ),
    spec(
        "t6-prefill",
        "T6 pre-fill",
        "250 mm line at !1 (about 25 s), then !10 and the r 2 mm circle",
        P,
        "Line about 25 s. The circle without stutter if the filled buffer helps.",
        "Stutter on the circle, compared with t6-r2-s10.",
    ),
    sheet_3(spec(
        "t6-dense",
        "T6 intake",
        "50 circles r 2 mm at 0.01 mm, speed 10, about 17 KB",
        B,
        "The intake (bytes / 640 per s) takes longer than the cut: stutter if the intake starves the knife.",
        "Stutter or pauses between circles (sound, video), most of all late in the job.",
    )),
    sheet_3(spec(
        "t6-dense-s3",
        "T6 intake",
        "the same 50 circles at speed 3",
        B,
        "Cut and intake take about as long: less or no stutter.",
        "Stutter or pauses between circles (sound, video). Compare with t6-dense.",
    )),
    fixed_force(fixed_tool(spec(
        "t8",
        "T8",
        "blade, FX5 line, then FX20 line",
        B,
        "If FX works in a job: line 1 scored, line 2 deeper.",
        T8_WATCH,
    ))),
    fixed_force(fixed_tool(spec(
        "t8-ctrl",
        "T8 control",
        "blade, FX20 line, then FX5 line",
        B,
        "If FX works in a job: line 1 deeper, line 2 scored.",
        T8_WATCH,
    ))),
];

/// A job ready to check and send.
#[derive(Debug, Clone)]
pub struct BenchJob {
    pub spec: Spec,
    pub bytes: Vec<u8>,
    /// One command per line, ESC shown as `<ESC>`, no ETX.
    pub listing: Vec<String>,
    pub tool: Tool,
    /// The force of the header.
    pub force: u8,
    pub area: Area,
    /// Every `M` and `D` point in mm, in order.
    pub points_mm: Vec<Mm>,
    /// Tool-down time at the provisional 10 mm/s per speed step.
    pub model_s: f64,
    /// The same if only the header speed counts and every later `!` is ignored.
    pub model_first_only_s: f64,
    /// The FC value of the header.
    pub fc: u8,
}

/// The Cameo 2 intake in bytes per second (gpgl.md section 1, bench check B).
pub const INTAKE_BPS: f64 = 640.0;

impl BenchJob {
    /// How long the Cameo 2 takes to take in the whole job at its intake rate.
    pub fn intake_s(&self) -> f64 {
        self.bytes.len() as f64 / INTAKE_BPS
    }

    /// What to load before the job.
    pub fn load(&self) -> String {
        let material = match (self.spec.name, self.tool) {
            (n, Tool::Blade) if n.starts_with("t8") || n.starts_with("t6-dense") => "paper",
            (_, Tool::Blade) => "vinyl or cardstock",
            (_, Tool::Pen) => "paper",
        };
        format!(
            "{} (FC{}, force {}), {} on the 12 x 12 inch mat",
            self.tool.name(),
            self.fc,
            self.force,
            material
        )
    }
}

/// Mat units of one mm value: `round(mm * 20)`, half away from zero.
fn units(mm: f64) -> i64 {
    (mm * 20.0).round() as i64
}

fn check_range(what: &str, v: u8, [lo, hi]: [u8; 2]) -> Result<(), String> {
    if (lo..=hi).contains(&v) {
        Ok(())
    } else {
        Err(format!("{what} {v} is out of range {lo} to {hi}"))
    }
}

fn check_point(p: Mm) -> Result<(), String> {
    let ok = |v: f64| v.is_finite() && (MIN_MM..=MAX_MM).contains(&v);
    if ok(p.0) && ok(p.1) {
        Ok(())
    } else {
        Err(format!(
            "point ({}, {}) mm is outside {MIN_MM} to {MAX_MM} mm",
            p.0, p.1
        ))
    }
}

fn pair(p: Mm) -> String {
    format!("{},{}", units(p.1), units(p.0))
}

/// The emitted bytes and their listing.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Emitted {
    pub bytes: Vec<u8>,
    pub listing: Vec<String>,
}

/// The header of gpgl.md section 9 (rows 1 to 12), `body`, then `H`.
/// Out of range values are an error, never a clamp.
pub fn emit(h: Header, body: &[Cmd]) -> Result<Emitted, String> {
    check_range("speed", h.speed, SPEED)?;
    check_range("force", h.force, FORCE)?;
    if h.fc > FC_MAX {
        return Err(format!("FC {} is out of range 0 to {FC_MAX}", h.fc));
    }
    let mut listing = vec!["<ESC>\\x04".to_string()];
    let mut cmds = vec![
        format!("!{}", h.speed),
        format!("FX{}", h.force),
        format!("FC{}", h.fc),
        "FY1".into(),
        "FN0".into(),
        "TB50,0".into(),
        "\\0,0".into(),
        format!("Z{MAT_UNITS},{MAT_UNITS}"),
        "L0".into(),
        "FE0,0".into(),
        "FF0,0,0".into(),
    ];
    let mut last: Option<(i64, i64)> = None;
    for c in body {
        match c {
            Cmd::Speed(s) => {
                check_range("speed", *s, SPEED)?;
                cmds.push(format!("!{s}"));
            }
            Cmd::Force(f) => {
                check_range("force", *f, FORCE)?;
                cmds.push(format!("FX{f}"));
            }
            Cmd::Move(p) => {
                check_point(*p)?;
                last = Some((units(p.1), units(p.0)));
                cmds.push(format!("M{}", pair(*p)));
            }
            Cmd::Draw(points) => {
                if points.is_empty() || points.len() > D_MAX {
                    return Err(format!("a D with {} points (1 to {D_MAX})", points.len()));
                }
                if last.is_none() {
                    return Err("a D before the first M".into());
                }
                let mut text = String::from("D");
                for (i, p) in points.iter().enumerate() {
                    check_point(*p)?;
                    let u = (units(p.1), units(p.0));
                    if last == Some(u) {
                        return Err(format!("a zero-length step to ({}, {}) mm", p.0, p.1));
                    }
                    last = Some(u);
                    if i > 0 {
                        text.push(',');
                    }
                    text.push_str(&pair(*p));
                }
                cmds.push(text);
            }
        }
    }
    cmds.push("H".into());
    let mut bytes = vec![0x1b, 0x04];
    for c in &cmds {
        bytes.extend_from_slice(c.as_bytes());
        bytes.push(0x03);
    }
    listing.extend(cmds);
    Ok(Emitted { bytes, listing })
}

/// `M` to the first point, then `D` commands of at most 16 points.
fn path(points: &[Mm]) -> Vec<Cmd> {
    let mut out = vec![Cmd::Move(points[0])];
    out.extend(points[1..].chunks(D_MAX).map(|c| Cmd::Draw(c.to_vec())));
    out
}

/// A straight line at height `y` from `x0` to `x1`.
fn line(y: f64, x0: f64, x1: f64) -> Vec<Cmd> {
    path(&[(x0, y), (x1, y)])
}

/// A circle flattened by the chord rule: the segment angle comes from the
/// sagitta `tol` (theta = 2 acos(1 - tol / r)). It starts at the rightmost
/// point and ends there again.
pub fn circle(c: Mm, r: f64, tol: f64) -> Vec<Mm> {
    let theta = 2.0 * (1.0 - tol / r).acos();
    let n = (std::f64::consts::TAU / theta).ceil() as usize;
    let mut pts: Vec<Mm> = (0..n)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            (c.0 + r * a.cos(), c.1 + r * a.sin())
        })
        .collect();
    pts.push(pts[0]);
    pts
}

/// The four corners of a square, clockwise on the mat from the top right,
/// and the middle of its top edge, where the cut starts and ends.
fn square(x0: f64, y0: f64, side: f64) -> (Mm, [Mm; 4]) {
    let (x1, y1) = (x0 + side, y0 + side);
    (
        (x0 + side / 2.0, y0),
        [(x1, y0), (x1, y1), (x0, y1), (x0, y0)],
    )
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum SquareMode {
    Plain,
    /// (b): `!2` before each D that ends at a corner, `!10` after it.
    AtCorner,
    /// (c): an extra point 1 mm before each corner, the 1 mm D between `!2` and `!10`.
    Early,
}

/// One 20 mm square as T5 needs it.
fn t5_square(x0: f64, y0: f64, mode: SquareMode) -> Vec<Cmd> {
    let (start, corners) = square(x0, y0, 20.0);
    if mode == SquareMode::Plain {
        let mut pts = vec![start];
        pts.extend(corners);
        pts.push(start);
        return path(&pts);
    }
    let mut out = vec![Cmd::Move(start)];
    let mut from = start;
    for corner in corners {
        if mode == SquareMode::Early {
            let (dx, dy) = (corner.0 - from.0, corner.1 - from.1);
            let len = dx.hypot(dy);
            let before = (corner.0 - dx / len, corner.1 - dy / len);
            out.push(Cmd::Draw(vec![before]));
        }
        out.push(Cmd::Speed(2));
        out.push(Cmd::Draw(vec![corner]));
        out.push(Cmd::Speed(10));
        from = corner;
    }
    out.push(Cmd::Draw(vec![start]));
    out
}

const T5_X: [f64; 3] = [20.0, 50.0, 80.0];

/// One 20 mm square at !10 with a single `!2` / `!10` pair: around the 1 mm
/// `D` that ends at its first corner. The rest of the square is one `D`.
fn t5_one(x0: f64, y0: f64) -> Vec<Cmd> {
    let (start, corners) = square(x0, y0, 20.0);
    let first = corners[0];
    let (dx, dy) = (first.0 - start.0, first.1 - start.1);
    let len = dx.hypot(dy);
    let before = (first.0 - dx / len, first.1 - dy / len);
    let mut rest = corners[1..].to_vec();
    rest.push(start);
    vec![
        Cmd::Move(start),
        Cmd::Draw(vec![before]),
        Cmd::Speed(2),
        Cmd::Draw(vec![first]),
        Cmd::Speed(10),
        Cmd::Draw(rest),
    ]
}

/// The grid of `t6-dense`: 10 columns and 5 rows of circles r 2 mm, 8 mm apart.
const DENSE_COLS: usize = 10;
const DENSE_ROWS: usize = 5;
const DENSE_PITCH: f64 = 8.0;

fn dense(x0: f64, y0: f64) -> Vec<Cmd> {
    let mut out = Vec::new();
    for row in 0..DENSE_ROWS {
        for col in 0..DENSE_COLS {
            let c = (x0 + DENSE_PITCH * col as f64, y0 + DENSE_PITCH * row as f64);
            out.extend(path(&circle(c, 2.0, 0.01)));
        }
    }
    out
}

fn dense_area(x0: f64, y0: f64) -> Area {
    let w = DENSE_PITCH * (DENSE_COLS - 1) as f64;
    let h = DENSE_PITCH * (DENSE_ROWS - 1) as f64;
    area(x0 - 3.0, x0 + w + 3.0, y0 - 3.0, y0 + h + 3.0)
}

fn t5(y0: f64, mode: SquareMode) -> Vec<Cmd> {
    T5_X.iter().flat_map(|x| t5_square(*x, y0, mode)).collect()
}

/// A 200 mm line from x 20 to x 220 as 100 points 2 mm apart after its start.
fn steps_2mm(y: f64) -> Vec<Mm> {
    (0..=100).map(|i| (20.0 + 2.0 * f64::from(i), y)).collect()
}

/// One D per point after the start, with `speed` before each when given.
fn one_point_per_d(points: &[Mm], speed: Option<u8>) -> Vec<Cmd> {
    let mut out = vec![Cmd::Move(points[0])];
    for p in &points[1..] {
        if let Some(s) = speed {
            out.push(Cmd::Speed(s));
        }
        out.push(Cmd::Draw(vec![*p]));
    }
    out
}

fn area(x0: f64, x1: f64, y0: f64, y1: f64) -> Area {
    Area { x0, x1, y0, y1 }
}

/// The area of lines from x 20 to x 220 at heights `ys`.
fn lines_area(ys: &[f64]) -> Area {
    let lo = ys.iter().copied().fold(f64::MAX, f64::min);
    let hi = ys.iter().copied().fold(f64::MIN, f64::max);
    area(18.0, 222.0, lo - 2.0, hi + 2.0)
}

fn circle_area(c: Mm, r: f64) -> Area {
    area(c.0 - r - 1.0, c.0 + r + 1.0, c.1 - r - 1.0, c.1 + r + 1.0)
}

/// What one job is: header speed, its force when the test fixes it, the
/// body and its area.
struct Plan {
    speed: u8,
    force: Option<u8>,
    body: Vec<Cmd>,
    area: Area,
}

fn t6_circle(c: Mm, r: f64, tol: f64, speed: u8) -> Plan {
    Plan {
        speed,
        force: None,
        body: path(&circle(c, r, tol)),
        area: circle_area(c, r),
    }
}

/// Centres of the T6 circles, each in its own spot.
const R20_A: Mm = (260.0, 35.0);
const R20_B: Mm = (260.0, 85.0);
const R5_A: Mm = (240.0, 120.0);
const R5_B: Mm = (270.0, 120.0);
const R2: [Mm; 4] = [
    (150.0, 160.0),
    (170.0, 160.0),
    (190.0, 160.0),
    (210.0, 160.0),
];
const PREFILL_Y: f64 = 140.0;
const PREFILL_CIRCLE: Mm = (280.0, PREFILL_Y);

/// The large circle of sheet 2: radius 60 mm, flattened at 0.01 mm by the
/// chord rule with the point count rounded up to a multiple of 4, so each
/// quarter point is a vertex. It starts at the rightmost point and ends there.
pub const BIG_R: f64 = 60.0;
pub const BIG_TOL: f64 = 0.01;
const CIRCLE_PASSES: Mm = (80.0, 150.0);
const CIRCLE_QUARTERS: Mm = (220.0, 150.0);
/// The speed of each pass of `circle-passes`.
pub const BIG_PASSES: [&[u8]; 8] = [&[1], &[10], &[3], &[8], &[5], &[10], &[1], &[10]];
/// The speed of each quarter of each pass of `circle-quarters`.
pub const BIG_QUARTERS: [&[u8]; 2] = [&[10, 2, 10, 2], &[10, 2, 10, 2]];

pub fn big_circle_points(c: Mm) -> Vec<Mm> {
    let theta = 2.0 * (1.0 - BIG_TOL / BIG_R).acos();
    let n = (std::f64::consts::TAU / theta).ceil() as usize;
    let n = n.div_ceil(4) * 4;
    let mut pts: Vec<Mm> = (0..n)
        .map(|k| {
            let a = std::f64::consts::TAU * k as f64 / n as f64;
            (c.0 + BIG_R * a.cos(), c.1 + BIG_R * a.sin())
        })
        .collect();
    pts.push(pts[0]);
    pts
}

/// One `M` to the start, then every pass as pen-down `D` runs that go on
/// over the start point without a lift. Each pass is split into as many
/// equal parts as it has speeds, with a `!` before each part; the very
/// first `!` is the header's.
fn big_circle(c: Mm, passes: &[&[u8]]) -> Plan {
    let pts = big_circle_points(c);
    let n = pts.len() - 1;
    let mut body = vec![Cmd::Move(pts[0])];
    for (i, speeds) in passes.iter().enumerate() {
        let parts = speeds.len();
        for (j, s) in speeds.iter().enumerate() {
            if i > 0 || j > 0 {
                body.push(Cmd::Speed(*s));
            }
            let part = &pts[1 + j * n / parts..=(j + 1) * n / parts];
            body.extend(part.chunks(D_MAX).map(|c| Cmd::Draw(c.to_vec())));
        }
    }
    Plan {
        speed: passes[0][0],
        force: None,
        body,
        area: circle_area(c, BIG_R),
    }
}

fn plan(name: &str) -> Option<Plan> {
    let lines = |speed: u8, parts: Vec<Vec<Cmd>>, ys: &[f64]| Plan {
        speed,
        force: None,
        body: parts.into_iter().flatten().collect(),
        area: lines_area(ys),
    };
    let squares = |speed: u8, y0: f64, mode: SquareMode| Plan {
        speed,
        force: None,
        body: t5(y0, mode),
        area: area(18.0, 102.0, y0 - 2.0, y0 + 22.0),
    };
    let t8 = |first: u8, second: u8, y: f64| Plan {
        speed: T8_SPEED,
        force: Some(first),
        body: [
            line(y, 20.0, 120.0),
            vec![Cmd::Force(second)],
            line(y + 10.0, 20.0, 120.0),
        ]
        .concat(),
        area: area(18.0, 122.0, y - 2.0, y + 12.0),
    };
    Some(match name {
        "circle-passes" => big_circle(CIRCLE_PASSES, &BIG_PASSES),
        "circle-quarters" => big_circle(CIRCLE_QUARTERS, &BIG_QUARTERS),
        // Section 6.1 coordinates exactly.
        "t1" => lines(
            1,
            vec![
                line(20.0, 20.0, 220.0),
                vec![Cmd::Speed(10)],
                line(30.0, 20.0, 220.0),
            ],
            &[20.0, 30.0],
        ),
        "t3" => lines(
            10,
            vec![
                vec![Cmd::Move((20.0, 40.0)), Cmd::Draw(vec![(120.0, 40.0)])],
                vec![Cmd::Speed(1), Cmd::Draw(vec![(220.0, 40.0)])],
            ],
            &[40.0],
        ),
        "t4" => lines(
            10,
            vec![one_point_per_d(&steps_2mm(50.0), Some(10))],
            &[50.0],
        ),
        // The controls and variants each in their own band.
        "t4-ctrl-a" => lines(10, vec![one_point_per_d(&steps_2mm(60.0), None)], &[60.0]),
        "t4-ctrl-b" => lines(10, vec![line(70.0, 20.0, 220.0)], &[70.0]),
        "t4-ctrl-c" => lines(10, vec![path(&steps_2mm(80.0))], &[80.0]),
        "t1-ctrl-a-slow" => lines(1, vec![line(90.0, 20.0, 220.0)], &[90.0]),
        "t1-ctrl-a-fast" => lines(10, vec![line(100.0, 20.0, 220.0)], &[100.0]),
        "t1-ctrl-b" => lines(
            10,
            vec![
                line(110.0, 20.0, 220.0),
                vec![Cmd::Speed(1)],
                line(120.0, 20.0, 220.0),
            ],
            &[110.0, 120.0],
        ),
        "t3-ctrl" => lines(
            10,
            vec![vec![
                Cmd::Move((20.0, 130.0)),
                Cmd::Draw(vec![(120.0, 130.0)]),
                Cmd::Draw(vec![(220.0, 130.0)]),
            ]],
            &[130.0],
        ),
        "t6-prefill" => Plan {
            speed: 1,
            force: None,
            body: [
                line(PREFILL_Y, 20.0, 270.0),
                vec![Cmd::Speed(10)],
                path(&circle(PREFILL_CIRCLE, 2.0, 0.01)),
            ]
            .concat(),
            area: area(18.0, 283.0, PREFILL_Y - 3.0, PREFILL_Y + 3.0),
        },
        "t8" => t8(5, 20, 150.0),
        "t8-ctrl" => t8(20, 5, 170.0),
        "t5-a" => squares(10, 190.0, SquareMode::Plain),
        "t5-b" => squares(10, 215.0, SquareMode::AtCorner),
        "t5-c" => squares(10, 240.0, SquareMode::Early),
        "t5-ref" => squares(2, 265.0, SquareMode::Plain),
        // Sheet 3.
        "t5-c-fc0" => squares(10, 20.0, SquareMode::Early),
        "t5-c-one" => Plan {
            speed: 10,
            force: None,
            body: t5_one(20.0, 60.0),
            area: area(18.0, 42.0, 58.0, 82.0),
        },
        "t6-dense" => Plan {
            speed: 10,
            force: None,
            body: dense(22.0, 102.0),
            area: dense_area(22.0, 102.0),
        },
        "t6-dense-s3" => Plan {
            speed: 3,
            force: None,
            body: dense(22.0, 152.0),
            area: dense_area(22.0, 152.0),
        },
        "t6-r20-s10" => t6_circle(R20_A, 20.0, 0.01, 10),
        "t6-r20-s3" => t6_circle(R20_B, 20.0, 0.01, 3),
        "t6-r5-s10" => t6_circle(R5_A, 5.0, 0.01, 10),
        "t6-r5-s3" => t6_circle(R5_B, 5.0, 0.01, 3),
        "t6-r2-s10" => t6_circle(R2[0], 2.0, 0.01, 10),
        "t6-r2-s3" => t6_circle(R2[1], 2.0, 0.01, 3),
        "t6-r2-s10-tol05" => t6_circle(R2[2], 2.0, 0.05, 10),
        "t6-r2-s3-tol05" => t6_circle(R2[3], 2.0, 0.05, 3),
        _ => return None,
    })
}

/// Tool-down time at 10 mm/s per speed step (the provisional time model).
fn model_seconds(speed: u8, body: &[Cmd], follow: bool) -> f64 {
    let mut speed = f64::from(speed);
    let mut at: Option<Mm> = None;
    let mut s = 0.0;
    for c in body {
        match c {
            Cmd::Speed(v) if follow => speed = f64::from(*v),
            Cmd::Speed(_) | Cmd::Force(_) => {}
            Cmd::Move(p) => at = Some(*p),
            Cmd::Draw(points) => {
                for p in points {
                    if let Some(a) = at {
                        s += (p.0 - a.0).hypot(p.1 - a.1) / (10.0 * speed);
                    }
                    at = Some(*p);
                }
            }
        }
    }
    s
}

/// The spec of a job name.
pub fn find(name: &str) -> Option<&'static Spec> {
    JOBS.iter().find(|s| s.name == name)
}

/// Builds one job with the given options.
pub fn build(name: &str, opts: &Options) -> Result<BenchJob, String> {
    let Some(spec) = find(name) else {
        let hint = match name {
            "t2" => " T2 is the same job as T1: run t1 and watch line 1.",
            "t7" => " T7 is left out: see the checklist.",
            _ => "",
        };
        return Err(format!(
            "There is no job \"{name}\".{hint} Run \"list\" to see the jobs."
        ));
    };
    let plan = plan(name).ok_or_else(|| format!("internal: no plan for {name}"))?;
    if spec.tool_fixed && opts.tool.is_some_and(|t| t != spec.default_tool) {
        return Err(format!(
            "{name} is a {} test: --tool cannot change it.",
            spec.default_tool.name()
        ));
    }
    if spec.force_fixed && opts.force.is_some() {
        return Err(format!(
            "{name} sets its own forces: --force cannot change them."
        ));
    }
    let tool = opts.tool.unwrap_or(spec.default_tool);
    let force = plan
        .force
        .or(opts.force)
        .unwrap_or_else(|| tool.default_force());
    let header = Header {
        speed: plan.speed,
        force,
        fc: spec.fc_fixed.unwrap_or(tool.fc()),
    };
    let emitted = emit(header, &plan.body)?;
    let mut points_mm = Vec::new();
    for c in &plan.body {
        match c {
            Cmd::Move(p) => points_mm.push(*p),
            Cmd::Draw(ps) => points_mm.extend(ps.iter().copied()),
            _ => {}
        }
    }
    Ok(BenchJob {
        spec: *spec,
        bytes: emitted.bytes,
        listing: emitted.listing,
        tool,
        force,
        area: plan.area,
        points_mm,
        model_s: model_seconds(plan.speed, &plan.body, true),
        model_first_only_s: model_seconds(plan.speed, &plan.body, false),
        fc: header.fc,
    })
}

/// The `list` output: one line per job.
pub fn list_text() -> String {
    let mut out = String::new();
    for s in JOBS {
        let _ = writeln!(out, "{:<16} {:<13} {}", s.name, s.test, s.summary);
    }
    out
}
