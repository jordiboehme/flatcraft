//! What a plotter would do with every sample. Each file is frozen for File
//! Output as a real send is, once for a Cameo 2 (GPGL) and once for an HPGL
//! cutter. The bytes are read back and compared with the lines of the design.
//! Nothing is ever sent.
//!
//! What a cutter does with the bytes is worked out from the documents in
//! `docs/protocol`: a Cameo 2 gets the path of the blade tip and compensates
//! itself (`FC18`), an HPGL cutter gets the path of the blade holder, and the
//! tip is dragged behind it.

use std::collections::{BTreeMap, HashMap};

use flatcraft_core::document::{JobSettings, Mirror, StepId, Tool};
use flatcraft_device::KnifeCompensation;
use flatcraft_engine::job::JobInput;
use flatcraft_engine::jobs::freeze;
use kurbo::{ParamCurveNearest as _, Point, Vec2};

use super::*;

/// How far a sent line may be from the design, and a line of the design
/// from what is sent, mm: 0.1 and the rounding to plotter steps.
const TOL_MM: f64 = 0.12;
/// How far apart the points are that stand for a line, mm.
const SAMPLE_MM: f64 = 0.2;
/// How much of a cut may be run over twice: the overcut of 0.5 mm and a bit.
const TWICE_MM: f64 = 1.0;
/// The cutting area of the Cameo 2 on the 12 x 12 inch mat: its grid,
/// 5 mm inside while the mat is uncalibrated.
const AREA_MM: (f64, f64) = (5.0, 299.8);
/// The media of the Cameo 2 and of the HPGL roll, mm.
const CAMEO_MEDIA_MM: (f64, f64) = (304.8, 330.2);
const HPGL_MEDIA_MM: (f64, f64) = (1200.0, 5000.0);
/// What an HPGL cutter may run off the design where a cut starts, mm: a
/// steered blade is turned there, in the waste (`hpgl.md` section 6, the
/// app's lead-in).
const LEAD_MM: f64 = 1.2;
/// The warnings the app gives for a steered blade.
const HPGL_WARNINGS: [&str; 1] = ["No free spot for a warm-up cut"];
/// On the cards for the tape cases the steered blade turns 0.06 mm beside the
/// dash at a few starts, a hair more than the app lets pass: this many moves
/// at most, and in no other sample.
const HPGL_STARTS: (&str, usize) = ("tape-labels-paper", 12);
/// What the alignment cut of an HPGL job may be long at most, mm.
const ALIGNMENT_MM: f64 = 10.0;

const GPGL: &str = "file-output-gpgl-cameo2";
const HPGL: &str = "file-output-hpgl";

/// One step as the design has it.
#[derive(Clone)]
struct Wanted {
    step: StepId,
    name: String,
    pen: bool,
    /// The lines on the mat, a closed one with its first point repeated.
    lines: Vec<Vec<Point>>,
}

/// One step as it is sent.
#[derive(Clone)]
struct Sent {
    step: StepId,
    bytes: Vec<u8>,
    speed: u8,
    force: u8,
    /// The offset of the blade the plotter's own steering uses, mm.
    offset_mm: f64,
    /// How far the job is moved on a roll, mm.
    moved: Vec2,
}

struct Case {
    id: &'static str,
    preset: &'static str,
    job: JobSettings,
    /// Whether a step is cut mirrored, and where.
    mirrored: Vec<StepId>,
    wanted: Vec<Wanted>,
    sent: Vec<Sent>,
}

