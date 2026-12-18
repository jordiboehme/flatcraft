//! The HPGL allowlist (hpgl.md section 8), the last check before an HPGL job is written.
//!
//! It works on raw bytes only and does not trust the emitter. It decides in this order, and
//! the first step that applies gives the result:
//!
//! 1. [`SafetyError::ForbiddenHpgl`] when the file holds a token of hpgl.md section 4: any
//!    `ESC` or `@` byte anywhere, or `FS`, `FC`, `ZO`, `TO` or `PR` at the start of the file
//!    or right after a `;` or an LF.
//! 2. `Ok` when the whole file parses as the job grammar of hpgl.md section 5 for its form:
//!
//!    ```text
//!    job  = "IN;" [ "SP1;" ] [ "VS" v ";" ] { path } "PU0,0;" [ "SP0;" ] " "
//!    path = "PU;" "PA" point ";" "PD;" draw { draw }
//!    draw = "PA" point { "," point } ";"
//!    ```
//!
//!    `SP1;` and `SP0;` belong to the pen select form only, and there both must be. A `PA` of
//!    a draw holds 1 to [`MAX_PA_POINTS`] points (exactly 1 in the line form). Numbers are 1 to
//!    [`MAX_DIGITS`] ASCII digits. `VS` is 1 to 1000. In the line form every `;` is followed by
//!    one LF; in the other forms there is no LF. The last byte is the one padding space.
//! 3. [`SafetyError::HpglNotTerminated`] when the file is a clean prefix of a valid job: it
//!    ends right after a complete command (or is empty) and everything so far fits.
//! 4. [`SafetyError::Unrecognised`] for everything else.

use super::{MAX_DIGITS, MAX_PA_POINTS, PADDING};
use crate::gpgl::SafetyError;
use crate::profile::{HPGL_SPEED_RANGE, HpglVariant};

const ESC: u8 = 0x1b;
const LF: u8 = b'\n';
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

