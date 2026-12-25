//! The HPGL allowlist (hpgl.md section 8), the last check before an HPGL job is written.
//!
//! It works on raw bytes only and does not trust the emitter. It decides in this order, and
//! the first step that applies gives the result:
//!
//! 1. [`SafetyError::ForbiddenHpgl`] when the file holds a token of hpgl.md section 4: any
//!    `ESC` byte anywhere, any `@` byte (except the two `@` of the Vevor padding at the
//!    padding place of the padded form), or `FS`, `FC`, `ZO`, `TO` or `PR` at the start of
//!    the file or right after a `;` or an LF.
//! 2. `Ok` when the whole file parses as the job grammar of hpgl.md section 5 for its form.
//!    The five PA forms:
//!
//!    ```text
//!    job  = "IN;" [ "SP1;" ] [ "VS" v ";" ] { path } [ "VS" v ";" ] end [ "SP0;" ] trailer
//!    path = [ "VS" v ";" ] "PU;" "PA" point ";" "PD;" draw { [ "VS" v ";" ] draw }
//!    draw = "PA" point { "," point } ";"
//!    end  = "PU" point ";"
//!    ```
//!
//!    `SP1;` and `SP0;` belong to the pen select form only, and there both must be. A `PA` of
//!    a draw holds 1 to [`MAX_PA_POINTS`] points (exactly 1 in the line forms). Numbers are 1
//!    to [`MAX_DIGITS`] ASCII digits. `VS` is 1 to 1000. A path has a `VS` only when the setup
//!    has one, and never above it. The `VS` before the end has the value of the one in the
//!    setup and stands only where the last path ended slower. In the line forms every `;` is followed by the form's line
//!    end (LF, or CR LF in the CR LF form); in the other forms there is no line end. The
//!    trailer is one space, or the Vevor padding in the padded form.
//!
//!    The Jinka page form:
//!
//!    ```text
//!    job  = "IN;" { "PU" point ";" "PD" point ";" { "PD" point ";" } } end "PG;" CR LF
//!    ```
//!
//!    The point of the end, in every form, is `0,0`, or one of its numbers is 0 and the other one
//!    is not below the smallest and not above the largest number at the same place in the points
//!    of the paths (the end behind the last cut of a roll). Any other end is refused.
//! 3. [`SafetyError::HpglNotTerminated`] when the file is a clean prefix of a valid job: it
//!    ends right after a complete command and its line end, or inside the trailer after the
//!    last command, or is empty, and everything so far fits.
//! 4. [`SafetyError::Unrecognised`] for everything else.

use super::{MAX_DIGITS, line_end, points_per_command, trailer};
use crate::gpgl::SafetyError;
use crate::profile::{HPGL_SPEED_RANGE, HpglVariant};

const ESC: u8 = 0x1b;
const LF: u8 = b'\n';
const CR: u8 = b'\r';
/// The mnemonics of hpgl.md section 4, looked for at the start and after `;` or LF.
const FORBIDDEN: [&[u8]; 5] = [b"FS", b"FC", b"ZO", b"TO", b"PR"];
/// At most this many bytes of a token are shown in an error.
const SHOW_MAX: usize = 40;

/// The bytes as text: printable ASCII as is, every other byte as `\xNN`.
fn show(bytes: &[u8]) -> String {
    let mut s = String::new();
    for &b in bytes.iter().take(SHOW_MAX) {
        match b {
            0x20..=0x7e => s.push(char::from(b)),
            _ => s.push_str(&format!("\\x{b:02x}")),
        }
    }
    if bytes.len() > SHOW_MAX {
        s.push_str("...");
    }
    s
}

/// The places of the two `@` of `@ @` at the padding place of the padded form: right after the
/// line end of the last command, when that command is a `PU` with a point, the end command
/// (hpgl.md section 8). Whether the point is a good one is for the grammar. Only these two `@`
/// are left to the grammar (step 1); every other `@` is forbidden, also one after an earlier end
/// command.
fn padding_at_signs(bytes: &[u8], variant: HpglVariant) -> [Option<usize>; 2] {
    if variant != HpglVariant::LinePerCommandPadded {
        return [None, None];
    }
    // The padding holds no `;`, so the last `;` ends the last command.
    let Some(p) = bytes
        .iter()
        .rposition(|b| *b == b';')
        .map(|i| i + 1 + usize::from(bytes.get(i + 1) == Some(&LF)))
    else {
        return [None, None];
    };
    let last = split_commands(&bytes[..p]).pop();
    let is_end = last
        .and_then(|c| c.strip_prefix(b"PU")?.strip_suffix(b";\n"))
        .is_some_and(|at| point(at).is_some());
    if !is_end || bytes.get(p) != Some(&b'@') {
        return [None, None];
    }
    let second =
        (bytes.get(p + 1) == Some(&b' ') && bytes.get(p + 2) == Some(&b'@')).then_some(p + 2);
    [Some(p), second]
}