/// The sample `id` as a File Output machine of `preset` would get it.
fn frozen(id: &'static str, preset: &'static str) -> Case {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    s.lock().unwrap().machines.list[0].profile_id = preset.into();
    flatcraft_engine::commands::project::open_bytes(&mut s.lock().unwrap(), &bytes_of(id), id)
        .unwrap();
    run(&s, "job.set_plotter", json!({ "id": preset }));
    let st = s.lock().unwrap();
    let machine = st.machines.list[0].clone();
    let job = freeze(&st, st.doc().id(), &machine, None, None)
        .unwrap_or_else(|e| panic!("{id} on {preset}: {e}"));
    let doc = st.doc().document.clone();
    let plotter = st.profiles.plotter(preset).unwrap();
    let mut mirrored = Vec::new();
    let sent = job
        .steps
        .iter()
        .map(|frozen| {
            let step = frozen.step.id;
            let result = frozen
                .result
                .as_ref()
                .unwrap_or_else(|| panic!("{id}: step {} not built", frozen.step.name));
            // A steered blade has more to warn about; a Cameo 2 steers its
            // own and must not warn at all.
            let strange: Vec<&String> = result
                .warnings
                .iter()
                .filter(|w| preset != HPGL || !HPGL_WARNINGS.iter().any(|k| w.contains(k)))
                .filter(|w| {
                    let n = w.split_once(" blade moves at a start or a corner could not");
                    let n = n.and_then(|(n, _)| n.parse::<usize>().ok());
                    (preset, id) != (HPGL, HPGL_STARTS.0) || n.is_none_or(|n| n > HPGL_STARTS.1)
                })
                .collect();
            assert!(strange.is_empty(), "{id} on {preset}: {strange:?}");
            if frozen.mirror.is_some_and(|m| m.flips()) {
                assert_eq!(frozen.mirror, Some(Mirror::Layout), "{id}: unexpected");
                mirrored.push(step);
            }
            let offset = match plotter.knife_compensation {
                KnifeCompensation::Host { offset_mm, .. } => frozen.offset_mm.unwrap_or(offset_mm),
                _ => 0.0,
            };
            Sent {
                step,
                bytes: result.job.bytes.clone(),
                speed: frozen.speed,
                force: frozen.force,
                offset_mm: offset,
                moved: result.start.map_or(Vec2::ZERO, |start| start.by),
            }
        })
        .collect();
    // The design: the lines each step cuts or draws.
    let wanted = doc
        .job
        .steps
        .iter()
        .map(|step| {
            let material = st
                .resolve_material(step, &plotter, Some(&machine.id))
                .unwrap();
            let input = JobInput::for_step(&doc, step.id, plotter.clone(), &material);
            let cut = input.cut_geometry();
            let mut lines = Vec::new();
            for o in &input.objects {
                // A bridge cuts nothing of its own.
                let bridge = doc
                    .objects
                    .iter()
                    .any(|x| x.id == o.id && x.bridge.is_some());
                if bridge || !o.cut_enabled || o.overflow_of.is_some() || o.step != step.id {
                    continue;
                }
                let before = lines.len();
                for piece in cut.pieces(o.id) {
                    lines.extend(flat(&piece.path));
                }
                // Nothing of an object gets lost on the way to the lines.
                let welded = cut.merged_into.contains_key(&o.id) || cut.covered.contains(&o.id);
                assert!(
                    welded || o.geometry.is_empty() || lines.len() > before,
                    "{id}: '{}' has no lines",
                    o.name
                );
            }
            Wanted {
                step: step.id,
                name: step.name.clone(),
                pen: step.tool == Tool::Pen,
                lines,
            }
        })
        .collect();
    Case {
        id,
        preset,
        job: doc.job.clone(),
        mirrored,
        wanted,
        sent,
    }
}

fn flat(path: &kurbo::BezPath) -> Vec<Vec<Point>> {
    let mut lines: Vec<Vec<Point>> = Vec::new();
    let mut closed = Vec::new();
    kurbo::flatten(path.iter(), 0.005, |el| match el {
        kurbo::PathEl::MoveTo(p) => lines.push(vec![p]),
        kurbo::PathEl::LineTo(p) => lines.last_mut().unwrap().push(p),
        kurbo::PathEl::ClosePath => closed.push(lines.len() - 1),
        _ => unreachable!("flatten gives lines"),
    });
    for i in closed {
        let first = lines[i][0];
        lines[i].push(first);
    }
    lines
}

/// What the bytes of one step tell a cutter, in mat mm.
#[derive(Default)]
struct Read {
    /// The way of the tool while it is down, one for each time it goes down.
    runs: Vec<Vec<Point>>,
    /// Every point the carriage is sent to, the end not counted.
    points: Vec<Point>,
    /// `!`, `FX` and `FC` of a GPGL job.
    speed: Vec<i64>,
    force: Vec<i64>,
    fc: Vec<i64>,
    /// What is wrong with the bytes themselves.
    faults: Vec<String>,
}

