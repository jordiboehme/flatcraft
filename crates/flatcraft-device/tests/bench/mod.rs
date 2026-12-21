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

/// What a job is cut on, both at the top left of the mat (0,0).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Sheet {
    /// An A4 sheet of paper, portrait: jobs inside x 10 to 200, y 10 to 287 mm.
    Paper(u8),
    /// A piece of vinyl of about 12 x 16 cm: jobs inside x 10 to 110, y 10 to 150 mm.
    Vinyl(u8),
}

impl Sheet {
    pub fn describe(self) -> String {
        match self {
            Sheet::Paper(n) => format!("A4 paper sheet {n}"),
            Sheet::Vinyl(n) => format!("vinyl piece {n}"),
        }
    }

    /// What to put on the mat.
    pub fn material(self) -> &'static str {
        match self {
            Sheet::Paper(_) => "an A4 sheet of paper (portrait) at the top left of the mat",
            Sheet::Vinyl(_) => "a piece of vinyl (about 12 x 16 cm) at the top left of the mat",
        }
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
    /// What the job is cut on. No two jobs of one sheet share any of its area.
    pub sheet: Sheet,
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
        sheet: Sheet::Paper(1),
        fc_fixed: None,
    }
}

/// The job goes on vinyl piece 1.
const fn vinyl(mut s: Spec) -> Spec {
    s.sheet = Sheet::Vinyl(1);
    s
}

const fn with_fc0(mut s: Spec) -> Spec {
    s.fc_fixed = Some(0);
    s
}

/// The job goes on vinyl piece 2.
const fn vinyl_2(mut s: Spec) -> Spec {
    s.sheet = Sheet::Vinyl(2);
    s
}

/// The job goes on vinyl piece 3.
const fn vinyl_3(mut s: Spec) -> Spec {
    s.sheet = Sheet::Vinyl(3);
    s
}

