//! The closed set of GPGL commands FlatCraft can build (gpgl.md sections 3 and 9).
//!
//! There is deliberately no raw or string variant and no variant for the calibration writes
//! `FB` and `TB72` (gpgl.md section 6), so no code path can build them.

use super::meaning;
use crate::profile::GpglDialect;

/// The protocol speed limits of `dialect` (gpgl.md sections 3 and 10): 1-10, and 1-30 on
/// Cameo4+. A plotter preset can only narrow them.
pub fn speed_range(dialect: GpglDialect) -> [u8; 2] {
    match dialect {
        GpglDialect::Cameo12 | GpglDialect::Cameo3Plus => [1, 10],
        GpglDialect::Cameo4Plus => [1, 30],
    }
}

/// The protocol force limits of `dialect` (gpgl.md sections 3 and 10): 1-33, and 1-40 on
/// Cameo4+, where only presets of the Alpha models allow more than 33.
pub fn force_range(dialect: GpglDialect) -> [u8; 2] {
    match dialect {
        GpglDialect::Cameo12 | GpglDialect::Cameo3Plus => [1, 33],
        GpglDialect::Cameo4Plus => [1, 40],
    }
}

/// The `TG` mat codes of Cameo3+ and Cameo4+ (gpgl.md section 10): 0 roll, 1 mat 12x12,
/// 2 mat 12x24, 8 mat 15x15, 9 mat 24x24.
pub const MAT_CODES: [u8; 5] = [0, 1, 2, 8, 9];
/// The `TJ` values Cameo4+ jobs send (gpgl.md section 10).
pub const ACCELERATIONS: [u8; 2] = [0, 3];
/// FlatCraft's FC limit until captures say more (gpgl.md section 3, notes on FC).
pub const FC_RANGE: [u16; 2] = [0, 100];
/// The largest FC value to give: newer plotters ignore 100 and more
/// (`docs/protocol/research/blade-offsets.md`). A stored 100 still loads, shows
/// and is sent.
pub const FC_MAX: u16 = 99;
/// At most this many points in one `D` command (gpgl.md section 9).
pub const MAX_DRAW_POINTS: usize = 16;

const ESC: u8 = 0x1b;
const ETX: u8 = 0x03;

/// A point in device units, sent as `y,x` (gpgl.md section 2).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DevPoint {
    pub y: i32,
    pub x: i32,
}

/// The two `TB50` orientation forms.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Tb50Mode {
    /// `TB50,0`
    Portrait,
    /// `TB50,1`
    Landscape,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GpglCommand {
    /// `ESC 0x04`
    Init,
    /// `ESC 0x05`
    StatusQuery,
    /// `FG`
    FirmwareQuery,
    /// `!<s>`
    Speed(u8),
    /// `FX<f>`
    Force(u8),
    /// `FC<p>`
    BladeOffset(u16),
    /// `FY0` (on) / `FY1` (off)
    TrackEnhancing(bool),
    /// `FN0`
    OrientationPortrait,
    /// `TB50,0` / `TB50,1`
    Tb50(Tb50Mode),
    /// `\<y>,<x>`
    WorkAreaUpperLeft(DevPoint),
    /// `Z<y>,<x>`
    WorkAreaLowerRight(DevPoint),
    /// `L0`
    LineTypeSolid,
    /// `FE0,0`
    LiftBetweenPaths,
    /// `FF0,0,0`
    CornerDefault,
    /// `M<y>,<x>`
    Move(DevPoint),
    /// `D<y>,<x>[,<y>,<x>...]`
    Draw(Vec<DevPoint>),
    /// `H`
    Home,
    /// `SO0`: the carriage's place becomes the origin. Only in the feed block that ends a job on a
    /// roll (gpgl.md section 9).
    SetOrigin,
    /// `TG<n>`: the mat code (Cameo3+ and Cameo4+ only).
    MatType(u8),
    /// `J1`: tool holder 1 (Cameo3+ and Cameo4+ only).
    ToolHolder1,
    /// `TJ<n>`: acceleration, 0 or 3 (Cameo4+ only).
    Acceleration(u8),
}

/// Rounds a length to 0.01 mm for messages.
fn mm2(v: f64) -> f64 {
    (v * 100.0).round() / 100.0
}