/// The first forbidden token of the file, named for the error.
fn forbidden(bytes: &[u8]) -> Option<String> {
    for (i, &b) in bytes.iter().enumerate() {
        match b {
            ESC => return Some("ESC".into()),
            b'@' => return Some("@".into()),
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
/// the LF right after it when there is one. A remainder without `;` (the padding, or a cut
/// command) is the last piece.
pub fn split_commands(bytes: &[u8]) -> Vec<&[u8]> {
    let mut pieces = Vec::new();
    let mut pos = 0;
    while let Some(i) = bytes[pos..].iter().position(|b| *b == b';') {
        let mut end = pos + i + 1;
        if bytes.get(end) == Some(&LF) {
            end += 1;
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
    Vs,
    Pu,
    Pd,
    /// `PU0,0`, the job end.
    End,
    /// `PA` with this many points.
    Pa(usize),
}

/// An unsigned decimal of 1 to [`MAX_DIGITS`] digits.
fn number(b: &[u8]) -> Option<u32> {
    if b.is_empty() || b.len() > MAX_DIGITS || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    Some(b.iter().fold(0u32, |n, d| n * 10 + u32::from(d - b'0')))
}

fn command(body: &[u8]) -> Option<Cmd> {
    match body {
        b"IN" => return Some(Cmd::In),
        b"SP1" => return Some(Cmd::Sp1),
        b"SP0" => return Some(Cmd::Sp0),
        b"PU" => return Some(Cmd::Pu),
        b"PD" => return Some(Cmd::Pd),
        b"PU0,0" => return Some(Cmd::End),
        _ => {}
    }
    if let Some(v) = body.strip_prefix(b"VS") {
        let [min, max] = HPGL_SPEED_RANGE.map(u32::from);
        return number(v)
            .filter(|v| (min..=max).contains(v))
            .map(|_| Cmd::Vs);
    }
    if let Some(r) = body.strip_prefix(b"PA") {
        let mut count = 0usize;
        for part in r.split(|c| *c == b',') {
            number(part)?;
            count += 1;
        }
        return (count.is_multiple_of(2)).then_some(Cmd::Pa(count / 2));
    }
    None
}

/// Where the parser stands in the job.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum At {
    Start,
    AfterIn,
    AfterSp1,
    AfterVs,
    /// After a path's `PU;`.
    AfterPu,
    /// After the `PA` of a path's first point.
    AfterMove,
    AfterPd,
    /// After at least one draw `PA`.
    InDraw,
    AfterEnd,
    AfterSp0,
}

/// The next position after `cmd`, or `None` when the grammar has no place for it.
fn step(at: At, cmd: Cmd, variant: HpglVariant) -> Option<At> {
    let pen = variant == HpglVariant::PenSelect;
    let max_points = match variant {
        HpglVariant::Plain | HpglVariant::PenSelect => MAX_PA_POINTS,
        // The new forms never get here: `check_safe` refuses them for now.
        HpglVariant::LinePerCommand
        | HpglVariant::JinkaPage
        | HpglVariant::LinePerCommandCrLf
        | HpglVariant::LinePerCommandPadded => 1,
    };
    // Where the setup is complete and a path or the end may come.
    let setup_done = |at: At| match at {
        At::AfterIn => !pen,
        At::AfterSp1 | At::AfterVs | At::InDraw => true,
        _ => false,
    };
    let next = match (at, cmd) {
        (At::Start, Cmd::In) => At::AfterIn,
        (At::AfterIn, Cmd::Sp1) if pen => At::AfterSp1,
        (At::AfterIn, Cmd::Vs) if !pen => At::AfterVs,
        (At::AfterSp1, Cmd::Vs) => At::AfterVs,
        (at, Cmd::Pu) if setup_done(at) => At::AfterPu,
        (at, Cmd::End) if setup_done(at) => At::AfterEnd,
        (At::AfterPu, Cmd::Pa(1)) => At::AfterMove,
        (At::AfterMove, Cmd::Pd) => At::AfterPd,
        (At::AfterPd | At::InDraw, Cmd::Pa(n)) if (1..=max_points).contains(&n) => At::InDraw,
        (At::AfterEnd, Cmd::Sp0) if pen => At::AfterSp0,
        _ => return None,
    };
    Some(next)
}

/// Whether only the padding is left to come at `at`.
fn ended(at: At, variant: HpglVariant) -> bool {
    match at {
        At::AfterEnd => variant != HpglVariant::PenSelect,
        At::AfterSp0 => true,
        _ => false,
    }
}

/// Checks the bytes of an HPGL job of `variant` (hpgl.md section 8). See the module docs.
pub fn check_safe(bytes: &[u8], variant: HpglVariant) -> Result<(), SafetyError> {
    if let Some(command) = forbidden(bytes) {
        return Err(SafetyError::ForbiddenHpgl { command });
    }
    let unrecognised = |offset: usize, piece: &[u8]| SafetyError::Unrecognised {
        offset,
        bytes: show(piece),
    };
    let terminator: &[u8] = match variant {
        HpglVariant::LinePerCommand => b";\n",
        HpglVariant::Plain | HpglVariant::PenSelect => b";",
        // Their grammar comes in the next commit: nothing passes until then.
        HpglVariant::JinkaPage
        | HpglVariant::LinePerCommandCrLf
        | HpglVariant::LinePerCommandPadded => return Err(unrecognised(0, bytes)),
    };
    let mut at = At::Start;
    let mut offset = 0;
    for piece in split_commands(bytes) {
        if ended(at, variant) {
            // A piece without `;` is always the last one (see `split_commands`), so the
            // padding piece ends the file.
            return if piece == [PADDING] {
                Ok(())
            } else {
                Err(unrecognised(offset, &bytes[offset..]))
            };
        }
        let next = piece
            .strip_suffix(terminator)
            .and_then(command)
            .and_then(|cmd| step(at, cmd, variant));
        match next {
            Some(n) => at = n,
            None => return Err(unrecognised(offset, piece)),
        }
        offset += piece.len();
    }
    // The bytes ran out right after a complete command (or the file is empty).
    Err(SafetyError::HpglNotTerminated)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::test_support::ci_config;
    use proptest::prelude::*;

    const PLAIN: &[u8] =
        b"IN;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0; ";
    const PEN: &[u8] = b"IN;SP1;PU;PA700,1300;PD;PA1900,1300,1900,1900,701,1900,700,1300;PU;PA2300,700;PD;PA3500,700;PU0,0;SP0; ";
    const LINE: &[u8] = b"IN;\nPU;\nPA700,1300;\nPD;\nPA1900,1300;\nPA1900,1900;\nPA701,1900;\nPA700,1300;\nPU;\nPA2300,700;\nPD;\nPA3500,700;\nPU0,0;\n ";

    #[test]
    fn the_new_forms_pass_nothing_until_their_grammar_is_written() {
        for v in [
            HpglVariant::JinkaPage,
            HpglVariant::LinePerCommandCrLf,
            HpglVariant::LinePerCommandPadded,
        ] {
            for job in [PLAIN, LINE, b"IN;PU0,0;PG;\r\n".as_slice()] {
                assert!(
                    matches!(check_safe(job, v), Err(SafetyError::Unrecognised { .. })),
                    "{v:?}"
                );
            }
        }
    }

    const VARIANTS: [HpglVariant; 3] = [
        HpglVariant::Plain,
        HpglVariant::PenSelect,
        HpglVariant::LinePerCommand,
    ];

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
        for (job, v) in [
            (PLAIN, HpglVariant::Plain),
            (PEN, HpglVariant::PenSelect),
            (LINE, HpglVariant::LinePerCommand),
        ] {
            let ends: Vec<usize> = split_commands(job)
                .iter()
                .scan(0, |n, p| {
                    *n += p.len();
                    Some(*n)
                })
                .collect();
            for cut in 0..job.len() {
                let got = check_safe(&job[..cut], v);
                if cut == 0 || ends.contains(&cut) {
                    assert_eq!(got, Err(SafetyError::HpglNotTerminated), "{v:?} {cut}");
                } else {
                    assert!(is_unrecognised(got), "{v:?} {cut}");
                }
            }
        }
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
    fn speed_comes_once_right_after_the_setup() {
        let p = HpglVariant::Plain;
        assert_eq!(check_safe(b"IN;VS1;PU0,0; ", p), Ok(()));
        assert_eq!(check_safe(b"IN;VS1000;PU0,0; ", p), Ok(()));
        assert!(is_unrecognised(check_safe(b"IN;VS1;VS2;PU0,0; ", p)));
        assert!(is_unrecognised(check_safe(
            b"IN;PU;PA0,0;PD;PA1,1;VS5;PU0,0; ",
            p
        )));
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
    fn a_large_job_checks_in_linear_time() {
        // 100 000 points. A check that is linear in the bytes takes a few milliseconds even
        // in a debug build; a quadratic one takes far longer than the limit.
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
            Just(b"\n".to_vec()),
            Just(b" ".to_vec()),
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
                    prop_assert!(bytes.starts_with(b"IN;"));
                    prop_assert_eq!(bytes.last(), Some(&PADDING));
                    prop_assert!(!bytes.contains(&ESC) && !bytes.contains(&b'@'));
                }
            }
        }
    }
}