fn numbers(text: &str) -> Vec<i64> {
    text.split(',')
        .map(|n| n.parse().expect("a number"))
        .collect()
}

/// Reads a GPGL job (`gpgl.md` sections 3 and 9).
fn read_gpgl(bytes: &[u8]) -> Read {
    let mut r = Read::default();
    if flatcraft_device::gpgl::check_safe(bytes).is_err() {
        r.faults.push("the safety check refuses it".into());
    }
    if !bytes.starts_with(b"\x1b\x04") {
        r.faults.push("end: no init at the start".into());
    }
    if !bytes.ends_with(b"\x03H\x03") {
        r.faults.push("end: the job does not end with H".into());
    }
    let mut homes = 0;
    for command in flatcraft_device::gpgl::decode(bytes) {
        let raw = command.raw.trim_start_matches("<ESC>\\x04");
        // At m = y,x in units of 0.05 mm, the first number the feed.
        let points = |list: &str| -> Vec<Point> {
            numbers(list)
                .chunks(2)
                .map(|p| Point::new(p[1] as f64 / 20.0, p[0] as f64 / 20.0))
                .collect()
        };
        if raw.starts_with("FB") || raw.starts_with("TB72") {
            r.faults.push(format!("forbidden: {raw}"));
        } else if raw == "H" {
            homes += 1;
        } else if let Some(v) = raw.strip_prefix('!') {
            r.speed.push(numbers(v)[0]);
        } else if let Some(v) = raw.strip_prefix("FX") {
            r.force.push(numbers(v)[0]);
        } else if let Some(v) = raw.strip_prefix("FC") {
            r.fc.push(numbers(v)[0]);
        } else if let Some(v) = raw.strip_prefix('M') {
            let at = points(v);
            r.points.extend(&at);
            r.runs.push(at);
        } else if let Some(v) = raw.strip_prefix('D') {
            let at = points(v);
            r.points.extend(&at);
            r.runs.last_mut().expect("D after M").extend(at);
        }
    }
    if homes != 1 {
        r.faults.push(format!("end: {homes} H commands"));
    }
    // A move without a cut is no run.
    r.runs.retain(|run| run.len() > 1);
    r
}

/// Reads a plain HPGL job (`hpgl.md` sections 3 to 5): units of 0.025 mm.
fn read_hpgl(bytes: &[u8]) -> Read {
    let mut r = Read::default();
    let text = std::str::from_utf8(bytes).expect("ascii");
    for bad in ["FB", "TB72"] {
        if text.contains(bad) {
            r.faults.push(format!("forbidden: {bad}"));
        }
    }
    let commands: Vec<&str> = text.split(';').map(str::trim).collect();
    let (last, commands) = commands.split_last().unwrap();
    if !last.is_empty() || !text.ends_with("; ") {
        r.faults
            .push("end: no padding space after the last command".into());
    }
    let mut down = false;
    let mut at = Point::ZERO;
    let mut top = 0.0_f64;
    for (i, c) in commands.iter().enumerate() {
        let (code, rest) = c.split_at(2.min(c.len()));
        let points = |list: &str| -> Vec<Point> {
            numbers(list)
                .chunks(2)
                .map(|p| Point::new(p[0] as f64 / 40.0, p[1] as f64 / 40.0))
                .collect()
        };
        match code {
            "IN" if i == 0 => {}
            "PU" if i + 1 == commands.len() => {
                // The end: 0,0 or behind the last cut at the carriage's 0.
                let end = points(rest)[0];
                if end.x != 0.0 || (end.y != 0.0 && (end.y - top).abs() > 0.02) {
                    r.faults.push(format!("end: PU{rest}"));
                }
            }
            "PU" if rest.is_empty() => down = false,
            "PD" if rest.is_empty() => {
                down = true;
                r.runs.push(vec![at]);
            }
            "PA" => {
                for p in points(rest) {
                    r.points.push(p);
                    top = top.max(p.y);
                    at = p;
                    if down {
                        r.runs.last_mut().unwrap().push(p);
                    }
                }
            }
            _ => r.faults.push(format!("unknown command {c}")),
        }
    }
    if !commands.last().is_some_and(|c| c.starts_with("PU")) {
        r.faults.push("end: no PU at the end".into());
    }
    r.runs.retain(|run| run.len() > 1);
    r
}

