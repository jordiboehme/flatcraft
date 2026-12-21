//! Reads extent, speed and force back from the bytes of a checked job.
//!
//! Clean-room: written only from `docs/protocol/gpgl.md` (sections 2, 3, 9 and 10) and
//! `docs/protocol/hpgl.md` (sections 2 to 5 and 8).
//!
//! Every command the safety check allows is named here as a move, a value or a setting that
//! moves nothing. A command that is none of these, a setup that is missing or late, or a
//! command that makes the coordinates mean something else gives no facts at all. So a box
//! that comes out holds every move and draw except the way home: `H`, or the closing
//! `PU0,0`. A last Jinka `PU` to any other point is in the box.

use crate::hpgl::{split_commands, trailer};
use crate::profile::{GpglDialect, HpglVariant, JobLanguage};

/// What the bytes of a checked job do, in device units.
#[derive(Debug, Clone, PartialEq)]
pub struct JobFacts {
    /// Lowest and highest value over every move and draw, across the
    /// carriage and in the feed direction. The way home (`H`, or the closing
    /// `PU0,0`) is not in it; a last Jinka `PU` to any other point is.
    pub x: [u32; 2],
    pub y: [u32; 2],
    /// How far the tool travels while it is down, in units.
    pub drawn: f64,
    /// How many separate lines that is: how often the tool goes down and
    /// then travels.
    pub strokes: usize,
    /// Every speed in order (`!`, or `VS`); empty when the job sends none.
    pub speeds: Vec<u16>,
    /// Every `FX` in order; empty for HPGL.
    pub forces: Vec<u8>,
    /// The last `FC`; `None` for HPGL.
    pub fc: Option<u16>,
    /// `Z` as (x, y); `None` for HPGL.
    pub work_area: Option<(u32, u32)>,
    /// `TG`; only Cameo3+ and Cameo4+.
    pub mat_code: Option<u8>,
}

/// The facts of `bytes`, or `None` when they move nowhere or cannot be read in full.
pub(crate) fn read(bytes: &[u8], language: JobLanguage, swap_xy: bool) -> Option<JobFacts> {
    match language {
        JobLanguage::Gpgl(dialect) => read_gpgl(bytes, dialect),
        JobLanguage::Hpgl(variant) => read_hpgl(bytes, variant, swap_xy),
    }
}

/// The facts read so far.
#[derive(Default)]
struct Reader {
    /// `[x, y]` of the box, once there is a point.
    area: Option<[[u32; 2]; 2]>,
    /// Where the last point was.
    at: Option<(u32, u32)>,
    drawn: f64,
    strokes: usize,
    /// The tool travelled since it went down.
    in_stroke: bool,
    speeds: Vec<u16>,
    forces: Vec<u8>,
    fc: Option<u16>,
    work_area: Option<(u32, u32)>,
    mat_code: Option<u8>,
}

impl Reader {
    /// A move with the tool up.
    fn go(&mut self, x: u32, y: u32) {
        self.in_stroke = false;
        self.point(x, y);
    }

    /// The way home: up, to a place that is not in the box.
    fn go_home(&mut self) {
        self.in_stroke = false;
        self.at = None;
    }

    /// A move with the tool down. `None` when nobody knows where it starts.
    fn draw(&mut self, x: u32, y: u32) -> Option<()> {
        let (from_x, from_y) = self.at?;
        let far = f64::from(x.abs_diff(from_x)).hypot(f64::from(y.abs_diff(from_y)));
        if far > 0.0 {
            self.strokes += usize::from(!self.in_stroke);
            self.in_stroke = true;
            self.drawn += far;
        }
        self.point(x, y);
        Some(())
    }

    fn point(&mut self, x: u32, y: u32) {
        self.at = Some((x, y));
        let [ax, ay] = self.area.get_or_insert([[x, x], [y, y]]);
        for (range, v) in [(ax, x), (ay, y)] {
            range[0] = range[0].min(v);
            range[1] = range[1].max(v);
        }
    }

    fn finish(self) -> Option<JobFacts> {
        let [x, y] = self.area?;
        Some(JobFacts {
            x,
            y,
            drawn: self.drawn,
            strokes: self.strokes,
            speeds: self.speeds,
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
    let commands = bytes.strip_prefix(INIT)?;
    for command in commands.strip_suffix(&[ETX])?.split(|b| *b == ETX) {
        gpgl_command(command, dialect, &mut job, &mut setup)?;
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
        [b'!', speed @ ..] => job.speeds.push(number(speed.strip_suffix(tool)?)?),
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
                job.in_stroke = false;
            }
            b"PD" => down = true,
            [b'V', b'S', speed @ ..] => job.speeds.push(number(speed)?),
            [b'P', b'A', to @ ..] => {
                for to in pairs(to)? {
                    point(&mut job, down, to)?;
                }
            }
            // The way home of the PA forms, the only `PU` with a point they have.
            b"PU0,0" if !jinka => {
                down = false;
                job.go_home();
            }
            [b'P', b'U', to @ ..] if jinka => {
                let to = pair(to)?;
                // The last `PU` is the way home. The safety check allows any point there
                // (hpgl.md section 8), and one that is not 0,0 is a move like the others.
                let last = pieces.peek().is_some_and(|next| next.starts_with(b"PG;"));
                if !(last && to == (0, 0)) {
                    point(&mut job, false, to)?;
                }
            }
            [b'P', b'D', to @ ..] if jinka => point(&mut job, true, pair(to)?)?,
            // A command this reader does not know.
            _ => return None,
        }
    }
    job.finish()
}
