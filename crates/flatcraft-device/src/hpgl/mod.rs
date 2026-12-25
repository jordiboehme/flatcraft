//! HPGL file commands, emitter and safety check. Clean-room: written only from `docs/protocol/hpgl.md`.

pub mod command;
pub mod emit;
pub mod safety;

pub use command::{HpPoint, HpglCommand};
pub use emit::{emit_job, emit_job_ending};
pub use safety::{check_safe, split_commands};

use crate::profile::HpglVariant;

/// The most points a `PA` holds in the plain and pen select forms (hpgl.md section 5).
pub const MAX_PA_POINTS: usize = 16;
/// The one padding byte at the end of every job (hpgl.md section 5, "Padding").
pub const PADDING: u8 = b' ';
/// The most digits of one number (hpgl.md section 8).
pub const MAX_DIGITS: usize = 7;
/// The trailer of the padded form: `@ @` and 101 spaces, the last 104 bytes
/// of the job (hpgl.md section 5, "Padding").
pub const VEVOR_PADDING: &[u8] = &{
    let mut b = [b' '; 104];
    b[0] = b'@';
    b[2] = b'@';
    b
};

/// What follows every `;` in `variant` (hpgl.md section 8, "line end"): LF in
/// the LF line forms, CR LF in the CR LF form, nothing in the others.
pub(crate) fn line_end(variant: HpglVariant) -> &'static [u8] {
    match variant {
        HpglVariant::LinePerCommand | HpglVariant::LinePerCommandPadded => b"\n",
        HpglVariant::LinePerCommandCrLf => b"\r\n",
        HpglVariant::Plain | HpglVariant::PenSelect | HpglVariant::JinkaPage => b"",
    }
}

/// What comes after the last command of `variant` (hpgl.md section 8,
/// "trailer"): one space, the Vevor padding, or CR LF after `PG;`.
pub(crate) fn trailer(variant: HpglVariant) -> &'static [u8] {
    match variant {
        HpglVariant::Plain
        | HpglVariant::PenSelect
        | HpglVariant::LinePerCommand
        | HpglVariant::LinePerCommandCrLf => &[PADDING],
        HpglVariant::LinePerCommandPadded => VEVOR_PADDING,
        HpglVariant::JinkaPage => b"\r\n",
    }
}

/// The most points one `PA` of a path's cut holds in `variant` (hpgl.md
/// section 5): 16 in the plain and pen select forms, one in the line forms.
/// The Jinka form has no `PA`; its `PU` and `PD` hold one point each.
pub(crate) fn points_per_command(variant: HpglVariant) -> usize {
    match variant {
        HpglVariant::Plain | HpglVariant::PenSelect => MAX_PA_POINTS,
        HpglVariant::LinePerCommand
        | HpglVariant::LinePerCommandCrLf
        | HpglVariant::LinePerCommandPadded
        | HpglVariant::JinkaPage => 1,
    }
}
