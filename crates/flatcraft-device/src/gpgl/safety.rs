//! The last line of defence before any transport (gpgl.md sections 1, 3, 6 and 7).
//!
//! This is an allowlist, not a blocklist. It works on raw bytes only and does not trust the
//! emitter. A byte string is accepted only when it parses completely, from the first to the
//! last byte, as a sequence of these tokens:
//!
//! - `ESC 0x04` (init), only as the very first token of a job. `ESC 0x05` (status query) never
//!   belongs in a job: the driver asks status itself. A fragment ([`check_safe_fragment`])
//!   may hold both. Any other byte after ESC, or a lone ESC, is rejected.
//! - One of the commands FlatCraft emits, closed by ETX (`0x03`), with nothing else in it:
//!   `!<n>` (speed 1-10), `FX<n>` (force 1-33), `FC<n>` (blade offset 0-100), `FY0`, `FY1`,
//!   `FN0`, `TB50,0`, `TB50,1`, `\<n>,<n>`, `Z<n>,<n>`, `L0`, `FE0,0`, `FF0,0,0`, `M<n>,<n>`,
//!   `D<n>,<n>` with more `,<n>,<n>` pairs and `H`. `FG` (firmware version query) is allowed
//!   in a fragment only: in a job it is refused, because its answer would wait in the plotter
//!   until the driver's next status question reads it as the status.
//!
//! `<n>` is one or more ASCII digits with no sign, no spaces and no leading zeros ("0" itself
//! is fine), at most `i32::MAX`. Bytes after the last ETX are rejected.
//!
//! A rejected token that starts with `FB`, or with `TB` followed by a number that reads as 72
//! (signs, spaces and leading zeros ignored), is reported as [`SafetyError::Forbidden`].
//! Every other rejection is [`SafetyError::Unrecognised`].
//!
//! The command list above is the Cameo 1 and 2 dialect. [`check_safe_for`] takes the list of a
//! dialect. Cameo3+ and Cameo4+ (gpgl.md section 10) have their own list instead: `TG0`,
//! `TG1`, `TG2`, `TG8`, `TG9`, `FN0`, `TB50,0`, `\<n>,<n>`, `Z<n>,<n>`, `J1`, `!<n>,1`
//! (speed 1-10, 1-30 on Cameo4+), `FX<n>,1` (force 1-33, 1-40 on Cameo4+), `FC<n>,1,1`
//! (0-100), `FE0,1`, `FF0,0,1`, `FY0`, `L0`, `M`, `D`, `H`, and on Cameo4+ also `TJ0` and
//! `TJ3`. `FY1` (an AutoBlade reset there) and the Cameo12 forms are not on it.
//!
//! [`check_safe`] also requires the raw bytes to end with exactly `H` + ETX. A
//! [`CheckedJob`] is a job that passed it; transports take only that.
//! [`check_safe_fragment`] uses the same allowlist without that rule.

use super::command::{ACCELERATIONS, FC_RANGE, MAT_CODES, force_range, speed_range};
use super::decode::{render_raw, tb_code};
use super::emit::EmittedJob;
use crate::profile::GpglDialect;

const ESC: u8 = 0x1b;
const ETX: u8 = 0x03;
/// At most this many bytes of a rejected token are shown in the error.
const SHOW_MAX: usize = 40;

#[derive(Debug, Clone, PartialEq, Eq, thiserror::Error)]
pub enum SafetyError {
    #[error("forbidden command '{command}': it writes the device calibration permanently")]
    Forbidden { command: String },
    #[error(
        "unrecognised bytes '{bytes}' at offset {offset}: only commands FlatCraft emits itself may be sent"
    )]
    Unrecognised { offset: usize, bytes: String },
    #[error("the job does not end with the home command H")]
    NotTerminated,
    /// The HPGL check (`hpgl::check_safe`) found a token of hpgl.md section 4.
    #[error(
        "forbidden HPGL command '{command}': FlatCraft never writes force, blade offset, relative moves or device control into an HPGL file"
    )]
    ForbiddenHpgl { command: String },
    /// The HPGL check found a clean prefix of a job without its end.
    #[error("the HPGL job does not end with PU0,0; and its padding")]
    HpglNotTerminated,
}

/// One allowlisted token, borrowed from the input.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum Token<'a> {
    /// `ESC` and its second byte (0x04 or 0x05).
    Esc(u8),
    /// A command without its closing ETX.
    Command(&'a [u8]),
}