/// The first forbidden token of the file, named for the error.
fn forbidden(bytes: &[u8], variant: HpglVariant) -> Option<String> {
    let padding = padding_at_signs(bytes, variant);
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            ESC => return Some("ESC".into()),
            b'@' if !padding.contains(&Some(i)) => return Some("@".into()),
            _ => {}
        }
        let at_start = i == 0 || matches!(bytes[i - 1], b';' | LF);
        let rest = &bytes[i..];
        if at_start && FORBIDDEN.iter().any(|f| rest.starts_with(f)) {
            let end = rest
                .iter()
                .position(|c| matches!(*c, b';' | LF))
                .unwrap_or(rest.len());
            return Some(show(&rest[..end]));
        }
    }
    None
}

/// The file cut into commands. Each piece is a command up to and including its `;`, plus
/// the line end right after it when there is one: an LF, or a CR LF (a CR alone stays out).
/// A remainder without `;` (the padding, the Vevor padding, or a cut command) is the last
/// piece.
pub fn split_commands(bytes: &[u8]) -> Vec<&[u8]> {
    let mut pieces = Vec::new();
    let mut pos = 0;
    while let Some(i) = bytes[pos..].iter().position(|b| *b == b';') {
        let mut end = pos + i + 1;
        if bytes.get(end) == Some(&LF) {
            end += 1;
        } else if bytes.get(end) == Some(&CR) && bytes.get(end + 1) == Some(&LF) {
            end += 2;
        }
        pieces.push(&bytes[pos..end]);
        pos = end;
    }
    if pos < bytes.len() {
        pieces.push(&bytes[pos..]);
    }
    pieces
}

/// One command of the grammar, without its `;`.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Cmd {
    In,
    Sp1,
    Sp0,
    /// `VS` with this speed.
    Vs(u32),
    Pu,
    Pd,
    /// `PA` with this many points, and the numbers they lie between.
    Pa(usize, Box2),
    /// `PU<x>,<y>` with one point: the job end, and in the Jinka page form also the move to a
    /// path.
    PuAt(Point),
    /// `PD<x>,<y>` with one point (the Jinka page form).
    PdAt(Point),
    /// `PG` (the Jinka page form).
    Pg,
}

/// An unsigned decimal of 1 to [`MAX_DIGITS`] digits.
fn number(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > MAX_DIGITS || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(b.iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0')))
}

/// A point as written: its first and its second number.
type Point = [u32; 2];

/// The lowest and the highest number at each place of some points.
type Box2 = [[u32; 2]; 2];

/// `area` with the point `p` in it.
fn with(area: Option<Box2>, p: Point) -> Box2 {
    let Some(mut area) = area else {
        return p.map(|n| [n, n]);
    };
    for (range, n) in area.iter_mut().zip(p) {
        *range = [range[0].min(n), range[1].max(n)];
    }
    area
}

/// The number of points of a comma list of numbers and the numbers they lie between, `None` for
/// an odd count or a bad number.
fn points(list: &[u8]) -> Option<(usize, Box2)> {
    let mut parts = list.split(|c| *c == b',');
    let (mut count, mut area) = (0usize, None);
    while let Some(first) = parts.next() {
        let p = [number(first)?, number(parts.next()?)?];
        area = Some(with(area, p));
        count += 1;
    }
    Some((count, area?))
}

/// Exactly one point.
fn point(list: &[u8]) -> Option<Point> {
    match points(list)? {
        (1, [[x, _], [y, _]]) => Some([x, y]),
        _ => None,
    }
}

/// Whether a job may end at `at` after paths that lie in `cut` (hpgl.md section 8): back at 0,0,
/// or at the side and no further than the job already was. The check does not know which number
/// is the feed.
fn is_an_end([x, y]: Point, cut: Option<Box2>) -> bool {
    let inside = |n: u32, [low, high]: [u32; 2]| (low..=high).contains(&n);
    (x, y) == (0, 0)
        || cut.is_some_and(|[xs, ys]| (y == 0 && inside(x, xs)) || (x == 0 && inside(y, ys)))
}

/// Reads one command body. A `PU` with a point is the job end in the PA forms; the Jinka page
/// form reads every `PU` and `PD` with a point as one point move.
fn command(body: &[u8], jinka: bool) -> Option<Cmd> {
    match body {
        b"IN" => return Some(Cmd::In),
        b"SP1" => return Some(Cmd::Sp1),
        b"SP0" => return Some(Cmd::Sp0),
        b"PU" => return Some(Cmd::Pu),
        b"PD" => return Some(Cmd::Pd),
        b"PG" => return Some(Cmd::Pg),
        _ => {}
    }
    if let Some(v) = body.strip_prefix(b"VS") {
        let [min, max] = HPGL_SPEED_RANGE.map(u32::from);
        return number(v).filter(|v| (min..=max).contains(v)).map(Cmd::Vs);
    }
    if let Some(r) = body.strip_prefix(b"PA") {
        return points(r).map(|(count, area)| Cmd::Pa(count, area));
    }
    if let Some(r) = body.strip_prefix(b"PU") {
        return point(r).map(Cmd::PuAt);
    }
    if let Some(r) = body.strip_prefix(b"PD").filter(|_| jinka) {
        return point(r).map(Cmd::PdAt);
    }
    None
}

/// Where the parser stands in the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Start,
    AfterIn,
    AfterSp1,
    /// After the `VS` of the setup.
    AfterVs,
    /// After the `VS` of the first path, right behind the one of the setup: only its `PU;`
    /// may come.
    AfterFirstPathVs,
    /// After a path's `PU;`, or in the Jinka page form after a `PU<x>,<y>`.
    AfterPu,
    /// After the `PA` of a path's first point.
    AfterMove,
    AfterPd,
    /// After at least one draw `PA`, or in the Jinka page form a `PD<x>,<y>`.
    InDraw,
    /// After a `VS` that follows a draw: the next draw or the next path's `PU;` may come.
    AfterPathVs,
    /// The same, and the `VS` went back from a slower speed to the one of the setup: the end
    /// may come too.
    BackAtJobSpeed,
    AfterEnd,
    AfterSp0,
    /// After the Jinka page form's `PG;`.
    AfterPg,
}

