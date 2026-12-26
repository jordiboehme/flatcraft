//! The closed set of HPGL commands FlatCraft writes (hpgl.md section 3).
//!
//! There is no raw or string variant and no variant for a token of hpgl.md
//! section 4 (`FS`, `FC`, `ZO`, `TO`, `PR`, `ESC`, `@`), so no code path can
//! build them. Relative moves do not exist here either. The combined moves
//! `PU<x>,<y>` and `PD<x>,<y>` belong to the Jinka page form only; in the
//! other forms the one combined form is the job end, `PU0,0;` or on a roll the end behind the last
//! cut.

use crate::profile::HpglVariant;

/// A point in HPGL units (40 per mm), written `X,Y`, x first (hpgl.md
/// section 2). The emitter only builds points in `0..=` the media size.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HpPoint {
    pub x: i32,
    pub y: i32,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum HpglCommand {
    /// `IN;`
    Init,
    /// `SP<n>;`: `SP1;` selects the knife, `SP0;` puts the tool away.
    SelectPen(u8),
    /// `VS<v>;`, in the cutter's own unit.
    Speed(u16),
    /// `PU;`: tool up, no move.
    PenUp,
    /// `PD;`: tool down, no move.
    PenDown,
    /// `PA<x>,<y>[,<x>,<y>...];`: move to the absolute points in order.
    PlotAbsolute(Vec<HpPoint>),
    /// `PU0,0;`: lift and go back to 0,0, the job end.
    EndAtOrigin,
    /// `PU0,<feed>;`, or `PU<feed>,0;` with swapped axes: lift and stop behind the last cut, the
    /// job end on a roll (hpgl.md section 5).
    EndBehindLastCut(HpPoint),
    /// `PU<x>,<y>;`: lift and move to one point. Jinka page form only.
    PenUpTo(HpPoint),
    /// `PD<x>,<y>;`: lower the tool and cut to one point. Jinka page form only.
    PenDownTo(HpPoint),
    /// `PG;` and one CR LF: end the page, the Jinka runs the job.
    Page,
}

impl HpglCommand {
    /// The exact bytes of this command: the command, its `;`, and in the
    /// one command per line forms the line end after it (hpgl.md section 5).
    /// `PG;` always carries its CR LF.
    pub fn to_bytes(&self, variant: HpglVariant) -> Vec<u8> {
        let mut out = match self {
            HpglCommand::Init => "IN".to_string(),
            HpglCommand::SelectPen(n) => format!("SP{n}"),
            HpglCommand::Speed(v) => format!("VS{v}"),
            HpglCommand::PenUp => "PU".to_string(),
            HpglCommand::PenDown => "PD".to_string(),
            HpglCommand::PlotAbsolute(points) => {
                let list: Vec<String> = points.iter().map(|p| format!("{},{}", p.x, p.y)).collect();
                format!("PA{}", list.join(","))
            }
            HpglCommand::EndAtOrigin => "PU0,0".to_string(),
            HpglCommand::EndBehindLastCut(p) | HpglCommand::PenUpTo(p) => {
                format!("PU{},{}", p.x, p.y)
            }
            HpglCommand::PenDownTo(p) => format!("PD{},{}", p.x, p.y),
            HpglCommand::Page => return b"PG;\r\n".to_vec(),
        }
        .into_bytes();
        out.push(b';');
        out.extend_from_slice(super::line_end(variant));
        out
    }