/// Where the tip of a dragged blade goes: `offset` mm behind the holder,
/// turned by each move. `heading` is where it points, and stays there while
/// the blade is up.
fn tip(run: &[Point], offset: f64, heading: &mut Vec2) -> Vec<Point> {
    if offset == 0.0 {
        return run.to_vec();
    }
    let mut at = run[0] - *heading * offset;
    let mut out = vec![at];
    for w in run.windows(2) {
        let steps = (w[0].distance(w[1]) / 0.01).ceil().max(1.0) as usize;
        for i in 1..=steps {
            let holder = w[0].lerp(w[1], i as f64 / steps as f64);
            let away = holder - at;
            if away.hypot() > 1e-12 {
                *heading = away.normalize();
                at = holder - *heading * offset;
            }
        }
        // Not every small step: the lines are compared, not the points.
        if at.distance(*out.last().unwrap()) > 0.02 {
            out.push(at);
        }
    }
    out.push(at);
    out
}

/// Points along a line, [`SAMPLE_MM`] apart, with how far along it they are
/// and which way it goes there.
fn samples(line: &[Point]) -> Vec<(f64, Point, Vec2)> {
    let mut out = Vec::new();
    let (mut along, mut next) = (0.0, 0.0);
    let mut way = Vec2::ZERO;
    for w in line.windows(2) {
        let len = w[0].distance(w[1]);
        if len == 0.0 {
            continue;
        }
        way = (w[1] - w[0]) / len;
        while next <= along + len {
            out.push((next, w[0].lerp(w[1], (next - along) / len), way));
            next += SAMPLE_MM;
        }
        along += len;
    }
    if let Some(&last) = line.last() {
        out.push((along, last, way));
    }
    out
}

/// The segments of lines in cells of 1 mm, to find near ones.
struct Near<'a> {
    lines: &'a [Vec<Point>],
    cells: HashMap<(i32, i32), Vec<(u32, u32)>>,
}

impl<'a> Near<'a> {
    fn of(lines: &'a [Vec<Point>]) -> Self {
        let mut cells: HashMap<(i32, i32), Vec<(u32, u32)>> = HashMap::new();
        for (l, line) in lines.iter().enumerate().filter(|(_, l)| !l.is_empty()) {
            for i in 0..line.len().saturating_sub(1).max(1) {
                let (a, b) = (line[i], line[(i + 1).min(line.len() - 1)]);
                let steps = (a.distance(b) / 0.5).ceil().max(1.0) as usize;
                for k in 0..=steps {
                    let p = a.lerp(b, k as f64 / steps as f64);
                    let cell = cells.entry(Self::cell(p)).or_default();
                    if cell.last() != Some(&(l as u32, i as u32)) {
                        cell.push((l as u32, i as u32));
                    }
                }
            }
        }
        Self { lines, cells }
    }

    fn cell(p: Point) -> (i32, i32) {
        (p.x.floor() as i32, p.y.floor() as i32)
    }

    /// Every segment within 1 mm of `p`, and some further off: its line,
    /// the distance and its direction.
    fn around(&self, p: Point) -> impl Iterator<Item = (usize, usize, f64, Vec2)> + '_ {
        let (x, y) = Self::cell(p);
        (-1..=1)
            .flat_map(move |dx| (-1..=1).map(move |dy| (x + dx, y + dy)))
            .filter_map(|c| self.cells.get(&c))
            .flatten()
            .map(move |&(l, i)| {
                let line = &self.lines[l as usize];
                let (a, b) = (line[i as usize], line[(i as usize + 1).min(line.len() - 1)]);
                let ab = b - a;
                let t = if ab.hypot2() > 0.0 {
                    ((p - a).dot(ab) / ab.hypot2()).clamp(0.0, 1.0)
                } else {
                    0.0
                };
                let way = if ab.hypot2() > 0.0 {
                    ab.normalize()
                } else {
                    Vec2::ZERO
                };
                (l as usize, i as usize, p.distance(a + ab * t), way)
            })
    }

    fn distance(&self, p: Point) -> f64 {
        self.around(p).map(|x| x.2).fold(99.0, f64::min)
    }
}