/// `<n>`: digits only, no leading zero except "0", at most `i32::MAX`.
fn number(b: &[u8]) -> Option<u64> {
    if b.is_empty() || b.len() > 10 || !b.iter().all(u8::is_ascii_digit) {
        return None;
    }
    if b.len() > 1 && b[0] == b'0' {
        return None;
    }
    let n = b.iter().fold(0u64, |n, d| n * 10 + u64::from(d - b'0'));
    (n <= i32::MAX as u64).then_some(n)
}

fn number_in(b: &[u8], min: u64, max: u64) -> bool {
    number(b).is_some_and(|n| (min..=max).contains(&n))
}

/// `<n>,<n>` repeated: true when there are `pairs` pairs (`None` = one or more).
fn coordinates(b: &[u8], pairs: Option<usize>) -> bool {
    let mut count = 0usize;
    for part in b.split(|c| *c == b',') {
        if number(part).is_none() {
            return false;
        }
        count += 1;
    }
    count.is_multiple_of(2) && count >= 2 && pairs.is_none_or(|p| count == p * 2)
}

/// Whether `cmd` (without ETX) is exactly one of the allowlisted commands of `dialect`.
fn allowed(cmd: &[u8], dialect: GpglDialect) -> bool {
    match dialect {
        GpglDialect::Cameo12 => allowed_cameo12(cmd),
        GpglDialect::Cameo3Plus | GpglDialect::Cameo4Plus => allowed_tool_form(cmd, dialect),
    }
}

/// `\<n>,<n>`, `Z<n>,<n>`, `M<n>,<n>` and `D<n>,<n>[,<n>,<n>...]`, shared by every dialect.
fn allowed_motion(cmd: &[u8]) -> bool {
    if let Some(r) = cmd
        .strip_prefix(b"\\")
        .or_else(|| cmd.strip_prefix(b"Z"))
        .or_else(|| cmd.strip_prefix(b"M"))
    {
        return coordinates(r, Some(1));
    }
    if let Some(r) = cmd.strip_prefix(b"D") {
        return coordinates(r, None);
    }
    false
}

fn allowed_cameo12(cmd: &[u8]) -> bool {
    const FIXED: &[&[u8]] = &[
        b"FY0", b"FY1", b"FN0", b"TB50,0", b"TB50,1", b"L0", b"FE0,0", b"FF0,0,0", b"H", b"FG",
    ];
    if FIXED.contains(&cmd) {
        return true;
    }
    let [s_min, s_max] = speed_range(GpglDialect::Cameo12);
    let [f_min, f_max] = force_range(GpglDialect::Cameo12);
    if let Some(r) = cmd.strip_prefix(b"!") {
        return number_in(r, s_min.into(), s_max.into());
    }
    if let Some(r) = cmd.strip_prefix(b"FX") {
        return number_in(r, f_min.into(), f_max.into());
    }
    if let Some(r) = cmd.strip_prefix(b"FC") {
        return number_in(r, FC_RANGE[0].into(), FC_RANGE[1].into());
    }
    allowed_motion(cmd)
}

/// The Cameo3+ and Cameo4+ list (gpgl.md section 10).
fn allowed_tool_form(cmd: &[u8], dialect: GpglDialect) -> bool {
    const FIXED: &[&[u8]] = &[
        b"FN0", b"TB50,0", b"J1", b"FE0,1", b"FF0,0,1", b"FY0", b"L0", b"H",
    ];
    if FIXED.contains(&cmd) {
        return true;
    }
    let [s_min, s_max] = speed_range(dialect);
    let [f_min, f_max] = force_range(dialect);
    if let Some(r) = cmd.strip_prefix(b"TG") {
        return number(r).is_some_and(|n| MAT_CODES.iter().any(|c| u64::from(*c) == n));
    }
    if let Some(r) = cmd.strip_prefix(b"TJ") {
        return dialect == GpglDialect::Cameo4Plus
            && number(r).is_some_and(|n| ACCELERATIONS.iter().any(|a| u64::from(*a) == n));
    }
    if let Some(r) = cmd.strip_prefix(b"!").and_then(|r| r.strip_suffix(b",1")) {
        return number_in(r, s_min.into(), s_max.into());
    }
    if let Some(r) = cmd.strip_prefix(b"FX").and_then(|r| r.strip_suffix(b",1")) {
        return number_in(r, f_min.into(), f_max.into());
    }
    if let Some(r) = cmd
        .strip_prefix(b"FC")
        .and_then(|r| r.strip_suffix(b",1,1"))
    {
        return number_in(r, FC_RANGE[0].into(), FC_RANGE[1].into());
    }
    allowed_motion(cmd)
}