#[derive(Debug, Clone, PartialEq, thiserror::Error)]
pub enum EmitError {
    #[error("{field} {value} is out of range, allowed is {min} to {max}")]
    OutOfRange {
        field: &'static str,
        value: i64,
        min: i64,
        max: i64,
    },
    #[error(
        "{axis} = {} mm ({} mm on the grid + {} mm grid origin) in {note} lies outside the mat (0 to {} mm) after mirror and scale (device units {value}, allowed 0 to {max})",
        mm2(.mm + .origin_mm), mm2(*.mm), mm2(*.origin_mm), mm2(*.max_mm)
    )]
    CoordinateOutOfRange {
        note: String,
        axis: &'static str,
        /// The point's coordinate on this axis as given (on the grid), in mm.
        mm: f64,
        /// The grid origin of the mat on this axis, in mm.
        origin_mm: f64,
        /// The physical mat size on this axis in mm.
        max_mm: f64,
        /// The rounded device value after mirror and scale.
        value: f64,
        /// The media size on this axis in device units.
        max: i64,
    },
    /// The paths do not fit the plotter's knife compensation: sending them would compensate
    /// the blade offset twice, or not at all.
    #[error(
        "the plotter preset uses {profile} knife compensation, but the paths are {geometry}, so the blade offset would be handled twice or not at all"
    )]
    CompensationMismatch {
        profile: &'static str,
        geometry: &'static str,
    },
    /// Speeds inside a path need FC0, one value per point, none above the job's.
    #[error("the speeds inside a path cannot be sent: {reason}")]
    SpeedInPath { reason: String },
    /// A command that the dialect does not have, for example `FY1` on a Cameo 3 or later.
    #[error("this command is not part of the GPGL dialect of the plotter")]
    DialectNotSupported,
    /// An export machine reached the GPGL emitter. Internal: export jobs
    /// never go through it.
    #[error("internal error: this machine writes a file for other software, not GPGL")]
    NotGpgl,
    /// A machine that does not write HPGL reached the HPGL emitter. Internal:
    /// the caller picks the emitter by the machine's protocol.
    #[error("internal error: this machine does not write HPGL")]
    NotHpgl,
    #[error(
        "mat '{id}' ({} x {} mm grid) has no mat code on a Cameo 3 or later, only the roll and the 12x12, 12x24, 15x15 and 24x24 inch mats do",
        mm2(*.width_mm), mm2(*.height_mm)
    )]
    NoMatCode {
        id: String,
        width_mm: f64,
        height_mm: f64,
    },
    #[error("media '{id}' is not part of this plotter profile")]
    UnknownMedia { id: String },
    #[error("the job has no path with at least 2 points, there is nothing to cut")]
    EmptyJob,
    #[error("a draw command needs at least one point")]
    EmptyDraw,
    #[error("the plotter profile is not usable: {reason}")]
    InvalidProfile { reason: String },
}

fn check_range(field: &'static str, value: i64, min: i64, max: i64) -> Result<(), EmitError> {
    if value < min || value > max {
        return Err(EmitError::OutOfRange {
            field,
            value,
            min,
            max,
        });
    }
    Ok(())
}

/// Refuses an FC value outside [`FC_RANGE`], and says up to which one to give.
pub(super) fn check_fc(fc: u16) -> Result<(), EmitError> {
    if (FC_RANGE[0]..=FC_RANGE[1]).contains(&fc) {
        return Ok(());
    }
    Err(EmitError::OutOfRange {
        field: "fc",
        value: fc.into(),
        min: FC_RANGE[0].into(),
        max: FC_MAX.into(),
    })
}

fn check_point(p: &DevPoint) -> Result<(), EmitError> {
    // Negative numbers are never emitted (gpgl.md section 2).
    check_range("y", p.y.into(), 0, i32::MAX.into())?;
    check_range("x", p.x.into(), 0, i32::MAX.into())
}

fn push_point(out: &mut Vec<u8>, p: &DevPoint) {
    out.extend_from_slice(format!("{},{}", p.y, p.x).as_bytes());
}

