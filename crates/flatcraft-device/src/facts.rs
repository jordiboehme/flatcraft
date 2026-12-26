//! Reads extent, speed and force back from the bytes of a checked job.
//!
//! Clean-room: written only from `docs/protocol/gpgl.md` (sections 2, 3, 9 and 10) and
//! `docs/protocol/hpgl.md` (sections 2 to 5 and 8).
//!
//! Every command the safety check allows is named here as a move, a value or a setting that
//! moves nothing. A command that is none of these, a setup that is missing or late, or a
//! command that makes the coordinates mean something else gives no facts at all. So a box
//! that comes out holds every move and draw except the end of the job: `H`, the closing `PU0,0`,
//! or the stop behind the last cut of a roll. A stop anywhere but at the carriage 0 and inside the
//! feed of the box gives no facts.

use crate::gpgl::safety::split_feed_block;
use crate::hpgl::{split_commands, trailer};
use crate::profile::{GpglDialect, HpglVariant, JobLanguage};

/// What the bytes of a checked job do, in device units.
#[derive(Debug, Clone, PartialEq)]
pub struct JobFacts {
    /// Lowest and highest value over every move and draw, across the
    /// carriage and in the feed direction. The end of the job is not in it:
    /// `H`, the closing `PU0,0`, or the stop behind the last cut of a roll.
    pub x: [u32; 2],
    pub y: [u32; 2],
    /// How far the tool travels while it is down, in units.
    pub drawn: f64,
    /// How many separate lines that is: how often the tool goes down and
    /// then travels.
    pub strokes: usize,
    /// The first line, unless it has more points than an alignment cut: what follows it can
    /// be told apart.
    pub first_line: Option<FirstLine>,
    /// Every speed in order (`!`, or `VS`); empty when the job sends none. The first is that
    /// of the setup, and a job that slows down at corners has more. It is not known whether
    /// one also sets the speed with the tool up (gpgl.md question 24, hpgl.md question 13).
    pub speeds: Vec<u16>,
    /// How many of them come inside a line: after the move to its start and before its last
    /// draw, also when the speed stays the same. With `FC18` a Cameo 2 goes to the left edge
    /// of the mat and back there, in the middle of the cut (gpgl.md section 7).
    pub speeds_in_lines: usize,
    /// Every `FX` in order; empty for HPGL.
    pub forces: Vec<u8>,
    /// The last `FC`; `None` for HPGL.
    pub fc: Option<u16>,
    /// `Z` as (x, y); `None` for HPGL.
    pub work_area: Option<(u32, u32)>,
    /// `TG`; only Cameo3+ and Cameo4+.
    pub mat_code: Option<u8>,
}

/// The most points a [`FirstLine`] has: more than the alignment cut with its arc
/// (`flatcraft_path::align`), and a bound for what a long first line keeps in memory.
const MAX_FIRST_LINE: usize = 64;

/// The first line of a job, up to where the tool goes up, and the box of the rest. Points are
/// (x, y).
#[derive(Debug, Clone, PartialEq)]
pub struct FirstLine {
    /// Its points in order, two at least and no two alike in a row.
    pub points: Vec<(u32, u32)>,
    /// `x` and `y` of [`JobFacts`] without this line and the move to its start; `None` when
    /// nothing else moves.
    pub rest: Option<[[u32; 2]; 2]>,
}

/// The facts of `bytes`, or `None` when they move nowhere or cannot be read in full.
pub(crate) fn read(bytes: &[u8], language: JobLanguage, swap_xy: bool) -> Option<JobFacts> {
    match language {
        JobLanguage::Gpgl(dialect) => read_gpgl(bytes, dialect),
        JobLanguage::Hpgl(variant) => read_hpgl(bytes, variant, swap_xy),
    }
}

/// `[x, y]` of a box, once there is a point.
type Area = Option<[[u32; 2]; 2]>;