/// `line` without its first `mm`.
fn after(line: &[Point], mm: f64) -> Vec<Point> {
    let mut left = mm;
    for (i, w) in line.windows(2).enumerate() {
        let len = w[0].distance(w[1]);
        if len > left {
            let mut out = vec![w[0].lerp(w[1], left / len)];
            out.extend_from_slice(&line[i + 1..]);
            return out;
        }
        left -= len;
    }
    Vec::new()
}

/// The farthest of `lines` from `others`: how far, where, and how many of
/// the points are farther than [`TOL_MM`].
fn farthest(lines: &[Vec<Point>], others: &Near) -> (f64, Point, usize) {
    let mut worst = (0.0, Point::ZERO, 0);
    for line in lines {
        for (_, p, _) in samples(line) {
            let d = others.distance(p);
            if d > TOL_MM {
                worst.2 += 1;
            }
            if d > worst.0 {
                (worst.0, worst.1) = (d, p);
            }
        }
    }
    worst
}

/// The length of the cuts that run over an earlier one, mm, for each pair
/// of runs that does so for more than [`TWICE_MM`].
fn run_twice(runs: &[Vec<Point>]) -> Vec<String> {
    let near = Near::of(runs);
    // Where along its run each segment starts.
    let starts: Vec<Vec<f64>> = runs
        .iter()
        .map(|r| {
            let mut along = 0.0;
            let mut out = vec![0.0];
            for w in r.windows(2) {
                along += w[0].distance(w[1]);
                out.push(along);
            }
            out
        })
        .collect();
    let mut over: BTreeMap<(usize, usize), (f64, Point)> = BTreeMap::new();
    for (i, line) in runs.iter().enumerate() {
        for (along, p, way) in samples(line) {
            let other = near.around(p).find(|&(j, seg, d, w)| {
                let back = along - (starts[j][seg] + runs[j][seg].distance(p));
                d < TOL_MM && way.dot(w).abs() > 0.98 && (j < i || (j == i && back > 1.5))
            });
            if let Some((j, ..)) = other {
                let e = over.entry((j, i)).or_insert((0.0, p));
                e.0 += SAMPLE_MM;
            }
        }
    }
    over.into_iter()
        .filter(|(_, (mm, _))| *mm > TWICE_MM)
        .map(|((a, b), (mm, p))| {
            format!(
                "twice: {mm:.1} mm at {:.1}, {:.1} (runs {a} and {b})",
                p.x, p.y
            )
        })
        .collect()
}