impl GpglCommand {
    /// The exact bytes of this command, including the closing ETX for text commands.
    ///
    /// Every value is checked against the gpgl.md limits here too, so a hand-built command
    /// can never produce out-of-range bytes.
    ///
    /// Cameo3+ and Cameo4+ send speed, force, blade offset, lift and corners in their tool
    /// argument forms, always for tool 1 (gpgl.md section 10). A command that is not part of
    /// `dialect` gives [`EmitError::DialectNotSupported`].
    pub fn to_bytes(&self, dialect: GpglDialect) -> Result<Vec<u8>, EmitError> {
        let tool = dialect != GpglDialect::Cameo12;
        let not_here = || Err(EmitError::DialectNotSupported);
        let text: Vec<u8> = match self {
            GpglCommand::Init => return Ok(vec![ESC, 0x04]),
            GpglCommand::StatusQuery => return Ok(vec![ESC, 0x05]),
            GpglCommand::FirmwareQuery => b"FG".to_vec(),
            GpglCommand::Speed(s) => {
                let [min, max] = speed_range(dialect);
                check_range("speed", (*s).into(), min.into(), max.into())?;
                if tool {
                    format!("!{s},1").into_bytes()
                } else {
                    format!("!{s}").into_bytes()
                }
            }
            GpglCommand::Force(f) => {
                let [min, max] = force_range(dialect);
                check_range("force", (*f).into(), min.into(), max.into())?;
                if tool {
                    format!("FX{f},1").into_bytes()
                } else {
                    format!("FX{f}").into_bytes()
                }
            }
            GpglCommand::BladeOffset(fc) => {
                check_fc(*fc)?;
                if tool {
                    format!("FC{fc},1,1").into_bytes()
                } else {
                    format!("FC{fc}").into_bytes()
                }
            }
            // `FY1` is never sent on Cameo3+ or Cameo4+: one sender uses it there as an
            // AutoBlade reset (gpgl.md section 10).
            GpglCommand::TrackEnhancing(false) if tool => return not_here(),
            GpglCommand::TrackEnhancing(on) => if *on { b"FY0" } else { b"FY1" }.to_vec(),
            GpglCommand::OrientationPortrait => b"FN0".to_vec(),
            GpglCommand::Tb50(mode) => match mode {
                Tb50Mode::Portrait => b"TB50,0".to_vec(),
                Tb50Mode::Landscape => b"TB50,1".to_vec(),
            },
            GpglCommand::WorkAreaUpperLeft(p) => {
                check_point(p)?;
                let mut v = b"\\".to_vec();
                push_point(&mut v, p);
                v
            }
            GpglCommand::WorkAreaLowerRight(p) => {
                check_point(p)?;
                let mut v = b"Z".to_vec();
                push_point(&mut v, p);
                v
            }
            GpglCommand::LineTypeSolid => b"L0".to_vec(),
            GpglCommand::LiftBetweenPaths if tool => b"FE0,1".to_vec(),
            GpglCommand::LiftBetweenPaths => b"FE0,0".to_vec(),
            GpglCommand::CornerDefault if tool => b"FF0,0,1".to_vec(),
            GpglCommand::CornerDefault => b"FF0,0,0".to_vec(),
            GpglCommand::Move(p) => {
                check_point(p)?;
                let mut v = b"M".to_vec();
                push_point(&mut v, p);
                v
            }
            GpglCommand::Draw(points) => {
                if points.is_empty() {
                    return Err(EmitError::EmptyDraw);
                }
                let mut v = b"D".to_vec();
                for (i, p) in points.iter().enumerate() {
                    check_point(p)?;
                    if i > 0 {
                        v.push(b',');
                    }
                    push_point(&mut v, p);
                }
                v
            }
            GpglCommand::Home => b"H".to_vec(),
            GpglCommand::SetOrigin => b"SO0".to_vec(),
            GpglCommand::MatType(n) if tool && MAT_CODES.contains(n) => {
                format!("TG{n}").into_bytes()
            }
            GpglCommand::ToolHolder1 if tool => b"J1".to_vec(),
            GpglCommand::Acceleration(n)
                if dialect == GpglDialect::Cameo4Plus && ACCELERATIONS.contains(n) =>
            {
                format!("TJ{n}").into_bytes()
            }
            GpglCommand::MatType(_) | GpglCommand::ToolHolder1 | GpglCommand::Acceleration(_) => {
                return not_here();
            }
        };
        let mut out = text;
        out.push(ETX);
        Ok(out)
    }