fn widen(area: &mut Area, (x, y): (u32, u32)) {
    let [ax, ay] = area.get_or_insert([[x, x], [y, y]]);
    for (range, v) in [(ax, x), (ay, y)] {
        range[0] = range[0].min(v);
        range[1] = range[1].max(v);
    }
}

/// The facts read so far.
#[derive(Default)]
struct Reader {
    area: Area,
    /// The first line, while it has no more than [`MAX_FIRST_LINE`] points.
    first: Option<Vec<(u32, u32)>>,
    /// The box without the first draw and the move to its start.
    rest: Area,
    /// Where the last point was.
    at: Option<(u32, u32)>,
    drawn: f64,
    strokes: usize,
    /// The tool travelled since it went down.
    in_stroke: bool,
    speeds: Vec<u16>,
    /// Speeds since the last move or draw. They are inside a line when a draw follows.
    speeds_waiting: usize,
    speeds_in_lines: usize,
    forces: Vec<u8>,
    fc: Option<u16>,
    work_area: Option<(u32, u32)>,
    mat_code: Option<u8>,
}

impl Reader {
    /// A move with the tool up.
    fn go(&mut self, x: u32, y: u32) {
        self.lift();
        widen(&mut self.area, (x, y));
        self.at = Some((x, y));
        if self.strokes > 0 {
            widen(&mut self.rest, (x, y));
        }
    }

    /// The way home: up, to a place that is not in the box.
    fn go_home(&mut self) {
        self.lift();
        self.at = None;
    }

    /// The job stops behind its last cut: up, to the side at a feed the job already had. `None`
    /// for any other place.
    fn stop_at(&mut self, x: u32, y: u32) -> Option<()> {
        let [_, feed] = self.area?;
        if x != 0 || !(feed[0]..=feed[1]).contains(&y) {
            return None;
        }
        self.go_home();
        Some(())
    }

    /// The tool goes up, or stays there.
    fn lift(&mut self) {
        // Nothing was drawn from the last place, so the first line does not start there.
        if let Some(at) = self.at.filter(|_| self.strokes == 0) {
            widen(&mut self.rest, at);
        }
        self.in_stroke = false;
        self.speeds_waiting = 0;
    }

    /// A move with the tool down. `None` when nobody knows where it starts.
    fn draw(&mut self, x: u32, y: u32) -> Option<()> {
        let from = self.at?;
        let to = (x, y);
        self.speeds_in_lines += std::mem::take(&mut self.speeds_waiting);
        let far = f64::from(x.abs_diff(from.0)).hypot(f64::from(y.abs_diff(from.1)));
        if far > 0.0 {
            if self.strokes == 0 {
                self.first = Some(vec![from, to]);
            } else if self.strokes == 1 && self.in_stroke {
                match &mut self.first {
                    Some(points) if points.len() < MAX_FIRST_LINE => points.push(to),
                    first => *first = None,
                }
            } else {
                widen(&mut self.rest, from);
                widen(&mut self.rest, to);
            }
            self.strokes += usize::from(!self.in_stroke);
            self.in_stroke = true;
            self.drawn += far;
        }
        widen(&mut self.area, to);
        self.at = Some(to);
        Some(())
    }

    fn speed(&mut self, speed: u16) {
        self.speeds.push(speed);
        self.speeds_waiting += usize::from(self.at.is_some());
    }

    fn finish(self) -> Option<JobFacts> {
        let [x, y] = self.area?;
        Some(JobFacts {
            x,
            y,
            drawn: self.drawn,
            strokes: self.strokes,
            first_line: self.first.map(|points| FirstLine {
                points,
                rest: self.rest,
            }),
            speeds: self.speeds,
            speeds_in_lines: self.speeds_in_lines,
            forces: self.forces,
            fc: self.fc,
            work_area: self.work_area,
            mat_code: self.mat_code,
        })
    }
}

/// An unsigned decimal; `None` for anything else and for a number too big for `T`.
fn number<T: TryFrom<u32>>(b: &[u8]) -> Option<T> {
    if b.is_empty() {
        return None;
    }
    let n = b.iter().try_fold(0u32, |n, d| {
        let digit = d.is_ascii_digit().then(|| u32::from(d - b'0'))?;
        n.checked_mul(10)?.checked_add(digit)
    })?;
    T::try_from(n).ok()
}