/// The speeds sent so far.
#[derive(Debug, Clone, Copy, Default)]
struct Sent {
    /// The `VS` of the setup: a path may only have one that is not above it.
    job: Option<u32>,
    /// The last one.
    last: Option<u32>,
}

/// The next position after `cmd` in the PA forms, or `None` when the grammar has no place
/// for it.
fn step_pa(at: At, cmd: Cmd, variant: HpglVariant, sent: Sent) -> Option<At> {
    let pen = variant == HpglVariant::PenSelect;
    let max_points = points_per_command(variant);
    // Where the setup is complete and a path or the end may come.
    let setup_done = |at: At| match at {
        At::AfterIn => !pen,
        At::AfterSp1 | At::AfterVs | At::InDraw => true,
        _ => false,
    };
    let in_job = |v: u32| sent.job.is_some_and(|job| v <= job);
    let next = match (at, cmd) {
        (At::Start, Cmd::In) => At::AfterIn,
        (At::AfterIn, Cmd::Sp1) if pen => At::AfterSp1,
        (At::AfterIn, Cmd::Vs(_)) if !pen => At::AfterVs,
        (At::AfterSp1, Cmd::Vs(_)) => At::AfterVs,
        (At::AfterVs, Cmd::Vs(v)) if in_job(v) => At::AfterFirstPathVs,
        (At::InDraw, Cmd::Vs(v)) if sent.job == Some(v) && sent.last < sent.job => {
            At::BackAtJobSpeed
        }
        (At::InDraw, Cmd::Vs(v)) if in_job(v) => At::AfterPathVs,
        (At::BackAtJobSpeed, Cmd::PuAt(_)) => At::AfterEnd,
        (At::AfterFirstPathVs | At::AfterPathVs | At::BackAtJobSpeed, Cmd::Pu) => At::AfterPu,
        (at, Cmd::Pu) if setup_done(at) => At::AfterPu,
        (at, Cmd::PuAt(_)) if setup_done(at) => At::AfterEnd,
        (At::AfterPu, Cmd::Pa(1, _)) => At::AfterMove,
        (At::AfterMove, Cmd::Pd) => At::AfterPd,
        (At::AfterPd | At::InDraw | At::AfterPathVs | At::BackAtJobSpeed, Cmd::Pa(n, _))
            if (1..=max_points).contains(&n) =>
        {
            At::InDraw
        }
        (At::AfterEnd, Cmd::Sp0) if pen => At::AfterSp0,
        _ => return None,
    };
    Some(next)
}

/// The next position after `cmd` in the Jinka page form. After `IN;` or a path's last
/// `PD`, a `PU` starts a path or is the end; after a `PU` comes a `PD` or, for the end, the
/// `PG`.
fn step_jinka(at: At, cmd: Cmd) -> Option<At> {
    let next = match (at, cmd) {
        (At::Start, Cmd::In) => At::AfterIn,
        (At::AfterIn | At::InDraw, Cmd::PuAt(_)) => At::AfterPu,
        (At::AfterPu | At::InDraw, Cmd::PdAt(_)) => At::InDraw,
        (At::AfterPu, Cmd::Pg) => At::AfterPg,
        _ => return None,
    };
    Some(next)
}

fn step(at: At, cmd: Cmd, variant: HpglVariant, sent: Sent) -> Option<At> {
    if variant == HpglVariant::JinkaPage {
        step_jinka(at, cmd)
    } else {
        step_pa(at, cmd, variant, sent)
    }
}

/// Whether only the trailer is left to come at `at`.
fn ended(at: At, variant: HpglVariant) -> bool {
    match at {
        At::AfterEnd => variant != HpglVariant::PenSelect,
        At::AfterSp0 | At::AfterPg => true,
        _ => false,
    }
}