    /// A short meaning for the job listing.
    pub fn describe(&self) -> String {
        match self {
            HpglCommand::Init => "Initialize".into(),
            HpglCommand::SelectPen(1) => "Select pen 1 (the knife)".into(),
            HpglCommand::SelectPen(0) => "Put the pen away".into(),
            HpglCommand::SelectPen(n) => format!("Select pen {n}"),
            HpglCommand::Speed(v) => format!("Speed {v} (in your cutter's own unit)"),
            HpglCommand::PenUp => "Lift the tool".into(),
            HpglCommand::PenDown => "Lower the tool".into(),
            HpglCommand::PlotAbsolute(_) => "Move to the points".into(),
            HpglCommand::EndAtOrigin => "Lift and go back to 0,0".into(),
            HpglCommand::EndBehindLastCut(_) => "Lift and stop behind the last cut".into(),
            HpglCommand::PenUpTo(_) => "Lift and move".into(),
            HpglCommand::PenDownTo(_) => "Cut to".into(),
            HpglCommand::Page => "End the page (Jinka)".into(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn text(c: HpglCommand, v: HpglVariant) -> String {
        String::from_utf8(c.to_bytes(v)).unwrap()
    }

    #[test]
    fn commands_have_exact_bytes() {
        let p = HpglVariant::Plain;
        assert_eq!(text(HpglCommand::Init, p), "IN;");
        assert_eq!(text(HpglCommand::SelectPen(1), p), "SP1;");
        assert_eq!(text(HpglCommand::SelectPen(0), p), "SP0;");
        assert_eq!(text(HpglCommand::Speed(20), p), "VS20;");
        assert_eq!(text(HpglCommand::PenUp, p), "PU;");
        assert_eq!(text(HpglCommand::PenDown, p), "PD;");
        assert_eq!(text(HpglCommand::EndAtOrigin, p), "PU0,0;");
        let pa = HpglCommand::PlotAbsolute(vec![HpPoint { x: 1, y: 2 }, HpPoint { x: 30, y: 0 }]);
        assert_eq!(text(pa.clone(), p), "PA1,2,30,0;");
        assert_eq!(text(pa, HpglVariant::LinePerCommand), "PA1,2,30,0;\n");
        assert_eq!(
            text(HpglCommand::Init, HpglVariant::PenSelect),
            "IN;",
            "only the line forms add a line end"
        );
        assert_eq!(
            text(HpglCommand::PenUp, HpglVariant::LinePerCommandPadded),
            "PU;\n"
        );
        assert_eq!(
            text(HpglCommand::PenUp, HpglVariant::LinePerCommandCrLf),
            "PU;\r\n"
        );
        let j = HpglVariant::JinkaPage;
        let at = HpPoint { x: 700, y: 1300 };
        assert_eq!(text(HpglCommand::PenUpTo(at), j), "PU700,1300;");
        assert_eq!(text(HpglCommand::PenDownTo(at), j), "PD700,1300;");
        assert_eq!(text(HpglCommand::EndAtOrigin, j), "PU0,0;");
        assert_eq!(text(HpglCommand::Page, j), "PG;\r\n");
        let end = HpglCommand::EndBehindLastCut(HpPoint { x: 0, y: 1900 });
        assert_eq!(text(end.clone(), p), "PU0,1900;");
        assert_eq!(text(end, HpglVariant::LinePerCommandCrLf), "PU0,1900;\r\n");
    }

    #[test]
    fn describe_names_each_command() {
        assert_eq!(HpglCommand::Init.describe(), "Initialize");
        assert_eq!(
            HpglCommand::SelectPen(1).describe(),
            "Select pen 1 (the knife)"
        );
        assert_eq!(HpglCommand::SelectPen(0).describe(), "Put the pen away");
        assert_eq!(
            HpglCommand::Speed(20).describe(),
            "Speed 20 (in your cutter's own unit)"
        );
        assert_eq!(HpglCommand::PenUp.describe(), "Lift the tool");
        assert_eq!(HpglCommand::PenDown.describe(), "Lower the tool");
        assert_eq!(
            HpglCommand::PlotAbsolute(vec![]).describe(),
            "Move to the points"
        );
        assert_eq!(
            HpglCommand::EndAtOrigin.describe(),
            "Lift and go back to 0,0"
        );
        let at = HpPoint { x: 1, y: 2 };
        assert_eq!(HpglCommand::PenUpTo(at).describe(), "Lift and move");
        assert_eq!(HpglCommand::PenDownTo(at).describe(), "Cut to");
        assert_eq!(HpglCommand::Page.describe(), "End the page (Jinka)");
    }
}