/// The pairs of a comma list, as written: at least one, never half a pair.
fn pairs(b: &[u8]) -> Option<Vec<(u32, u32)>> {
    let numbers: Vec<u32> = b.split(|c| *c == b',').map(number).collect::<Option<_>>()?;
    let (pairs, rest) = numbers.as_chunks::<2>();
    rest.is_empty()
        .then(|| pairs.iter().map(|[a, b]| (*a, *b)).collect())
}

/// Exactly one pair, as written.
fn pair(b: &[u8]) -> Option<(u32, u32)> {
    match pairs(b)?[..] {
        [p] => Some(p),
        _ => None,
    }
}

/// Keeps the one value a job may give. A second one that differs cannot be shown.
fn only<T: PartialEq>(slot: &mut Option<T>, value: T) -> Option<()> {
    if slot.as_ref().is_some_and(|old| *old != value) {
        return None;
    }
    *slot = Some(value);
    Some(())
}

/// What a GPGL job has set up so far. FlatCraft sends all of it before the first `M`
/// (gpgl.md sections 9 and 10); the work area, mat code, speed, force and `FC` are in the
/// [`Reader`].
#[derive(Default)]
struct Setup {
    /// `FN0` came.
    portrait: bool,
    /// `TB50,0` came.
    tb50: bool,
    /// `\0,0` came: the numbers count from the corner of the medium.
    origin: bool,
    /// A move since the start or the last `H` said where the head is, so the start of the
    /// next draw is known.
    placed: bool,
    /// The first `D` came.
    drawn: bool,
}

impl Setup {
    /// Whether an `M` may come: it is known what its numbers mean.
    fn can_move(&self, job: &Reader, dialect: GpglDialect) -> bool {
        self.portrait
            && self.tb50
            && self.origin
            && job.work_area.is_some()
            && (dialect == GpglDialect::Cameo12 || job.mat_code.is_some())
    }

    /// Whether a `D` may come: it is known where it starts (`placed` needs a move, so
    /// [`Self::can_move`] held) and how it cuts.
    fn can_draw(&self, job: &Reader) -> bool {
        self.placed && !job.speeds.is_empty() && !job.forces.is_empty() && job.fc.is_some()
    }
}

fn read_gpgl(bytes: &[u8], dialect: GpglDialect) -> Option<JobFacts> {
    const INIT: &[u8] = b"\x1b\x04";
    const ETX: u8 = 0x03;
    let mut job = Reader::default();
    let mut setup = Setup::default();
    // Every command but the init ends with ETX, also the last one.
    // The feed block of a roll is no part of the cut (gpgl.md section 9).
    let block = split_feed_block(bytes);
    let commands = block.map_or(bytes, |(body, _)| body).strip_prefix(INIT)?;
    for command in commands.strip_suffix(&[ETX])?.split(|b| *b == ETX) {
        gpgl_command(command, dialect, &mut job, &mut setup)?;
    }
    if let Some((_, end)) = block {
        job.stop_at(0, u32::try_from(end).ok()?)?;
    }
    job.finish()
}