/// Checks the bytes of an HPGL job of `variant` (hpgl.md section 8). See the module docs.
pub fn check_safe(bytes: &[u8], variant: HpglVariant) -> Result<(), SafetyError> {
    if let Some(command) = forbidden(bytes, variant) {
        return Err(SafetyError::ForbiddenHpgl { command });
    }
    let unrecognised = |offset: usize, piece: &[u8]| SafetyError::Unrecognised {
        offset,
        bytes: show(piece),
    };
    let line_end = line_end(variant);
    let trailer = trailer(variant);
    let jinka = variant == HpglVariant::JinkaPage;
    let mut at = At::Start;
    let mut sent = Sent::default();
    // Where the paths lie so far. A `PU` with a point counts only once a `PD` follows it: it may be
    // the end.
    let mut cut: Option<Box2> = None;
    let mut lifted: Option<Point> = None;
    let mut offset = 0;
    loop {
        let rest = &bytes[offset..];
        if ended(at, variant) {
            // Only the trailer may come: all of it, or a part of it at the end.
            return if rest == trailer {
                Ok(())
            } else if trailer.starts_with(rest) {
                Err(SafetyError::HpglNotTerminated)
            } else {
                Err(unrecognised(offset, rest))
            };
        }
        if rest.is_empty() {
            // The bytes ran out right after a complete command (or the file is empty).
            return Err(SafetyError::HpglNotTerminated);
        }
        // A command without its `;`, or one without its line end, is cut: never a prefix.
        let Some(semi) = rest.iter().position(|b| *b == b';') else {
            return Err(unrecognised(offset, rest));
        };
        let len = semi + 1 + line_end.len();
        let piece = &rest[..len.min(rest.len())];
        if !rest[semi + 1..].starts_with(line_end) {
            return Err(unrecognised(offset, piece));
        }
        let next = command(&rest[..semi], jinka)
            .and_then(|cmd| Some((cmd, step(at, cmd, variant, sent)?)));
        let Some((cmd, next)) = next else {
            return Err(unrecognised(offset, piece));
        };
        match cmd {
            Cmd::Vs(v) => {
                sent.job = sent.job.or(Some(v));
                sent.last = Some(v);
            }
            Cmd::Pa(_, [xs, ys]) => {
                cut = Some(with(cut, [xs[0], ys[0]]));
                cut = Some(with(cut, [xs[1], ys[1]]));
            }
            Cmd::PdAt(p) => {
                cut = Some(with(cut, p));
                if let Some(from) = lifted.take() {
                    cut = Some(with(cut, from));
                }
            }
            // In the PA forms this is the end, in the Jinka page form only when `PG` follows.
            Cmd::PuAt(p) => {
                let end = !jinka || rest[semi + 1..].starts_with(b"PG;");
                if end && !is_an_end(p, cut) {
                    return Err(unrecognised(offset, piece));
                }
                lifted = Some(p);
            }
            _ => {}
        }
        at = next;
        offset += len;
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::hpgl::{MAX_PA_POINTS, VEVOR_PADDING};
    use crate::test_support::ci_config;
    use proptest::prelude::*;

    const PLAIN: &[u8] =
        b"IN;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0; ";
    const PEN: &[u8] = b"IN;SP1;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0;SP0; ";
    const LINE: &[u8] = b"IN;\nPU;\nPA700,1300;\nPD;\nPA1900,1300;\nPA1900,1900;\nPA701,1900;\nPA700,1300;\nPU;\nPA2300,700;\nPD;\nPA3500,700;\nPU0,0;\n ";

    const CRLF: &[u8] = b"IN;\r\nPU;\r\nPA700,1300;\r\nPD;\r\nPA1900,1300;\r\nPA1900,1900;\r\nPA701,1900;\r\nPA700,1300;\r\nPU;\r\nPA2300,700;\r\nPD;\r\nPA3500,700;\r\nPU0,0;\r\n ";
    const JINKA: &[u8] = b"IN;PU700,1300;PD1900,1300;PD1900,1900;PD701,1900;PD700,1300;PU2300,700;PD3500,700;PU0,0;PG;\r\n";

    /// The line golden with the Vevor padding in place of its last space.
    fn padded() -> Vec<u8> {
        [&LINE[..LINE.len() - 1], VEVOR_PADDING].concat()
    }

    /// Every golden with its form.
    fn goldens() -> Vec<(Vec<u8>, HpglVariant)> {
        vec![
            (PLAIN.to_vec(), HpglVariant::Plain),
            (PEN.to_vec(), HpglVariant::PenSelect),
            (LINE.to_vec(), HpglVariant::LinePerCommand),
            (CRLF.to_vec(), HpglVariant::LinePerCommandCrLf),
            (padded(), HpglVariant::LinePerCommandPadded),
            (JINKA.to_vec(), HpglVariant::JinkaPage),
        ]
    }

    const VARIANTS: [HpglVariant; 6] = HpglVariant::ALL;

    fn named(bytes: &[u8], variant: HpglVariant) -> String {
        match check_safe(bytes, variant) {
            Err(SafetyError::ForbiddenHpgl { command }) => command,
            other => panic!("not forbidden: {other:?}"),
        }
    }

    fn is_unrecognised(r: Result<(), SafetyError>) -> bool {
        matches!(r, Err(SafetyError::Unrecognised { .. }))
    }

    /// A plain job with one path whose draw `PA` holds `points` points.
    fn job_with_draw(points: usize, sep: &str) -> Vec<u8> {
        let draw = vec!["1,2"; points].join(",");
        format!("IN;{sep}PU;{sep}PA0,0;{sep}PD;{sep}PA{draw};{sep}PU0,0;{sep} ").into_bytes()
    }

    #[test]
    fn forbidden_commands_are_named() {
        let p = HpglVariant::Plain;
        assert_eq!(named(b"IN;FS80;PU0,0; ", p), "FS80");
        assert_eq!(named(b"FS80", p), "FS80");
        assert_eq!(named(b"IN;\x1b.B;PU0,0; ", p), "ESC");
        assert_eq!(named(b"IN;PU0,0;@ ", p), "@");
        assert_eq!(named(b"IN;PR10,10;", p), "PR10,10");
        // Forbidden wins over every other fault, even in the middle of a token.
        assert_eq!(named(b"in;PA1\x1b", p), "ESC");
        let err = check_safe(b"IN;FS80;", p).unwrap_err();
        assert_eq!(
            err.to_string(),
            "forbidden HPGL command 'FS80': FlatCraft never writes force, blade offset, relative moves or device control into an HPGL file"
        );
    }

    #[test]
    fn forbidden_after_an_lf_in_the_line_form() {
        let l = HpglVariant::LinePerCommand;
        assert_eq!(named(b"IN;\nFS80;\nPU0,0;\n ", l), "FS80");
        assert_eq!(named(b"IN;\nZO25;\nPU0,0;\n ", l), "ZO25");
        // An LF alone is a start too, even where no `;` comes before it.
        assert_eq!(named(b"IN\nTO1;", l), "TO1");
        // Right after a CR or a space the token is not looked for: it is refused as unrecognised.
        assert!(is_unrecognised(check_safe(b"IN;\rFS80;\nPU0,0;\n ", l)));
        assert!(is_unrecognised(check_safe(
            b"IN; FS80;PU0,0; ",
            HpglVariant::Plain
        )));
    }

    #[test]
    fn golden_jobs_pass() {
        assert_eq!(check_safe(PLAIN, HpglVariant::Plain), Ok(()));
        assert_eq!(check_safe(PEN, HpglVariant::PenSelect), Ok(()));
        assert_eq!(check_safe(LINE, HpglVariant::LinePerCommand), Ok(()));
        assert_eq!(check_safe(b"IN;PU0,0; ", HpglVariant::Plain), Ok(()));
        for (job, v) in goldens() {
            assert_eq!(check_safe(&job, v), Ok(()), "{v:?}");
            // Each golden is refused as every other form.
            for other in VARIANTS.into_iter().filter(|o| *o != v) {
                assert!(check_safe(&job, other).is_err(), "{v:?} as {other:?}");
            }
        }
        // Zero paths pass the check (the emitter never writes them).
        assert_eq!(
            check_safe(b"IN;PU0,0;PG;\r\n", HpglVariant::JinkaPage),
            Ok(())
        );
        assert_eq!(
            check_safe(b"IN;\r\nPU0,0;\r\n ", HpglVariant::LinePerCommandCrLf),
            Ok(())
        );
    }

    #[test]
    fn pen_select_without_sp0_or_padding_is_not_terminated() {
        let pen = HpglVariant::PenSelect;
        let no_sp0 = &PEN[..PEN.len() - b"SP0; ".len()];
        assert!(no_sp0.ends_with(b"PU0,0;"));
        assert_eq!(check_safe(no_sp0, pen), Err(SafetyError::HpglNotTerminated));
        let no_pad = &PEN[..PEN.len() - 1];
        assert!(no_pad.ends_with(b"SP0;"));
        assert_eq!(check_safe(no_pad, pen), Err(SafetyError::HpglNotTerminated));
        // The padding right after PU0,0; skips SP0: that is no prefix of a valid job.
        let mut skipped = no_sp0.to_vec();
        skipped.push(b' ');
        assert!(is_unrecognised(check_safe(&skipped, pen)));
    }

    #[test]
    fn prefixes_are_not_terminated_only_at_a_command_end() {
        for (job, v) in goldens() {
            let line_end = super::super::line_end(v);
            // Right after each `;` and its line end.
            let ends: Vec<usize> = job
                .iter()
                .enumerate()
                .filter(|(_, b)| **b == b';')
                .map(|(i, _)| i + 1 + line_end.len())
                .collect();
            let trailer_start = job.len() - super::super::trailer(v).len();
            for cut in 0..job.len() {
                let got = check_safe(&job[..cut], v);
                if cut == 0 || ends.contains(&cut) || cut >= trailer_start {
                    assert_eq!(got, Err(SafetyError::HpglNotTerminated), "{v:?} {cut}");
                } else {
                    assert!(is_unrecognised(got.clone()), "{v:?} {cut}: {got:?}");
                }
            }
        }
    }

    #[test]
    fn pg_only_in_jinka_form_and_bang_pg_nowhere() {
        // `PG;` belongs to the Jinka form only; `!PG;` belongs nowhere (hpgl.md section 4).
        let j = HpglVariant::JinkaPage;
        let bang = b"IN;PU700,1300;PD1900,1300;PU0,0;!PG;\r\n";
        assert!(is_unrecognised(check_safe(bang, j)));
        assert!(is_unrecognised(check_safe(b"IN;PU0,0;!PG;", j)));
        for v in VARIANTS {
            assert!(is_unrecognised(check_safe(bang, v)), "{v:?}");
        }
        assert_eq!(check_safe(b"IN;PU0,0;PG;\r\n", j), Ok(()));
        for (job, v) in [
            (&b"IN;PU0,0;PG; "[..], HpglVariant::Plain),
            (b"IN;SP1;PU0,0;PG;SP0; ", HpglVariant::PenSelect),
            (b"IN;\nPU0,0;\nPG;\n ", HpglVariant::LinePerCommand),
            (
                b"IN;\r\nPU0,0;\r\nPG;\r\n ",
                HpglVariant::LinePerCommandCrLf,
            ),
            (b"IN;\nPG;\n", HpglVariant::LinePerCommandPadded),
        ] {
            assert!(is_unrecognised(check_safe(job, v)), "{v:?}");
        }
        // The last PU before PG may be the end behind the last cut (the tester's job ends
        // `PU94,0;` after cuts up to 95).
        assert_eq!(check_safe(b"IN;PU81,97;PD95,177;PU94,0;PG;\r\n", j), Ok(()));
        assert!(is_unrecognised(check_safe(
            b"IN;PU81,97;PD81,177;PU94,0;PG;\r\n",
            j
        )));
        // PG needs a PU right before it, and nothing may follow its CR LF.
        for bad in [
            &b"IN;PG;\r\n"[..],
            b"IN;PU0,0;PD1,1;PG;\r\n",
            b"IN;PU0,0;PG;\r\n ",
            b"IN;PU0,0;PG;\n",
            b"IN;PU0,0;PG;PG;\r\n",
            b"IN;PU;PA1,1;PD;PA2,2;PU0,0;PG;\r\n",
            b"IN;PU1,1;PU2,2;PD3,3;PU0,0;PG;\r\n",
            b"IN;PU1,1,2,2;PD3,3;PU0,0;PG;\r\n",
            b"IN;PU1,1;PD3,3,4,4;PU0,0;PG;\r\n",
            b"IN;\r\nPU0,0;PG;\r\n",
            b"IN;SP1;PU0,0;PG;\r\n",
        ] {
            assert!(is_unrecognised(check_safe(bad, j)), "{}", show(bad));
        }
        // Inside the trailer: not terminated.
        assert_eq!(
            check_safe(b"IN;PU0,0;PG;\r", j),
            Err(SafetyError::HpglNotTerminated)
        );
    }

    #[test]
    fn at_sign_only_as_vevor_padding() {
        let pad = HpglVariant::LinePerCommandPadded;
        let job = padded();
        assert_eq!(VEVOR_PADDING.len(), 104);
        assert_eq!(check_safe(&job, pad), Ok(()));
        // The same bytes in any other form: forbidden.
        for v in VARIANTS.into_iter().filter(|v| *v != pad) {
            assert_eq!(named(&job, v), "@", "{v:?}");
        }
        let body = &LINE[..LINE.len() - 1];
        // `@` anywhere else in the padded form is forbidden.
        assert_eq!(named(b"IN;\n@ @;\nPU0,0;\n ", pad), "@");
        assert_eq!(named(&[b"@".as_slice(), &job].concat(), pad), "@");
        assert_eq!(named(&[&job[..], b"@"].concat(), pad), "@");
        assert_eq!(named(&[body, b"@@"].concat(), pad), "@");
        // Too few spaces is a prefix, too many is not.
        let short = &job[..job.len() - 1];
        assert_eq!(check_safe(short, pad), Err(SafetyError::HpglNotTerminated));
        for cut in [1, 2, 3] {
            let part = [body, &VEVOR_PADDING[..cut]].concat();
            assert_eq!(
                check_safe(&part, pad),
                Err(SafetyError::HpglNotTerminated),
                "{cut}"
            );
        }
        let long = [&job[..], b" "].concat();
        assert!(is_unrecognised(check_safe(&long, pad)));
        // One space, the padding of the line form, is not the padded form's trailer.
        assert!(is_unrecognised(check_safe(LINE, pad)));
        // Only the two `@` of `@ @` are the padding: a third one, or one a space too far, is not.
        assert_eq!(named(&[body, b"@  @"].concat(), pad), "@");
        assert!(is_unrecognised(check_safe(&[body, b"@ x"].concat(), pad)));
    }

    #[test]
    fn padding_place_is_after_the_last_command_only() {
        // hpgl.md section 8: the padding place is right after the line end of the last
        // command. An `@ @` after an earlier `PU0,0;` is not there, so it is forbidden.
        let pad = HpglVariant::LinePerCommandPadded;
        for job in [
            &b"IN;\nPU0,0;\n@ @;\nPU0,0;\n"[..],
            b"IN;\nPU0,0;\n@ @;\nPU0,0;\n ",
            b"IN;\nPU0,0;\n@ @PU0,0;\n",
        ] {
            assert_eq!(named(job, pad), "@", "{}", String::from_utf8_lossy(job));
        }
        let mut twice = b"IN;\nPU0,0;\n@ @;\nPU0,0;\n".to_vec();
        twice.extend_from_slice(VEVOR_PADDING);
        assert_eq!(named(&twice, pad), "@");
    }

    #[test]
    fn crlf_form_needs_cr_lf_after_every_command() {
        let c = HpglVariant::LinePerCommandCrLf;
        assert_eq!(check_safe(CRLF, c), Ok(()));
        for bad in [
            &b"IN;\nPU0,0;\r\n "[..],
            b"IN;\rPU0,0;\r\n ",
            b"IN;\r\nPU0,0; ",
            b"IN;\r\n\r\nPU0,0;\r\n ",
            b"IN;\r\nPU0,0;\r\n  ",
            b"IN;\r",
            b"IN;",
        ] {
            assert!(is_unrecognised(check_safe(bad, c)), "{}", show(bad));
        }
        assert_eq!(
            check_safe(b"IN;\r\nPU0,0;\r\n", c),
            Err(SafetyError::HpglNotTerminated)
        );
        // A forbidden token after the LF of a CR LF is found there.
        assert_eq!(named(b"IN;\r\nFS80;\r\n", c), "FS80");
    }

    #[test]
    fn a_pa_holds_at_most_16_points() {
        let p = HpglVariant::Plain;
        assert_eq!(MAX_PA_POINTS, 16);
        assert_eq!(check_safe(&job_with_draw(16, ""), p), Ok(()));
        assert!(is_unrecognised(check_safe(&job_with_draw(17, ""), p)));
        // The same job lacks SP1 for the pen select form.
        assert!(is_unrecognised(check_safe(
            &job_with_draw(16, ""),
            HpglVariant::PenSelect
        )));
        let l = HpglVariant::LinePerCommand;
        assert_eq!(check_safe(&job_with_draw(1, "\n"), l), Ok(()));
        assert!(is_unrecognised(check_safe(&job_with_draw(2, "\n"), l)));
        // The move after a path's PU holds exactly one point.
        assert!(is_unrecognised(check_safe(
            b"IN;PU;PA0,0,1,1;PD;PA2,2;PU0,0; ",
            p
        )));
        // An empty PA and an odd count of numbers are refused.
        assert!(is_unrecognised(check_safe(b"IN;PU;PA0,0;PD;PA;", p)));
        assert!(is_unrecognised(check_safe(b"IN;PU;PA0,0;PD;PA1,2,3;", p)));
    }

    #[test]
    fn numbers_have_at_most_7_digits() {
        let p = HpglVariant::Plain;
        assert_eq!(MAX_DIGITS, 7);
        assert_eq!(check_safe(b"IN;PU;PA9999999,0;PD;PA0,0;PU0,0; ", p), Ok(()));
        assert!(is_unrecognised(check_safe(
            b"IN;PU;PA10000000,0;PD;PA0,0;PU0,0; ",
            p
        )));
        // Leading zeros are not refused (the emitter never writes them).
        assert_eq!(check_safe(b"IN;PU;PA007,0;PD;PA0,0;PU0,0; ", p), Ok(()));
        assert!(is_unrecognised(check_safe(b"IN;PU;PA+7,0;", p)));
        assert!(is_unrecognised(check_safe(b"IN;PU;PA 7,0;", p)));
    }

    #[test]
    fn the_first_speed_comes_right_after_the_setup() {
        let p = HpglVariant::Plain;
        assert_eq!(check_safe(b"IN;VS1;PU0,0; ", p), Ok(()));
        assert_eq!(check_safe(b"IN;VS1000;PU0,0; ", p), Ok(()));
        assert!(is_unrecognised(check_safe(b"IN;VS1;VS2;PU0,0; ", p)));
        // One later needs a first one, and never stands before the job end.
        for bad in [
            &b"IN;PU;PA0,0;PD;PA1,1;VS5;PA2,2;PU0,0; "[..],
            b"IN;PU;PA0,0;PD;PA1,1;VS5;PU0,0; ",
            b"IN;VS5;PU;PA0,0;PD;PA1,1;VS5;PU0,0; ",
        ] {
            assert!(is_unrecognised(check_safe(bad, p)), "{}", show(bad));
        }
        let pen = HpglVariant::PenSelect;
        assert_eq!(check_safe(b"IN;SP1;VS20;PU0,0;SP0; ", pen), Ok(()));
        assert!(is_unrecognised(check_safe(b"IN;VS20;SP1;PU0,0;SP0; ", pen)));
    }

    #[test]
    fn a_path_needs_its_move_pen_down_and_a_draw() {
        let p = HpglVariant::Plain;
        for bad in [
            &b"IN;PU;PU0,0; "[..],
            b"IN;PU;PA0,0;PU0,0; ",
            b"IN;PU;PA0,0;PD;PU0,0; ",
            b"IN;PD;PA0,0;PU0,0; ",
            b"IN;PU;PA0,0;PD;PA1,1;PU0,0;PU0,0; ",
            b"IN;IN;PU0,0; ",
            b"IN;SP0;PU0,0; ",
        ] {
            assert!(is_unrecognised(check_safe(bad, p)), "{}", show(bad));
        }
        assert_eq!(check_safe(b"", p), Err(SafetyError::HpglNotTerminated));
        assert_eq!(
            check_safe(b"IN;PU;PA0,0;PD;", p),
            Err(SafetyError::HpglNotTerminated)
        );
    }

    #[test]
    fn unrecognised_names_the_offset() {
        let got = check_safe(b"IN;PU;pa1,1;", HpglVariant::Plain);
        assert_eq!(
            got,
            Err(SafetyError::Unrecognised {
                offset: 6,
                bytes: "pa1,1;".into()
            })
        );
    }

    /// A plain job of `paths` paths with `per_path` points each (one move, then draws of
    /// up to 16 points).
    fn big_plain_job(paths: usize, per_path: usize) -> Vec<u8> {
        let mut job = b"IN;".to_vec();
        for p in 0..paths {
            let y = p * 10;
            job.extend_from_slice(format!("PU;PA0,{y};PD;").as_bytes());
            let draws: Vec<String> = (1..per_path).map(|x| format!("{x},{y}")).collect();
            for chunk in draws.chunks(MAX_PA_POINTS) {
                job.extend_from_slice(format!("PA{};", chunk.join(",")).as_bytes());
            }
        }
        job.extend_from_slice(b"PU0,0; ");
        job
    }

    #[test]
    fn a_large_job_passes_the_check() {
        // 100 000 points. A check that is quadratic in the bytes would not end in a
        // sensible time (nextest stops the test); the speed itself is measured in
        // `a_large_job_checks_in_linear_time`.
        let job = big_plain_job(1_000, 100);
        assert_eq!(check_safe(&job, HpglVariant::Plain), Ok(()));
    }

    #[test]
    #[ignore = "speed test, run by hand: cargo test -p flatcraft-device a_large_job_checks_in_linear_time -- --ignored"]
    fn a_large_job_checks_in_linear_time() {
        // A check that is linear in the bytes takes a few milliseconds even in a debug
        // build; a quadratic one takes far longer than the limit.
        let job = big_plain_job(1_000, 100);
        let start = std::time::Instant::now();
        assert_eq!(check_safe(&job, HpglVariant::Plain), Ok(()));
        let took = start.elapsed();
        assert!(
            took < std::time::Duration::from_secs(1),
            "{} bytes took {took:?}",
            job.len()
        );
    }

    /// Bytes made mostly of HPGL pieces, so the parser gets past the first command.
    fn hpgl_like() -> impl Strategy<Value = Vec<u8>> {
        let piece = prop_oneof![
            Just(b"IN;".to_vec()),
            Just(b"SP1;".to_vec()),
            Just(b"SP0;".to_vec()),
            Just(b"PU;".to_vec()),
            Just(b"PD;".to_vec()),
            Just(b"PU0,0;".to_vec()),
            Just(b"PA1,2;".to_vec()),
            Just(b"PA1,2,3,4;".to_vec()),
            Just(b"VS20;".to_vec()),
            Just(b"VS5;".to_vec()),
            Just(b"\n".to_vec()),
            Just(b" ".to_vec()),
            Just(b"PU1,2;".to_vec()),
            Just(b"PD1,2;".to_vec()),
            Just(b"PG;".to_vec()),
            Just(b"\r\n".to_vec()),
            Just(b"\r".to_vec()),
            Just(b"@ @".to_vec()),
            Just(vec![b' '; 101]),
            Just(VEVOR_PADDING.to_vec()),
            prop::collection::vec(any::<u8>(), 0..4),
        ];
        prop::collection::vec(piece, 0..12).prop_map(|v| v.concat())
    }

    proptest! {
        #![proptest_config(ci_config(256))]
        #[test]
        fn never_panics_on_any_bytes(bytes in prop::collection::vec(any::<u8>(), 0..64)) {
            for v in VARIANTS {
                let _ = check_safe(&bytes, v);
                prop_assert_eq!(split_commands(&bytes).concat(), bytes.clone());
            }
        }

        #[test]
        fn accepted_bytes_end_with_the_job_end(bytes in hpgl_like()) {
            for v in VARIANTS {
                if check_safe(&bytes, v).is_ok() {
                    let trailer = super::super::trailer(v);
                    prop_assert!(bytes.starts_with(b"IN;"));
                    prop_assert!(bytes.ends_with(trailer), "{:?}", v);
                    prop_assert!(!bytes.contains(&ESC));
                    // `@` only in the padded form's trailer.
                    let body = &bytes[..bytes.len() - trailer.len()];
                    prop_assert!(!body.contains(&b'@'), "{:?}", v);
                }
            }
        }

        /// Random pieces are rarely a whole job: `tests/hpgl_vectors.rs` holds
        /// the "exactly one form" property over the goldens and over
        /// emitted jobs of every form.
        #[test]
        fn bytes_are_accepted_by_at_most_one_form(bytes in hpgl_like()) {
            let accepted: Vec<HpglVariant> = VARIANTS
                .into_iter()
                .filter(|v| check_safe(&bytes, *v).is_ok())
                .collect();
            prop_assert!(accepted.len() <= 1, "{:?}: {:?}", String::from_utf8_lossy(&bytes), accepted);
        }
    }
}