/// Everything that is wrong with what is sent. Each line starts with the
/// name of the broken rule.
fn problems(case: &Case) -> Vec<String> {
    let mut out = Vec::new();
    let hpgl = case.preset == HPGL;
    let media = if hpgl { HPGL_MEDIA_MM } else { CAMEO_MEDIA_MM };
    // The order of the steps, and pens before blades on one sheet.
    let order: Vec<StepId> = case.sent.iter().map(|s| s.step).collect();
    let wanted: Vec<StepId> = case.wanted.iter().map(|s| s.step).collect();
    if order != wanted {
        out.push(format!("order: sent {order:?}, designed {wanted:?}"));
    }
    let same_sheet = |a: StepId, b: StepId| {
        a == b
            || !flatcraft_engine::steps::on_different_sheets(&case.job, a, b, |step| {
                case.wanted
                    .iter()
                    .any(|w| w.step == step && !w.lines.is_empty())
            })
    };
    for (i, a) in case.wanted.iter().enumerate() {
        for b in &case.wanted[i + 1..] {
            // A sheet that has been cut must be out of the plotter before
            // a pen draws again.
            let stays = |from: StepId, to: StepId| {
                let at = |id| case.job.index_of(id).unwrap();
                case.job.steps[at(from)..at(to)]
                    .iter()
                    .all(|s| s.mat_stays_loaded)
            };
            if !a.pen && b.pen && stays(a.step, b.step) {
                out.push(format!(
                    "order: the pen step {} draws after {} has cut",
                    b.name, a.name
                ));
            }
        }
    }
    if case.sent.iter().any(|s| s.moved != case.sent[0].moved) {
        out.push("lines: the steps are not moved by the same amount".into());
    }
    // A mirrored job is flipped across the middle of what is mirrored.
    let flip_x = {
        let points = case
            .wanted
            .iter()
            .filter(|w| case.mirrored.contains(&w.step))
            .flat_map(|w| w.lines.iter().flatten());
        let (lo, hi) = points.fold((f64::MAX, f64::MIN), |(lo, hi), p| {
            (lo.min(p.x), hi.max(p.x))
        });
        (lo + hi) / 2.0
    };
    let mut heading = Vec2::new(0.0, -1.0);
    // The cuts of the blade steps so far, for "never twice".
    let mut cuts: Vec<(StepId, Vec<Vec<Point>>)> = Vec::new();
    for sent in &case.sent {
        let Some(wanted) = case.wanted.iter().find(|w| w.step == sent.step) else {
            out.push("order: a step that is not in the design".into());
            continue;
        };
        let name = &wanted.name;
        let read = if hpgl {
            read_hpgl(&sent.bytes)
        } else {
            read_gpgl(&sent.bytes)
        };
        out.extend(read.faults.iter().map(|f| format!("{f} ({name})")));

        // The tool and its settings.
        if !hpgl {
            let fc = i64::from(if wanted.pen { 0 } else { 18 });
            if read.fc != [fc] {
                out.push(format!("tool: {name} sends FC {:?}, not {fc}", read.fc));
            }
            let speed = i64::from(sent.speed);
            let force = i64::from(sent.force);
            if read.speed != [speed] || !(1..=10).contains(&speed) {
                out.push(format!("tool: {name} speed {:?}, not {speed}", read.speed));
            }
            if read.force != [force] || !(1..=33).contains(&force) {
                out.push(format!("tool: {name} force {:?}, not {force}", read.force));
            }
        }

        // Nothing outside the mat, the roll or the cutting area.
        for p in &read.points {
            if p.x < 0.0 || p.y < 0.0 || p.x > media.0 || p.y > media.1 {
                out.push(format!("area: {name} leaves the media at {p:?}"));
                break;
            }
        }

        // The way of the tip, in Layout coordinates again.
        let offset = if wanted.pen { 0.0 } else { sent.offset_mm };
        let mut runs: Vec<Vec<Point>> = read
            .runs
            .iter()
            .map(|r| tip(r, offset, &mut heading))
            .map(|r| r.iter().map(|p| *p - sent.moved).collect())
            .collect();
        let design: Vec<Vec<Point>> = if case.mirrored.contains(&sent.step) {
            let flip = |p: &Point| Point::new(2.0 * flip_x - p.x, p.y);
            wanted
                .lines
                .iter()
                .map(|l| l.iter().map(flip).collect())
                .collect()
        } else {
            wanted.lines.clone()
        };
        let near_design = Near::of(&design);
        // A steered blade first makes a short cut in the waste to turn.
        if offset > 0.0 && !runs.is_empty() {
            let length: f64 = runs[0].windows(2).map(|w| w[0].distance(w[1])).sum();
            let off = samples(&runs[0])
                .iter()
                .all(|(_, p, _)| near_design.distance(*p) > TOL_MM);
            if off && length < ALIGNMENT_MM {
                runs.remove(0);
            }
        }
        if !hpgl {
            for p in runs.iter().flatten() {
                let (lo, hi) = AREA_MM;
                if p.x < lo || p.y < lo || p.x > hi || p.y > hi {
                    out.push(format!(
                        "area: {name} cuts outside the cutting area at {p:?}"
                    ));
                    break;
                }
            }
        }

        // The same lines, both ways round.
        let near_sent = Near::of(&runs);
        // What a steered blade cuts while it turns into a line is in the
        // waste, and counts as neither extra nor twice.
        let lead = if offset > 0.0 { LEAD_MM } else { 0.0 };
        let (d, p, n) = farthest(&design, &near_sent);
        if n > 0 {
            out.push(format!(
                "lines: {name} misses {n} points of the design, {d:.3} mm at {:.1}, {:.1}",
                p.x, p.y
            ));
        }
        let runs: Vec<Vec<Point>> = runs.iter().map(|r| after(r, lead)).collect();
        let (d, p, n) = farthest(&runs, &near_design);
        if n > 0 {
            out.push(format!(
                "lines: {name} sends {n} points that are not in the design, {d:.3} mm at {:.1}, {:.1}",
                p.x, p.y
            ));
        }
        if !wanted.pen {
            cuts.push((sent.step, runs));
        }
    }
    // No cut line twice, on each sheet.
    while let Some((first, _)) = cuts.first().cloned() {
        let (sheet, rest): (Vec<_>, Vec<_>) = cuts
            .into_iter()
            .partition(|(step, _)| same_sheet(first, *step));
        let runs: Vec<Vec<Point>> = sheet.into_iter().flat_map(|(_, runs)| runs).collect();
        out.extend(run_twice(&runs));
        cuts = rest;
    }
    out
}