fn reject(offset: usize, token: &[u8]) -> SafetyError {
    let forbidden = token.starts_with(b"FB")
        || token
            .strip_prefix(b"TB")
            .is_some_and(|after| tb_code(after) == Some(72));
    let mut shown = render_raw(&token[..token.len().min(SHOW_MAX)]);
    if token.len() > SHOW_MAX {
        shown.push_str("...");
    }
    if forbidden {
        SafetyError::Forbidden { command: shown }
    } else {
        SafetyError::Unrecognised {
            offset,
            bytes: shown,
        }
    }
}

/// Commands of the Cameo12 list that a job never carries: `FG` asks the firmware
/// version, and its reply would wait in the plotter until the driver's next status
/// question reads it as the status (gpgl.md section 9). It stays allowed in fragments.
const NEVER_IN_A_JOB: &[&[u8]] = &[b"FG"];

/// Parses all of `bytes` into allowlisted tokens, or names the first token that is not.
/// In a job (`job` true) `ESC 0x04` is allowed only at offset 0, `ESC 0x05` never, and
/// no command of [`NEVER_IN_A_JOB`].
fn tokenize(bytes: &[u8], job: bool, dialect: GpglDialect) -> Result<Vec<Token<'_>>, SafetyError> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == ESC {
            match bytes.get(i + 1) {
                Some(&code @ (0x04 | 0x05)) if !job || (code == 0x04 && i == 0) => {
                    out.push(Token::Esc(code));
                    i += 2;
                }
                _ => return Err(reject(i, &bytes[i..bytes.len().min(i + 2)])),
            }
            continue;
        }
        let Some(len) = bytes[i..].iter().position(|b| *b == ETX) else {
            // Bytes after the last ETX: never complete, never sent.
            return Err(reject(i, &bytes[i..]));
        };
        let cmd = &bytes[i..i + len];
        if !allowed(cmd, dialect) || (job && NEVER_IN_A_JOB.contains(&cmd)) {
            return Err(reject(i, cmd));
        }
        out.push(Token::Command(cmd));
        i += len + 1;
    }
    Ok(out)
}

/// Checks a complete job for the Cameo 1 and 2 dialect: [`check_safe_for`] with `Cameo12`.
pub fn check_safe(bytes: &[u8]) -> Result<(), SafetyError> {
    check_safe_for(bytes, GpglDialect::Cameo12)
}

/// Checks a complete job against the allowlist of `dialect`: every byte belongs to an
/// allowlisted token, and the raw bytes end with exactly `H` + ETX.
pub fn check_safe_for(bytes: &[u8], dialect: GpglDialect) -> Result<(), SafetyError> {
    let tokens = tokenize(bytes, true, dialect)?;
    if !bytes.ends_with(b"H\x03") || tokens.last() != Some(&Token::Command(b"H")) {
        return Err(SafetyError::NotTerminated);
    }
    Ok(())
}

/// A job that passed [`check_safe`]. [`CheckedJob::check`] is the only way
/// to build one, and [`crate::transport::Transport::send_job`] takes only
/// this type, so no transport can skip the safety check.
///
/// ```compile_fail
/// use flatcraft_device::gpgl::{CheckedJob, EmittedJob};
/// use flatcraft_device::GpglDialect;
/// let job = EmittedJob { bytes: b"FB1\x03H\x03".to_vec(), listing: vec![], collapsed: vec![], dialect: GpglDialect::Cameo12 };
/// let _ = CheckedJob(job);
/// ```
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct CheckedJob(EmittedJob);

impl CheckedJob {
    /// Runs [`check_safe_for`] on the job's bytes with the job's dialect.
    pub fn check(job: EmittedJob) -> Result<Self, SafetyError> {
        check_safe_for(&job.bytes, job.dialect)?;
        Ok(Self(job))
    }

    /// The dialect the job was checked for.
    pub fn dialect(&self) -> GpglDialect {
        self.0.dialect
    }
}