    /// A short meaning for the job listing in `dialect`. The texts are shared with the decoder.
    pub fn describe(&self, dialect: GpglDialect) -> String {
        let tool = i64::from(dialect != GpglDialect::Cameo12);
        match self {
            GpglCommand::Init => meaning::INIT.into(),
            GpglCommand::StatusQuery => meaning::STATUS_QUERY.into(),
            GpglCommand::FirmwareQuery => meaning::FIRMWARE_QUERY.into(),
            // The tool forms send tool 1 and, for FC, the second value 1 (gpgl.md section 10).
            GpglCommand::Speed(s) if tool == 1 => meaning::speed_for_tool((*s).into(), 1),
            GpglCommand::Speed(s) => meaning::speed((*s).into()),
            GpglCommand::Force(f) if tool == 1 => meaning::force_for_tool((*f).into(), 1),
            GpglCommand::Force(f) => meaning::force((*f).into()),
            GpglCommand::BladeOffset(fc) if tool == 1 => {
                meaning::blade_offset_for_tool((*fc).into(), 1, 1)
            }
            GpglCommand::BladeOffset(fc) => meaning::blade_offset((*fc).into()),
            GpglCommand::TrackEnhancing(on) => meaning::track_enhancing(*on).into(),
            GpglCommand::OrientationPortrait => meaning::ORIENTATION_PORTRAIT.into(),
            GpglCommand::Tb50(mode) => meaning::tb50(*mode == Tb50Mode::Landscape).into(),
            GpglCommand::WorkAreaUpperLeft(p) => {
                meaning::work_area_upper_left(p.y.into(), p.x.into())
            }
            GpglCommand::WorkAreaLowerRight(p) => {
                meaning::work_area_lower_right(p.y.into(), p.x.into())
            }
            GpglCommand::LineTypeSolid => meaning::LINE_SOLID.into(),
            GpglCommand::LiftBetweenPaths => meaning::lift(&[0, tool]),
            GpglCommand::CornerDefault => meaning::corner(0, 0, tool),
            GpglCommand::Move(p) => meaning::move_to(p.y.into(), p.x.into()),
            GpglCommand::Draw(points) => meaning::draw(points.len()),
            GpglCommand::Home => meaning::HOME.into(),
            GpglCommand::SetOrigin => meaning::SET_ORIGIN.into(),
            GpglCommand::MatType(n) => meaning::mat_type((*n).into()),
            GpglCommand::ToolHolder1 => meaning::tool_holder(1),
            GpglCommand::Acceleration(n) => meaning::acceleration((*n).into()),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn bytes(c: GpglCommand) -> Result<Vec<u8>, EmitError> {
        c.to_bytes(GpglDialect::Cameo12)
    }

    #[test]
    fn hand_built_commands_are_range_checked() {
        assert!(bytes(GpglCommand::Speed(0)).is_err());
        assert!(bytes(GpglCommand::Speed(11)).is_err());
        assert!(bytes(GpglCommand::Force(0)).is_err());
        assert!(bytes(GpglCommand::Force(34)).is_err());
        assert!(bytes(GpglCommand::BladeOffset(101)).is_err());
        assert_eq!(bytes(GpglCommand::BladeOffset(100)).unwrap(), b"FC100\x03");
        assert!(bytes(GpglCommand::Move(DevPoint { y: -1, x: 0 })).is_err());
        assert!(bytes(GpglCommand::Draw(vec![DevPoint { y: 0, x: -5 }])).is_err());
        assert_eq!(bytes(GpglCommand::Draw(vec![])), Err(EmitError::EmptyDraw));
    }

    #[test]
    fn fixed_commands_have_exact_bytes() {
        assert_eq!(bytes(GpglCommand::Init).unwrap(), b"\x1b\x04");
        assert_eq!(bytes(GpglCommand::StatusQuery).unwrap(), b"\x1b\x05");
        assert_eq!(bytes(GpglCommand::FirmwareQuery).unwrap(), b"FG\x03");
        assert_eq!(
            bytes(GpglCommand::Tb50(Tb50Mode::Landscape)).unwrap(),
            b"TB50,1\x03"
        );
        assert_eq!(
            bytes(GpglCommand::WorkAreaUpperLeft(DevPoint { y: 0, x: 0 })).unwrap(),
            b"\\0,0\x03"
        );
        assert_eq!(bytes(GpglCommand::SetOrigin).unwrap(), b"SO0\x03");
    }
}