/// Reads one GPGL command without its ETX. `None` when it cannot be read.
fn gpgl_command(
    command: &[u8],
    dialect: GpglDialect,
    job: &mut Reader,
    setup: &mut Setup,
) -> Option<()> {
    // The tool argument of speed and force, and the last two values of `FC` (gpgl.md section 10).
    let (tool, fc_tool): (&[u8], &[u8]) = match dialect {
        GpglDialect::Cameo12 => (b"", b""),
        GpglDialect::Cameo3Plus | GpglDialect::Cameo4Plus => (b",1", b",1,1"),
    };
    match command {
        b"FN0" => setup.portrait = true,
        b"TB50,0" => setup.tb50 = true,
        // Any other corner would shift every coordinate.
        b"\\0,0" => setup.origin = true,
        // Settings that move nothing: track enhancing, line type, lift, corners, tool holder
        // and acceleration.
        b"FY0" | b"FY1" | b"L0" | b"FE0,0" | b"FE0,1" | b"FF0,0,0" | b"FF0,0,1" | b"J1"
        | b"TJ0" | b"TJ3" => {}
        // The way home. Where home is, is not in the bytes.
        b"H" => {
            setup.placed = false;
            job.go_home();
        }
        [b'M', at @ ..] => {
            let (y, x) = pair(at).filter(|_| setup.can_move(job, dialect))?;
            job.go(x, y);
            setup.placed = true;
        }
        [b'D', to @ ..] => {
            if !setup.can_draw(job) {
                return None;
            }
            setup.drawn = true;
            for (y, x) in pairs(to)? {
                job.draw(x, y)?;
            }
        }
        [b'Z', size @ ..] => {
            let (y, x) = pair(size)?;
            only(&mut job.work_area, (x, y))?;
        }
        [b'!', speed @ ..] => job.speed(number(speed.strip_suffix(tool)?)?),
        [b'F', b'X', force @ ..] => job.forces.push(number(force.strip_suffix(tool)?)?),
        [b'F', b'C', fc @ ..] => {
            let fc = Some(number(fc.strip_suffix(fc_tool)?)?);
            // `FC0` and then the real value is the setup of Cameo3+ and Cameo4+. Once the
            // knife cut, another value would hide the one it cut with.
            if setup.drawn && fc != job.fc {
                return None;
            }
            job.fc = fc;
        }
        [b'T', b'G', code @ ..] => only(&mut job.mat_code, number(code)?)?,
        // `TB50,1` (landscape, the axes mean something else), another `\`, or a command
        // this reader does not know.
        _ => return None,
    }
    Some(())
}

fn read_hpgl(bytes: &[u8], variant: HpglVariant, swap_xy: bool) -> Option<JobFacts> {
    let jinka = variant == HpglVariant::JinkaPage;
    let mut job = Reader::default();
    // Every path starts with the tool up (hpgl.md section 5).
    let mut down = false;
    let point = |job: &mut Reader, down: bool, (a, b): (u32, u32)| {
        let (x, y) = if swap_xy { (b, a) } else { (a, b) };
        if down {
            job.draw(x, y)
        } else {
            job.go(x, y);
            Some(())
        }
    };
    let mut pieces = split_commands(bytes).into_iter().peekable();
    while let Some(piece) = pieces.next() {
        let Some(end) = piece.iter().position(|b| *b == b';') else {
            // The padding after the last command.
            if piece == trailer(variant) && pieces.peek().is_none() {
                continue;
            }
            return None;
        };
        match &piece[..end] {
            // Init, tool select, tool up and down in place, and the Jinka page end.
            b"IN" | b"SP1" | b"SP0" | b"PG" => {}
            b"PU" => {
                down = false;
                job.lift();
            }
            b"PD" => down = true,
            [b'V', b'S', speed @ ..] => job.speed(number(speed)?),
            [b'P', b'A', to @ ..] => {
                for to in pairs(to)? {
                    point(&mut job, down, to)?;
                }
            }
            [b'P', b'U', to @ ..] => {
                let to = pair(to)?;
                // The end of the job: the only `PU` with a point of the PA forms, and the last
                // one of the Jinka page form (hpgl.md section 8).
                let end = !jinka || pieces.peek().is_some_and(|next| next.starts_with(b"PG;"));
                down = false;
                if !end {
                    point(&mut job, false, to)?;
                } else if to == (0, 0) {
                    job.go_home();
                } else {
                    let (x, y) = if swap_xy { (to.1, to.0) } else { to };
                    job.stop_at(x, y)?;
                }
            }
            [b'P', b'D', to @ ..] if jinka => point(&mut job, true, pair(to)?)?,
            // A command this reader does not know.
            _ => return None,
        }
    }
    job.finish()
}