/// Read access only: the bytes cannot change after the check.
impl std::ops::Deref for CheckedJob {
    type Target = EmittedJob;

    fn deref(&self) -> &EmittedJob {
        &self.0
    }
}

/// Like [`check_safe`] but without the `H` rule, for short sequences such as a status query.
/// It uses the Cameo12 list.
pub fn check_safe_fragment(bytes: &[u8]) -> Result<(), SafetyError> {
    tokenize(bytes, false, GpglDialect::Cameo12).map(|_| ())
}

#[cfg(test)]
mod tests {
    use super::*;
    use proptest::prelude::*;

    fn encode(tokens: &[Token<'_>]) -> Vec<u8> {
        let mut out = Vec::new();
        for t in tokens {
            match t {
                Token::Esc(c) => out.extend_from_slice(&[ESC, *c]),
                Token::Command(c) => {
                    out.extend_from_slice(c);
                    out.push(ETX);
                }
            }
        }
        out
    }

    #[test]
    fn forbidden_commands_are_named() {
        for bad in [
            &b"FB1\x03H\x03"[..],
            b"TB72,1\x03H\x03",
            b"TB072,1\x03H\x03",
            b"TB 72,1\x03H\x03",
            b"TB+72,1\x03H\x03",
            b"\x1b\x04FB1\x03H\x03",
            b"M1,1\x03FB1",
            b"TB72",
        ] {
            assert!(
                matches!(check_safe(bad), Err(SafetyError::Forbidden { .. })),
                "{bad:?}"
            );
        }
    }

    #[test]
    fn anything_else_is_unrecognised() {
        for bad in [
            &b"fb1\x03H\x03"[..],
            b" FB1\x03H\x03",
            b"L0\nFB1\x03H\x03",
            b"F\x1b\x04B1\x03H\x03",
            b"\x1b\x15FB1\x03H\x03",
            b"M1,1\x1b\x04FB1\x03H\x03",
            b"M1\x1b\x03FB1\x03H\x03",
            b"\x01FB1\x03H\x03",
            b"TB71\x03H\x03",
            b"FA\x03H\x03",
            b"SO0\x03H\x03",
            b"!0\x03H\x03",
            b"!11\x03H\x03",
            b"!05\x03H\x03",
            b"FX34\x03H\x03",
            b"FC101\x03H\x03",
            b"M-1,0\x03H\x03",
            b"M+1,0\x03H\x03",
            b"M 1,0\x03H\x03",
            b"M01,0\x03H\x03",
            b"M1,2,3\x03H\x03",
            b"M2147483648,0\x03H\x03",
            b"D1,2,3\x03H\x03",
            b"D\x03H\x03",
            b"D1,,2\x03H\x03",
            b"\x1b",
            b"H\x1b\x05\x03",
            b"\x1b\x04\x1b\x04H\x03",
            b"\x1b\x05H\x03",
            b"\x1b\x04\x1b\x05H\x03",
            b"M1,1\x03\x1b\x04H\x03",
        ] {
            assert!(
                matches!(check_safe(bad), Err(SafetyError::Unrecognised { .. })),
                "{bad:?}: {:?}",
                check_safe(bad)
            );
        }
    }

    #[test]
    fn allowlisted_tokens_pass() {
        assert_eq!(
            check_safe(
                b"\x1b\x04!10\x03FX33\x03FC0\x03FC100\x03FY0\x03FY1\x03FN0\x03TB50,0\x03TB50,1\x03\\0,0\x03Z12192,6096\x03L0\x03FE0,0\x03FF0,0,0\x03M0,2147483647\x03D1,2,3,4\x03H\x03"
            ),
            Ok(())
        );
        assert_eq!(check_safe_fragment(b""), Ok(()));
        assert_eq!(check_safe_fragment(b"\x1b\x05"), Ok(()));
        assert_eq!(check_safe_fragment(b"\x1b\x04\x1b\x05\x1b\x04"), Ok(()));
    }

    #[test]
    fn fg_is_allowed_in_a_fragment_but_never_in_a_job() {
        assert_eq!(check_safe_fragment(b"FG\x03"), Ok(()));
        for d in DIALECTS {
            assert!(
                matches!(
                    check_safe_for(b"\x1b\x04FG\x03H\x03", d),
                    Err(SafetyError::Unrecognised { offset: 2, .. })
                ),
                "{d:?}"
            );
        }
    }

    #[test]
    fn job_must_end_with_home() {
        assert_eq!(check_safe(b""), Err(SafetyError::NotTerminated));
        assert_eq!(check_safe(b"M1,1\x03"), Err(SafetyError::NotTerminated));
        assert!(matches!(
            check_safe(b"H\x03\x1b\x05"),
            Err(SafetyError::Unrecognised { offset: 2, .. })
        ));
        assert!(matches!(
            check_safe(b"H\x03\x1b\x04"),
            Err(SafetyError::Unrecognised { offset: 2, .. })
        ));
    }

    #[test]
    fn each_dialect_has_its_own_list() {
        use GpglDialect::*;
        let ok = |cmd: &[u8], d| allowed(cmd, d);
        for d in [Cameo3Plus, Cameo4Plus] {
            assert_eq!(check_safe_for(b"\x1b\x04H\x03", d), Ok(()));
            for good in [
                &b"TG0"[..],
                b"TG9",
                b"J1",
                b"!10,1",
                b"FX33,1",
                b"FC0,1,1",
                b"FC100,1,1",
                b"FE0,1",
                b"FF0,0,1",
                b"FY0",
                b"M1,2",
            ] {
                assert!(ok(good, d), "{d:?} {good:?}");
            }
            for bad in [
                &b"!5"[..],
                b"FX10",
                b"FC18",
                b"FE0,0",
                b"FF0,0,0",
                b"FY1",
                b"FG",
                b"TB50,1",
                b"TG3",
                b"TG01",
                b"J2",
                b"TJ1",
                b"!5,2",
                b"!5,1,1",
                b"FC18,18,1",
                b"FC101,1,1",
                b"!0,1",
            ] {
                assert!(!ok(bad, d), "{d:?} {bad:?}");
            }
        }
        assert!(!ok(b"TJ0", Cameo3Plus) && !ok(b"TJ3", Cameo3Plus));
        assert!(ok(b"TJ0", Cameo4Plus) && ok(b"TJ3", Cameo4Plus));
        assert!(!ok(b"!11,1", Cameo3Plus) && ok(b"!30,1", Cameo4Plus) && !ok(b"!31,1", Cameo4Plus));
        assert!(
            !ok(b"FX34,1", Cameo3Plus) && ok(b"FX40,1", Cameo4Plus) && !ok(b"FX41,1", Cameo4Plus)
        );
        for tool_form in [
            &b"TG1"[..],
            b"J1",
            b"!5,1",
            b"FX10,1",
            b"FC18,1,1",
            b"FE0,1",
            b"FF0,0,1",
        ] {
            assert!(!ok(tool_form, Cameo12), "{tool_form:?}");
        }
    }

    fn fragments() -> impl Strategy<Value = Vec<u8>> {
        prop::collection::vec(
            prop_oneof![
                prop::sample::select(vec![
                    &b"\x1b"[..],
                    b"\x04",
                    b"\x05",
                    b"\x15",
                    b"\x03",
                    b"FB1",
                    b"TB72",
                    b"TB50,0",
                    b"H",
                    b"M1,1",
                    b"D1,2,3,4",
                    b"!5",
                    b"FX10",
                    b"FC18",
                    b"0",
                    b",",
                    b" ",
                    b"\n",
                    b"FY1",
                    b"L0",
                    b"TG1",
                    b"TG3",
                    b"J1",
                    b"TJ0",
                    b"TJ3",
                    b"!5,1",
                    b"!30,1",
                    b"FX10,1",
                    b"FX40,1",
                    b"FC18,1,1",
                    b"FE0,1",
                    b"FF0,0,1",
                    b"FY0",
                ])
                .prop_map(<[u8]>::to_vec),
                any::<u8>().prop_map(|b| vec![b]),
            ],
            0..24,
        )
        .prop_map(|v| v.concat())
    }

    /// Whole commands, each closed by ETX, from every dialect's list and some that are on
    /// none, so that many generated jobs pass the check of one dialect and fail another.
    fn command_runs() -> impl Strategy<Value = Vec<u8>> {
        prop::collection::vec(
            prop::sample::select(vec![
                &b"!5"[..],
                b"!5,1",
                b"!11,1",
                b"!30,1",
                b"FX10",
                b"FX10,1",
                b"FX34,1",
                b"FX40,1",
                b"FC18",
                b"FC18,1,1",
                b"FC0,1,1",
                b"FY0",
                b"FY1",
                b"FE0,0",
                b"FE0,1",
                b"FF0,0,0",
                b"FF0,0,1",
                b"TG1",
                b"TG3",
                b"J1",
                b"J2",
                b"TJ0",
                b"TJ3",
                b"FN0",
                b"TB50,0",
                b"TB50,1",
                b"L0",
                b"M200,200",
                b"D1,2,3,4",
                b"FG",
                b"FB1",
                b"TB72",
                b"\x1b\x05",
                b"H",
            ])
            .prop_map(|c| {
                let mut v = c.to_vec();
                if !c.starts_with(&[ESC]) {
                    v.push(ETX);
                }
                v
            }),
            0..12,
        )
        .prop_map(|v| v.concat())
    }

    fn only_allowlisted(tokens: &[Token<'_>], dialect: GpglDialect) -> bool {
        tokens.iter().all(|t| match t {
            Token::Esc(c) => *c == 0x04 || *c == 0x05,
            Token::Command(c) => {
                allowed(c, dialect) && !c.starts_with(b"FB") && !c.starts_with(b"TB72")
            }
        })
    }

    const DIALECTS: [GpglDialect; 3] = [
        GpglDialect::Cameo12,
        GpglDialect::Cameo3Plus,
        GpglDialect::Cameo4Plus,
    ];

    /// One command of the dialect's own list (gpgl.md sections 9 and 10), without its ETX.
    fn valid_command(dialect: GpglDialect) -> BoxedStrategy<Vec<u8>> {
        let tool = dialect != GpglDialect::Cameo12;
        let [s_min, s_max] = speed_range(dialect);
        let [f_min, f_max] = force_range(dialect);
        let tool_arg: &'static str = if tool { ",1" } else { "" };
        let fc_arg: &'static str = if tool { ",1,1" } else { "" };
        let mut fixed: Vec<&'static [u8]> = if tool {
            vec![
                b"FN0", b"TB50,0", b"J1", b"FE0,1", b"FF0,0,1", b"FY0", b"L0",
            ]
        } else {
            // The whole fixed Cameo12 list; its only lift form is FE0,0 (gpgl.md sections 3 and 9).
            vec![
                b"FN0", b"TB50,0", b"TB50,1", b"FY0", b"FY1", b"L0", b"FE0,0", b"FF0,0,0",
            ]
        };
        if dialect == GpglDialect::Cameo4Plus {
            fixed.extend([&b"TJ0"[..], b"TJ3"]);
        }
        let coord = || 0u32..20_000;
        let mut arms: Vec<BoxedStrategy<Vec<u8>>> = vec![
            prop::sample::select(fixed).prop_map(<[u8]>::to_vec).boxed(),
            (s_min..=s_max)
                .prop_map(move |n| format!("!{n}{tool_arg}").into_bytes())
                .boxed(),
            (f_min..=f_max)
                .prop_map(move |n| format!("FX{n}{tool_arg}").into_bytes())
                .boxed(),
            (FC_RANGE[0]..=FC_RANGE[1])
                .prop_map(move |n| format!("FC{n}{fc_arg}").into_bytes())
                .boxed(),
            (coord(), coord())
                .prop_map(|(y, x)| format!("M{y},{x}").into_bytes())
                .boxed(),
            (coord(), coord())
                .prop_map(|(y, x)| format!("Z{y},{x}").into_bytes())
                .boxed(),
            (coord(), coord())
                .prop_map(|(y, x)| format!("\\{y},{x}").into_bytes())
                .boxed(),
            prop::collection::vec((coord(), coord()), 1..17)
                .prop_map(|pts| {
                    let pts: Vec<String> = pts.iter().map(|(y, x)| format!("{y},{x}")).collect();
                    format!("D{}", pts.join(",")).into_bytes()
                })
                .boxed(),
        ];
        if tool {
            arms.push(
                prop::sample::select(MAT_CODES.to_vec())
                    .prop_map(|n| format!("TG{n}").into_bytes())
                    .boxed(),
            );
        }
        proptest::strategy::Union::new(arms).boxed()
    }

    /// A job made only of the dialect's own commands: `ESC 0x04`, commands, `H`.
    fn valid_job(dialect: GpglDialect) -> impl Strategy<Value = Vec<u8>> {
        prop::collection::vec(valid_command(dialect), 0..12).prop_map(|cmds| {
            let mut bytes = vec![ESC, 0x04];
            for c in cmds {
                bytes.extend_from_slice(&c);
                bytes.push(ETX);
            }
            bytes.extend_from_slice(b"H\x03");
            bytes
        })
    }

    /// A job `check_safe_for` accepted holds only tokens of the dialect's own list, `ESC 0x04`
    /// only first, no `ESC 0x05`, and ends with `H`.
    fn job_holds(bytes: &[u8], dialect: GpglDialect) -> Result<(), TestCaseError> {
        if check_safe_for(bytes, dialect).is_err() {
            return Ok(());
        }
        let tokens =
            tokenize(bytes, true, dialect).map_err(|e| TestCaseError::fail(e.to_string()))?;
        prop_assert_eq!(encode(&tokens), bytes.to_vec());
        prop_assert!(only_allowlisted(&tokens, dialect));
        prop_assert!(!tokens.contains(&Token::Command(&b"FG"[..])), "FG in a job");
        for (i, t) in tokens.iter().enumerate() {
            match t {
                Token::Esc(0x04) => prop_assert_eq!(i, 0),
                Token::Esc(_) => prop_assert!(false, "ESC in a job: {:?}", t),
                Token::Command(_) => {}
            }
        }
        prop_assert_eq!(tokens.last(), Some(&Token::Command(&b"H"[..])));
        Ok(())
    }

    /// The seed of every property run in CI, as `CI_SEED` in
    /// flatcraft-path's `tests/support/shapes.rs`: CI draws the same cases on
    /// every run and every OS, so a red run is real and repeats. A failure
    /// still writes its `cc` line to the `proptest-regressions` file, which
    /// replays first.
    const CI_SEED: u64 = 0x5eed_f1a7_c4af_7016;

    /// The proptest settings of a CI property run of `cases` cases.
    fn ci_config(cases: u32) -> proptest::test_runner::Config {
        proptest::test_runner::Config {
            cases,
            rng_seed: proptest::test_runner::RngSeed::Fixed(CI_SEED),
            ..proptest::test_runner::Config::default()
        }
    }

    proptest! {
        #![proptest_config(ci_config(256))]
        #[test]
        fn accepted_bytes_are_only_allowlisted_tokens(
            bytes in prop::collection::vec(any::<u8>(), 0..64)
        ) {
            if let Ok(tokens) = tokenize(&bytes, false, GpglDialect::Cameo12) {
                prop_assert_eq!(encode(&tokens), bytes.clone());
                prop_assert!(only_allowlisted(&tokens, GpglDialect::Cameo12));
            }
        }

        #[test]
        fn accepted_jobs_hold_only_their_dialects_tokens(
            init in any::<bool>(),
            body in prop_oneof![fragments(), command_runs()],
            home in any::<bool>(),
        ) {
            // Most random bodies are refused; the init and the closing H make some pass.
            let mut bytes = if init { vec![ESC, 0x04] } else { vec![] };
            bytes.extend_from_slice(&body);
            if home {
                bytes.extend_from_slice(b"H\x03");
            }
            for d in DIALECTS {
                job_holds(&bytes, d)?;
            }
        }

        /// The accept branch of `job_holds` runs for every dialect: each
        /// generated job is valid for its dialect, so the check must take it.
        #[test]
        fn valid_jobs_of_each_dialect_are_accepted_and_hold(
            jobs in (valid_job(GpglDialect::Cameo12), valid_job(GpglDialect::Cameo3Plus), valid_job(GpglDialect::Cameo4Plus)),
        ) {
            let (c12, c3, c4) = jobs;
            for (job, dialect) in [
                (c12, GpglDialect::Cameo12),
                (c3, GpglDialect::Cameo3Plus),
                (c4, GpglDialect::Cameo4Plus),
            ] {
                prop_assert!(check_safe_for(&job, dialect).is_ok(), "{:?} refused for {:?}", job, dialect);
                for d in DIALECTS {
                    job_holds(&job, d)?;
                }
            }
        }

        #[test]
        fn accepted_fragments_are_only_allowlisted_tokens(bytes in fragments()) {
            if let Ok(tokens) = tokenize(&bytes, false, GpglDialect::Cameo12) {
                prop_assert_eq!(encode(&tokens), bytes.clone());
                prop_assert!(only_allowlisted(&tokens, GpglDialect::Cameo12));
            }
        }
    }
}