/// Every sample through `preset`.
fn check_all(preset: &'static str) {
    each_design(|design| {
        let case = frozen(design.id, preset);
        let found = problems(&case);
        assert!(found.is_empty(), "{} on {preset}: {found:#?}", design.id);
    });
}

#[test]
fn a_cameo_2_gets_every_sample_as_designed() {
    check_all(GPGL);
}

#[test]
fn an_hpgl_cutter_gets_every_sample_as_designed() {
    check_all(HPGL);
}

/// How far the tip may leave a dash, mm: it is rounded to plotter steps
/// where it drops and again where it turns.
const DASH_MM: f64 = 0.07;

/// The paper between the dashes of a fold line holds both sides together.
/// A steered blade turns at the start of each dash with its tip on that
/// spot, so it cuts the dash and leaves the gap.
#[test]
fn a_steered_blade_leaves_the_paper_between_the_dashes() {
    for (id, count) in [
        ("folded-paper-star", 684),
        ("tape-labels-paper", 204),
        ("make-something", 10),
    ] {
        let case = frozen(id, HPGL);
        let mut heading = Vec2::new(0.0, -1.0);
        let (mut dashes, mut cut) = (0, 0);
        for (sent, wanted) in case.sent.iter().zip(&case.wanted) {
            // Only the dashes of these designs are open lines for the blade.
            let lines: Vec<kurbo::Line> = wanted
                .lines
                .iter()
                .filter(|l| !wanted.pen && l.first() != l.last())
                .map(|l| kurbo::Line::new(l[0], l[l.len() - 1]))
                .collect();
            dashes += lines.len();
            let offset = if wanted.pen { 0.0 } else { sent.offset_mm };
            for run in read_hpgl(&sent.bytes).runs {
                let way = tip(&run, offset, &mut heading);
                // No point of the way is off the dash, the turn before it
                // counted.
                let off = |l: &kurbo::Line| {
                    let far = way
                        .iter()
                        .map(|p| l.nearest(*p - sent.moved, 0.0).distance_sq);
                    far.fold(0.0, f64::max).sqrt()
                };
                cut += usize::from(lines.iter().any(|l| off(l) <= DASH_MM));
            }
        }
        assert_eq!(dashes, count, "{id}");
        assert_eq!(cut, count, "{id}: dashes cut without touching the gaps");
    }
}

/// Replaces the first `from` in the bytes of step `i`.
fn replaced(case: &mut Case, i: usize, from: &str, to: &str) {
    let text = String::from_utf8(case.sent[i].bytes.clone()).unwrap();
    assert!(text.contains(from), "no {from:?}");
    case.sent[i].bytes = text.replacen(from, to, 1).into_bytes();
}

/// The first `M` with its `D` commands, ETX after each.
fn first_path(case: &Case, i: usize) -> String {
    let text = String::from_utf8(case.sent[i].bytes.clone()).unwrap();
    let from = text.find("\u{3}M").unwrap() + 1;
    let rest = &text[from..];
    let end = rest[1..]
        .find("\u{3}M")
        .or_else(|| rest.find("\u{3}H"))
        .unwrap();
    rest[..=end + 1].to_string()
}