/// The job goes on A4 paper sheet 2.
const fn paper_2(mut s: Spec) -> Spec {
    s.sheet = Sheet::Paper(2);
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

const T1_EXPECT: &str = "With a speed change in the job: line 1 about 18 s, line 2 about 1.8 s. Without: both lines at the first speed.";
const T1_WATCH: &str = "Time of each 180 mm line. For T2 watch line 1: about 1.8 s means the new speed came one command early.";
const T4_WATCH: &str = "Total time. Dots every 2 mm.";
const T5_WATCH: &str =
    "Corner shape with a loupe: sharp, rounded, torn, swivel mark in the wrong place.";
const T6_WATCH: &str =
    "Time per circle, stutter (sound, video). Compare with the table in section 5.2.";
const CIRCLE_WATCH: &str = "Listen: the motor pitch follows the speed. Look: the head speed, a stop or ink dot at each change point.";
const T9_WATCH: &str = "Corners with a loupe: compare b with a and ref. Trips to the left edge.";
const T8_WATCH: &str = "Cut depth of each line: scored or cut through.";

/// Every job, in the order of the checklist.
pub const JOBS: &[Spec] = &[
    paper_2(spec(
        "circle-passes",
        "Circle passes",
        "circle r 60 mm, 8 passes at speeds 1, 10, 3, 8, 5, 10, 1, 10, a ! before each",
        P,
        "Each pass at its own speed: the motor pitch and the head speed change at the start point.",
        CIRCLE_WATCH,
    )),
    paper_2(spec(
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
        "one 180 mm line at !1",
        P,
        "About 18 s.",
        "Time of the line.",
    ),
    spec(
        "t1-ctrl-a-fast",
        "T1 control A",
        "one 180 mm line at !10",
        P,
        "About 1.8 s.",
        "Time of the line.",
    ),
    spec(
        "t1-ctrl-b",
        "T1 control B",
        "T1 turned round: !10 line first, then !1 line",
        P,
        "With a speed change in the job: line 1 about 1.8 s, line 2 about 18 s.",
        "Time of each line. Rules out \"first ! wins\" and \"last ! wins\".",
    ),
    spec(
        "t3",
        "T3",
        "!10 half line, !1 inside the D run, second half",
        P,
        "First half about 0.9 s, second half about 9 s.",
        "Time of each half. Stop, dot or lift click at x = 105.",
    ),
    spec(
        "t3-ctrl",
        "T3 control",
        "the same split line, all at !10",
        P,
        "About 1.8 s for both halves.",
        "Time of each half. Stop or dot at x = 105.",
    ),
    spec(
        "t4",
        "T4",
        "180 mm line as 90 D of 2 mm, !10 before every D",
        P,
        "About 1.8 s if a ! costs nothing.",
        T4_WATCH,
    ),
    spec(
        "t4-ctrl-a",
        "T4 control A",
        "the same 90 D without any !",
        P,
        "About 1.8 s if a command costs nothing.",
        T4_WATCH,
    ),
    spec(
        "t4-ctrl-b",
        "T4 control B",
        "the 180 mm line as one M and one D",
        P,
        "About 1.8 s.",
        T4_WATCH,
    ),
    spec(
        "t4-ctrl-c",
        "T4 control C",
        "the same 90 points, 16 per D",
        P,
        "About 1.8 s if a collinear vertex costs nothing.",
        T4_WATCH,
    ),
    vinyl(fixed_tool(spec(
        "t5-a",
        "T5 (a)",
        "three 20 mm squares at !10, no ! inside",
        B,
        "Clean corners (the reference for FC at speed 10).",
        T5_WATCH,
    ))),
    vinyl(fixed_tool(spec(
        "t5-b",
        "T5 (b)",
        "squares at !10, !2 before each D that ends at a corner, !10 after it",
        B,
        "Corners like t5-ref if FC survives a ! at the corner.",
        T5_WATCH,
    ))),
    vinyl(fixed_tool(spec(
        "t5-c",
        "T5 (c)",
        "squares at !10, an extra point 1 mm before each corner, !2 before the 1 mm D",
        B,
        "Corners like t5-ref if FC survives a ! at the corner.",
        T5_WATCH,
    ))),
    vinyl(fixed_tool(spec(
        "t5-ref",
        "T5 reference",
        "the same squares at plain !2",
        B,
        "Clean corners at speed 2.",
        T5_WATCH,
    ))),
    vinyl(with_fc0(fixed_tool(spec(
        "t5-c-fc0",
        "T5 (c) with FC0",
        "t5-c exactly, but FC0: does the trip to the left edge come from FC18?",
        B,
        "No trip to the left edge if FC18 causes it. Corners rounder (no firmware offset).",
        "Trips of the head to the left edge of the mat, and when they come.",
    )))),
    vinyl(fixed_tool(spec(
        "t5-c-one",
        "T5 (c) once",
        "one square at !10, FC18, a single !2 / !10 pair at its first corner",
        B,
        "One trip to the left edge if the ! causes it, none if not.",
        "Count the trips of the head to the left edge of the mat.",
    ))),
    vinyl_2(with_fc0(fixed_tool(spec(
        "t9-host-a",
        "T9 (a)",
        "two 20 mm squares with FlatCraft's host compensation (0.25 mm, an arc at every corner), all at !10",
        B,
        "Sharp corners from the host arcs at speed 10.",
        T9_WATCH,
    )))),
    vinyl_2(with_fc0(fixed_tool(spec(
        "t9-host-b",
        "T9 (b)",
        "the same squares, !2 right before each corner arc and !10 right after it",
        B,
        "Corners like t9-host-ref if slowing down at the arcs helps. No trip to the left edge (FC0).",
        T9_WATCH,
    )))),
    vinyl_2(with_fc0(fixed_tool(spec(
        "t9-host-ref",
        "T9 reference",
        "the same squares at plain !2",
        B,
        "Corners of host compensation at speed 2.",
        T9_WATCH,
    )))),
    vinyl_3(with_fc0(fixed_tool(spec(
        "t10-offsets",
        "T10 offsets",
        "six 15 mm tiles with host compensation, blade offset 0.15 to 0.40 mm, all at !10",
        B,
        "One tile with the sharpest corners and no hook: that offset fits the blade.",
        "Corners: too small an offset rounds them, too large one makes small loops or hooks.",
    )))),
    vinyl_3(with_fc0(fixed_tool(spec(
        "t10-offsets-row3",
        "T10 offsets",
        "a third row under t10-offsets: three tiles, blade offset 0.45 to 0.55 mm, all at !10",
        B,
        "The best tile of all nine: that offset fits the blade.",
        "Same vinyl, same place on the mat. Corners as in t10-offsets.",
    )))),
    vinyl_3(with_fc0(fixed_tool(spec(
        "t11-start",
        "T11 start point",
        "a fourth row: three tiles at offset 0.45 mm, one starts at a corner, two in the middle of an edge",
        B,
        "Columns 2 and 3 have four clean corners and no tail; their start is hard to see.",
        "The top-left corner of column 1, the middle of the top edge of columns 2 and 3.",
    )))),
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
        "170 mm line at !1 (about 17 s), then !10 and the r 2 mm circle",
        P,
        "Line about 17 s (about 11 KB arrive meanwhile). The circle without stutter if the filled buffer helps.",
        "Stutter on the circle, compared with t6-r2-s10.",
    ),
    spec(
        "t6-dense",
        "T6 intake",
        "50 circles r 2 mm at 0.01 mm, speed 10, about 16 KB",
        B,
        "The intake (bytes / 640 per s) takes longer than the cut: stutter if the intake starves the knife.",
        "Stutter or pauses between circles (sound, video), most of all late in the job.",
    ),
    spec(
        "t6-dense-s3",
        "T6 intake",
        "the same 50 circles at speed 3",
        B,
        "Cut and intake take about as long: less or no stutter.",
        "Stutter or pauses between circles (sound, video). Compare with t6-dense.",
    ),
    vinyl(fixed_force(fixed_tool(spec(
        "t8",
        "T8",
        "blade, FX5 line, then FX20 line (60 mm each)",
        B,
        "If FX works in a job: line 1 scored, line 2 deeper.",
        T8_WATCH,
    )))),
    vinyl(fixed_force(fixed_tool(spec(
        "t8-ctrl",
        "T8 control",
        "blade, FX20 line, then FX5 line (60 mm each)",
        B,
        "If FX works in a job: line 1 deeper, line 2 scored.",
        T8_WATCH,
    )))),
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
    /// Extra lines for `print` and `send`, such as the tile map of `t10-offsets`.
    pub notes: Vec<String>,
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
        let material = self.spec.sheet.material();
        format!(
            "{} (FC{}, force {}), {}",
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

const T5_X: [f64; 3] = [12.0, 37.0, 62.0];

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

/// Vinyl piece 2: the two squares of each T9 job, side by side, one row per job.
pub const T9_X: [f64; 2] = [15.0, 45.0];
pub const T9_ROWS: [f64; 3] = [15.0, 45.0, 75.0];
/// FlatCraft's default blade offset (`AGENTS.md`).
pub const HOST_OFFSET_MM: f64 = 0.25;

/// Squares `(x, y, side)` through FlatCraft's own knife stage
/// (`flatcraft_path::plan` with host compensation): blade offset
/// `offset_mm`, pivot threshold 0 (an arc at every corner), overcut 0.5 mm,
/// rounded to the Cameo 2 units by the knife stage itself. The result is
/// moved by `shift` mm (whole mm, so the rounding stays the same). With
/// `slow_arcs` each corner arc gets `!2` right before it and `!10` right
/// after it.
fn host_squares(
    squares: &[(f64, f64, f64)],
    offset_mm: f64,
    shift: Mm,
    slow_arcs: bool,
) -> Option<Vec<Cmd>> {
    let paths = squares
        .iter()
        .map(|&(x, y, side)| {
            let mut p = kurbo::BezPath::new();
            p.move_to((x, y));
            p.line_to((x + side, y));
            p.line_to((x + side, y + side));
            p.line_to((x, y + side));
            p.close_path();
            p
        })
        .collect();
    host_paths(paths, offset_mm, shift, slow_arcs)
}

/// The same for any paths; see [`host_squares`].
fn host_paths(
    paths: Vec<kurbo::BezPath>,
    offset_mm: f64,
    shift: Mm,
    slow_arcs: bool,
) -> Option<Vec<Cmd>> {
    use flatcraft_core::device_grid::DeviceGrid;
    use flatcraft_core::document::ObjectId;
    use flatcraft_path::{
        Compensation, CornerMode, HostSettings, PathRef, PipelineSettings, PlacedPath, WASTE_SEG,
    };
    use kurbo::{Point, Rect, Size};

    let placed: Vec<PlacedPath> = paths
        .into_iter()
        .enumerate()
        .map(|(i, p)| PlacedPath {
            path: p,
            source: PathRef {
                object: ObjectId(i as u64 + 1),
                path_index: 0,
            },
        })
        .collect();
    let mut grid = DeviceGrid::new(20.0, Point::ZERO);
    grid.media_size = Size::new(f64::from(MAT_UNITS) / 20.0, f64::from(MAT_UNITS) / 20.0);
    let mut s =
        PipelineSettings::with_defaults(Rect::new(MIN_MM, MIN_MM, MAX_MM, MAX_MM), Point::ZERO);
    s.compensation = Compensation::Host(HostSettings {
        device_grid: Some(grid),
        ..HostSettings::new(offset_mm, 0.0)
    });
    s.corner_mode = CornerMode::Arc;
    s.overcut_mm = 0.5;
    let plan = flatcraft_path::plan(&placed, &s).ok()?;
    let mut out = Vec::new();
    let flush = |out: &mut Vec<Cmd>, pending: &mut Vec<Mm>| {
        out.extend(pending.chunks(D_MAX).map(|c| Cmd::Draw(c.to_vec())));
        pending.clear();
    };
    for t in &plan.toolpaths {
        for run in t.runs() {
            let pts: Vec<Mm> = run
                .points
                .iter()
                .map(|p| (p.x + shift.0, p.y + shift.1))
                .collect();
            out.push(Cmd::Move(*pts.first()?));
            let mut pending: Vec<Mm> = Vec::new();
            let mut i = 1;
            while i < pts.len() {
                // One group: the points that carry the same segment. Its
                // first point ends the straight move along the segment, the
                // rest is the pivot arc round the segment's end vertex.
                let seg = run.seg[i];
                let mut j = i + 1;
                while j < pts.len() && run.seg[j] == seg {
                    j += 1;
                }
                if slow_arcs && seg != WASTE_SEG && j - i > 1 {
                    pending.push(pts[i]);
                    flush(&mut out, &mut pending);
                    out.push(Cmd::Speed(2));
                    pending.extend_from_slice(&pts[i + 1..j]);
                    flush(&mut out, &mut pending);
                    out.push(Cmd::Speed(10));
                } else {
                    pending.extend_from_slice(&pts[i..j]);
                }
                i = j;
            }
            flush(&mut out, &mut pending);
        }
    }
    Some(out)
}

/// The two T9 squares, planned once in the first row and moved down by
/// whole millimetres to the row `y0`, so all three T9 jobs cut the same
/// path in the same order (the planner's order depends on where the head
/// starts).
fn t9_squares(y0: f64, slow_arcs: bool) -> Option<Vec<Cmd>> {
    let squares: Vec<_> = T9_X.iter().map(|x| (*x, T9_ROWS[0], 20.0)).collect();
    host_squares(&squares, HOST_OFFSET_MM, (0.0, y0 - T9_ROWS[0]), slow_arcs)
}

/// Vinyl piece 3: the offset calibration of `t10-offsets`.
pub const T10_OFFSETS: [f64; 6] = [0.15, 0.20, 0.25, 0.30, 0.35, 0.40];
pub const T10_SIDE: f64 = 15.0;
const T10_X: [f64; 3] = [15.0, 37.0, 59.0];
/// The third row, a job of its own: 0.40 mm was the best of the first six.
pub const T10_ROW3_OFFSETS: [f64; 3] = [0.45, 0.50, 0.55];
const T10_Y: [f64; 3] = [15.0, 37.0, 59.0];

/// One tile of `t10-offsets`: its place in the map and on the vinyl.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct Tile {
    pub row: usize,
    pub col: usize,
    pub offset_mm: f64,
    /// The top-left corner of the tile (mm on the mat).
    pub x: f64,
    pub y: f64,
}

/// The tiles in offset order: 2 rows of 3, left to right, top to bottom.
pub fn t10_tiles() -> Vec<Tile> {
    tiles(&T10_OFFSETS, 0)
}

/// The tiles of `t10-offsets-row3`, under the first six.
pub fn t10_row3_tiles() -> Vec<Tile> {
    tiles(&T10_ROW3_OFFSETS, T10_OFFSETS.len())
}

/// `offsets` in map order; the first `skip` places stay free.
fn tiles(offsets: &[f64], skip: usize) -> Vec<Tile> {
    (skip..)
        .zip(offsets)
        .map(|(i, &offset_mm)| Tile {
            row: i / 3 + 1,
            col: i % 3 + 1,
            offset_mm,
            x: T10_X[i % 3],
            y: T10_Y[i / 3],
        })
        .collect()
}

/// Each tile planned on its own with its own offset, in map order. Every
/// tile is planned in the place of the first one and moved by whole mm to
/// its own place, so all start at the same corner and run the same way
/// (the planner's start point depends on where the head starts).
fn t10_body(tiles: &[Tile]) -> Option<Vec<Cmd>> {
    let mut out = Vec::new();
    let first = (T10_X[0], T10_Y[0], T10_SIDE);
    for t in tiles {
        let shift = (t.x - first.0, t.y - first.1);
        out.extend(host_squares(&[first], t.offset_mm, shift, false)?);
    }
    Some(out)
}

/// `t11-start`: the best offset of T10, and where the cut starts.
pub const T11_OFFSET: f64 = 0.45;
const T11_Y: f64 = 81.0;
/// How far a tile that starts in the middle of its top edge runs on past
/// its start; `None` starts at the top-left corner like every job today.
pub const T11_TILES: [Option<f64>; 3] = [None, Some(0.5), Some(1.0)];

/// A mid-edge start is an open path that ends `lap` mm past its start, on
/// the same line: the overcut of a closed path, laid by hand.
fn t11_body() -> Option<Vec<Cmd>> {
    let (x, y, side) = (T10_X[0], T10_Y[0], T10_SIDE);
    let mut out = Vec::new();
    for (i, lap) in T11_TILES.iter().enumerate() {
        let shift = (T10_X[i] - x, T11_Y - y);
        out.extend(match lap {
            None => host_squares(&[(x, y, side)], T11_OFFSET, shift, false)?,
            Some(lap) => {
                let mut p = kurbo::BezPath::new();
                p.move_to((x + side / 2.0, y));
                p.line_to((x + side, y));
                p.line_to((x + side, y + side));
                p.line_to((x, y + side));
                p.line_to((x, y));
                p.line_to((x + side / 2.0 + lap, y));
                host_paths(vec![p], T11_OFFSET, shift, false)?
            }
        });
    }
    Some(out)
}

/// The lines `print` shows for a job: the tile map of the T10 and T11 jobs.
fn notes(name: &str) -> Vec<String> {
    if name == "t11-start" {
        return vec![
            "Tile map (row 4, y 81 mm):".to_string(),
            "  column 1 (x 15): starts at the top-left corner, as today".to_string(),
            "  column 2 (x 37): starts in the middle of the top edge, runs 0.5 mm past it"
                .to_string(),
            "  column 3 (x 59): starts in the middle of the top edge, runs 1.0 mm past it"
                .to_string(),
        ];
    }
    let tiles = match name {
        "t10-offsets" => t10_tiles(),
        "t10-offsets-row3" => t10_row3_tiles(),
        _ => return vec![],
    };
    let mut out = vec!["Tile map (no numbers are cut, so keep this map):".to_string()];
    out.extend(tiles.iter().map(|t| {
        format!(
            "  row {}, column {} (top-left corner x {}, y {} mm): offset {:.2} mm",
            t.row, t.col, t.x, t.y, t.offset_mm
        )
    }));
    out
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

/// A 180 mm line from x 15 to x 195 as 90 points 2 mm apart after its start.
fn steps_2mm(y: f64) -> Vec<Mm> {
    (0..=90)
        .map(|i| (LINE_X0 + 2.0 * f64::from(i), y))
        .collect()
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
    area(LINE_X0 - 2.0, LINE_X1 + 2.0, lo - 2.0, hi + 2.0)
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

/// The lines of A4 paper 1: 180 mm from x 15 to x 195 (section 6.1 has
/// 200 mm from x 20, which does not fit on A4).
const LINE_X0: f64 = 15.0;
const LINE_X1: f64 = 195.0;
/// Centres of the T6 circles on A4 paper 1, each in its own spot.
const R20_A: Mm = (40.0, 175.0);
const R20_B: Mm = (100.0, 175.0);
const R5_A: Mm = (145.0, 175.0);
const R5_B: Mm = (175.0, 175.0);
const R2: [Mm; 4] = [(30.0, 210.0), (50.0, 210.0), (70.0, 210.0), (90.0, 210.0)];
/// The first circle centre of each `t6-dense` grid.
const DENSE_A: Mm = (22.0, 228.0);
const DENSE_B: Mm = (112.0, 228.0);
const PREFILL_Y: f64 = 140.0;
/// The pre-fill line ends here (170 mm), the circle sits after it.
const PREFILL_X1: f64 = 185.0;
const PREFILL_CIRCLE: Mm = (191.0, PREFILL_Y);
/// Vinyl piece 1: the top edge of each row of three squares, the single
/// square of `t5-c-one` and the T8 lines.
const T5_ROWS: [f64; 5] = [12.0, 35.0, 58.0, 81.0, 104.0];
const T5_ONE: Mm = (88.0, 12.0);
const T8_X0: f64 = 15.0;
const T8_X1: f64 = 75.0;
const T8_Y: [f64; 2] = [130.0, 142.0];

/// The large circle of sheet 2: radius 60 mm, flattened at 0.01 mm by the
/// chord rule with the point count rounded up to a multiple of 4, so each
/// quarter point is a vertex. It starts at the rightmost point and ends there.
pub const BIG_R: f64 = 60.0;
pub const BIG_TOL: f64 = 0.01;
const CIRCLE_PASSES: Mm = (105.0, 80.0);
const CIRCLE_QUARTERS: Mm = (105.0, 210.0);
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
        area: area(T5_X[0] - 1.0, T5_X[2] + 21.0, y0 - 1.0, y0 + 21.0),
    };
    let t8 = |first: u8, second: u8, y: f64| Plan {
        speed: T8_SPEED,
        force: Some(first),
        body: [
            line(y, T8_X0, T8_X1),
            vec![Cmd::Force(second)],
            line(y + 6.0, T8_X0, T8_X1),
        ]
        .concat(),
        area: area(T8_X0 - 1.0, T8_X1 + 1.0, y - 1.0, y + 7.0),
    };
    let half = (LINE_X0 + LINE_X1) / 2.0;
    let t9 = |speed: u8, y0: f64, slow_arcs: bool| {
        t9_squares(y0, slow_arcs).map(|body| Plan {
            speed,
            force: None,
            body,
            area: area(T9_X[0] - 2.0, T9_X[1] + 22.0, y0 - 2.0, y0 + 22.0),
        })
    };
    Some(match name {
        // A4 paper 2: the two large circles, one above the other.
        "circle-passes" => big_circle(CIRCLE_PASSES, &BIG_PASSES),
        "circle-quarters" => big_circle(CIRCLE_QUARTERS, &BIG_QUARTERS),
        // A4 paper 1: section 6.1 with 180 mm lines from x 15 to 195.
        "t1" => lines(
            1,
            vec![
                line(20.0, LINE_X0, LINE_X1),
                vec![Cmd::Speed(10)],
                line(30.0, LINE_X0, LINE_X1),
            ],
            &[20.0, 30.0],
        ),
        "t3" => lines(
            10,
            vec![
                vec![Cmd::Move((LINE_X0, 40.0)), Cmd::Draw(vec![(half, 40.0)])],
                vec![Cmd::Speed(1), Cmd::Draw(vec![(LINE_X1, 40.0)])],
            ],
            &[40.0],
        ),
        "t4" => lines(
            10,
            vec![one_point_per_d(&steps_2mm(50.0), Some(10))],
            &[50.0],
        ),
        "t4-ctrl-a" => lines(10, vec![one_point_per_d(&steps_2mm(60.0), None)], &[60.0]),
        "t4-ctrl-b" => lines(10, vec![line(70.0, LINE_X0, LINE_X1)], &[70.0]),
        "t4-ctrl-c" => lines(10, vec![path(&steps_2mm(80.0))], &[80.0]),
        "t1-ctrl-a-slow" => lines(1, vec![line(90.0, LINE_X0, LINE_X1)], &[90.0]),
        "t1-ctrl-a-fast" => lines(10, vec![line(100.0, LINE_X0, LINE_X1)], &[100.0]),
        "t1-ctrl-b" => lines(
            10,
            vec![
                line(110.0, LINE_X0, LINE_X1),
                vec![Cmd::Speed(1)],
                line(120.0, LINE_X0, LINE_X1),
            ],
            &[110.0, 120.0],
        ),
        "t3-ctrl" => lines(
            10,
            vec![vec![
                Cmd::Move((LINE_X0, 130.0)),
                Cmd::Draw(vec![(half, 130.0)]),
                Cmd::Draw(vec![(LINE_X1, 130.0)]),
            ]],
            &[130.0],
        ),
        "t6-prefill" => Plan {
            speed: 1,
            force: None,
            body: [
                line(PREFILL_Y, LINE_X0, PREFILL_X1),
                vec![Cmd::Speed(10)],
                path(&circle(PREFILL_CIRCLE, 2.0, 0.01)),
            ]
            .concat(),
            area: area(
                LINE_X0 - 2.0,
                LINE_X1 + 2.0,
                PREFILL_Y - 3.0,
                PREFILL_Y + 3.0,
            ),
        },
        "t6-r20-s10" => t6_circle(R20_A, 20.0, 0.01, 10),
        "t6-r20-s3" => t6_circle(R20_B, 20.0, 0.01, 3),
        "t6-r5-s10" => t6_circle(R5_A, 5.0, 0.01, 10),
        "t6-r5-s3" => t6_circle(R5_B, 5.0, 0.01, 3),
        "t6-r2-s10" => t6_circle(R2[0], 2.0, 0.01, 10),
        "t6-r2-s3" => t6_circle(R2[1], 2.0, 0.01, 3),
        "t6-r2-s10-tol05" => t6_circle(R2[2], 2.0, 0.05, 10),
        "t6-r2-s3-tol05" => t6_circle(R2[3], 2.0, 0.05, 3),
        "t6-dense" => Plan {
            speed: 10,
            force: None,
            body: dense(DENSE_A.0, DENSE_A.1),
            area: dense_area(DENSE_A.0, DENSE_A.1),
        },
        "t6-dense-s3" => Plan {
            speed: 3,
            force: None,
            body: dense(DENSE_B.0, DENSE_B.1),
            area: dense_area(DENSE_B.0, DENSE_B.1),
        },
        // Vinyl piece 1: five rows of three squares, one square on the
        // right, then the T8 lines.
        "t5-a" => squares(10, T5_ROWS[0], SquareMode::Plain),
        "t5-b" => squares(10, T5_ROWS[1], SquareMode::AtCorner),
        "t5-c" => squares(10, T5_ROWS[2], SquareMode::Early),
        "t5-ref" => squares(2, T5_ROWS[3], SquareMode::Plain),
        "t5-c-fc0" => squares(10, T5_ROWS[4], SquareMode::Early),
        "t5-c-one" => Plan {
            speed: 10,
            force: None,
            body: t5_one(T5_ONE.0, T5_ONE.1),
            area: area(
                T5_ONE.0 - 1.0,
                T5_ONE.0 + 21.0,
                T5_ONE.1 - 1.0,
                T5_ONE.1 + 21.0,
            ),
        },
        // Vinyl piece 2: FlatCraft's own host compensation.
        "t9-host-a" => t9(10, T9_ROWS[0], false)?,
        "t9-host-b" => t9(10, T9_ROWS[1], true)?,
        "t9-host-ref" => t9(2, T9_ROWS[2], false)?,
        // Vinyl piece 3: the blade offset calibration.
        "t10-offsets" => Plan {
            speed: 10,
            force: None,
            body: t10_body(&t10_tiles())?,
            area: area(
                T10_X[0] - 2.0,
                T10_X[2] + T10_SIDE + 2.0,
                T10_Y[0] - 2.0,
                T10_Y[1] + T10_SIDE + 2.0,
            ),
        },
        "t10-offsets-row3" => Plan {
            speed: 10,
            force: None,
            body: t10_body(&t10_row3_tiles())?,
            area: area(
                T10_X[0] - 2.0,
                T10_X[2] + T10_SIDE + 2.0,
                T10_Y[2] - 2.0,
                T10_Y[2] + T10_SIDE + 2.0,
            ),
        },
        "t11-start" => Plan {
            speed: 10,
            force: None,
            body: t11_body()?,
            area: area(
                T10_X[0] - 2.0,
                T10_X[2] + T10_SIDE + 2.0,
                T11_Y - 2.0,
                T11_Y + T10_SIDE + 2.0,
            ),
        },
        "t8" => t8(5, 20, T8_Y[0]),
        "t8-ctrl" => t8(20, 5, T8_Y[1]),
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
        notes: notes(name),
    })
}

/// The `list` output: one line per job.
pub fn list_text() -> String {
    let mut out = String::new();
    for s in JOBS {
        let _ = writeln!(
            out,
            "{:<16} {:<16} {:<18} {}",
            s.name,
            s.sheet.describe(),
            s.test,
            s.summary
        );
    }
    out
}