/// Every rule sees its mistake. The sample has a pen step and two blade
/// steps.
#[test]
fn a_planted_mistake_is_found() {
    let id = "tape-labels-paper";
    let gpgl = frozen(id, GPGL);
    let hpgl = frozen(id, HPGL);
    let copy = |c: &Case| Case {
        id: c.id,
        preset: c.preset,
        job: c.job.clone(),
        mirrored: c.mirrored.clone(),
        wanted: c.wanted.clone(),
        sent: c.sent.clone(),
    };
    let pen = gpgl.wanted.iter().position(|w| w.pen).unwrap();
    let blade = gpgl.wanted.iter().position(|w| !w.pen).unwrap();
    let see = |case: &Case, rule: &str, what: &str| {
        let found = problems(case);
        assert!(
            found.iter().any(|f| f.starts_with(rule)),
            "{} {what}: {rule} not seen in {found:#?}",
            case.id
        );
    };
    let plant = |rule: &str, what: &str, f: &dyn Fn(&mut Case)| {
        let mut case = copy(&gpgl);
        f(&mut case);
        see(&case, rule, what);
    };
    plant("lines", "a path is left out", &|c| {
        let path = first_path(c, blade);
        replaced(c, blade, &path, "");
    });
    plant("lines", "a line too much", &|c| {
        replaced(
            c,
            blade,
            "\u{3}H\u{3}",
            "\u{3}M200,200\u{3}D200,600\u{3}H\u{3}",
        );
    });
    plant("twice", "a path twice", &|c| {
        let path = first_path(c, blade);
        replaced(c, blade, &path, &path.repeat(2));
    });
    plant("order", "the steps swapped", &|c| c.sent.swap(pen, blade));
    plant("tool", "a pen with a knife's offset", &|c| {
        replaced(c, pen, "FC0\u{3}", "FC18\u{3}");
    });
    plant("tool", "a force too high", &|c| {
        c.sent[blade].force = 34;
    });
    plant("area", "a point in the margin of the mat", &|c| {
        replaced(c, blade, "\u{3}H\u{3}", "\u{3}M40,40\u{3}D40,80\u{3}H\u{3}");
    });
    plant("area", "a point off the mat", &|c| {
        replaced(c, blade, "\u{3}H\u{3}", "\u{3}M7000,40\u{3}H\u{3}");
    });
    plant("end", "no H", &|c| {
        replaced(c, blade, "\u{3}H\u{3}", "\u{3}")
    });
    plant("end", "something after H", &|c| {
        replaced(c, blade, "\u{3}H\u{3}", "\u{3}H\u{3}FN0\u{3}");
    });
    plant("forbidden", "FB", &|c| {
        replaced(c, blade, "FN0\u{3}", "FN0\u{3}FB1,1\u{3}");
    });
    plant("forbidden", "TB72", &|c| {
        replaced(c, blade, "FN0\u{3}", "FN0\u{3}TB72,1\u{3}");
    });
    plant("lines", "the design has a line more", &|c| {
        let line = vec![Point::new(150.0, 2.0), Point::new(160.0, 2.0)];
        c.wanted[blade].lines.push(line);
    });

    let mut case = copy(&hpgl);
    // The second path without its PU: the blade stays down on the way there.
    let text = String::from_utf8(case.sent[blade].bytes.clone()).unwrap();
    let second = text.match_indices("PU;PA").nth(1).unwrap().0;
    case.sent[blade].bytes.drain(second..second + 3);
    see(&case, "lines", "a move with the blade down");
    let mut case = copy(&hpgl);
    case.sent[blade].offset_mm = 0.0;
    see(&case, "lines", "no blade steering");
    let mut case = copy(&hpgl);
    replaced(&mut case, blade, "; ", ";");
    see(&case, "end", "no padding");
    let mut case = copy(&hpgl);
    case.sent[blade].moved += Vec2::new(0.3, 0.0);
    see(&case, "lines", "a step out of place");

    // A mirrored cut that is not mirrored.
    let mut case = frozen("eat-sleep-make-repeat", GPGL);
    assert!(!case.mirrored.is_empty());
    case.mirrored.clear();
    see(&case, "lines", "not mirrored");
}
