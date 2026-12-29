//! Line types: dashes, gaps and dots, repeated along a line.

use std::fmt::Write;

use super::shapes::UNITS_PER_MM;

/// The most lengths a line type may have. A pattern FlatCraft can cut has
/// far fewer.
const MAX_LENGTHS: usize = 64;

/// A dot, 0.101 mm: just over the shortest dash FlatCraft cuts.
const DOT: f64 = 0.101 * UNITS_PER_MM;

/// The pattern of a line type in units of the drawing.
#[derive(Debug, Clone, PartialEq)]
pub(super) enum LineType {
    /// A whole line.
    Whole,
    /// Dash, gap, dash, gap, ... (a dot is 0 long), and where along these
    /// the line starts.
    Dashes { lengths: Vec<f64>, start: f64 },
    /// One that is damaged or not in the file. The line is whole, but the
    /// SVG gets a pattern that the SVG import counts as one it cannot cut,
    /// so the report names it.
    Unusable,
}

impl LineType {
    /// From the lengths in the table: above zero is a dash, below zero a
    /// gap, zero a dot.
    pub fn new(table: &[f64]) -> Self {
        // Dashes that touch are one, and so are gaps.
        let mut lengths: Vec<(bool, f64)> = Vec::new();
        for n in table {
            let gap = *n < 0.0;
            match lengths.last_mut() {
                Some(last) if last.0 == gap => last.1 += n.abs(),
                _ => lengths.push((gap, n.abs())),
            }
        }
        let gaps = lengths.iter().filter(|l| l.0).count();
        if gaps == 0 {
            return LineType::Whole;
        }
        if table.len() > MAX_LENGTHS || gaps == lengths.len() {
            return LineType::Unusable;
        }
        let total: f64 = lengths.iter().map(|l| l.1).sum();
        // An SVG starts with a dash and ends with a gap. The pattern goes
        // round, so what is at the wrong end moves to the other one.
        let mut start = 0.0;
        if lengths[0].0 {
            let gap = lengths.remove(0);
            start = total - gap.1;
            match lengths.last_mut() {
                Some(last) if last.0 => last.1 += gap.1,
                _ => lengths.push(gap),
            }
        } else if let Some((_, dash)) = lengths.pop_if(|last| !last.0) {
            start = dash;
            lengths[0].1 += dash;
        }
        LineType::Dashes {
            lengths: lengths.into_iter().map(|l| l.1).collect(),
            start,
        }
    }

    /// The attributes for a path, with units of the SVG for one of the
    /// pattern; empty for a whole line.
    pub fn attributes(&self, scale: f64) -> String {
        // Nothing is written as 0, which would mean a whole line when all
        // of them are.
        let size = |v: f64| (v * scale).clamp(0.001, 1e9);
        let (lengths, start) = match self {
            LineType::Whole => return String::new(),
            LineType::Unusable => return "stroke-dasharray=\"0 1\" ".into(),
            LineType::Dashes { lengths, start } => (lengths, *start),
        };
        let mut out = String::from("stroke-dasharray=\"");
        let mut dot = 0.0;
        for (i, length) in lengths.iter().enumerate() {
            let mut now = size(*length);
            if i % 2 == 0 {
                dot = if *length == 0.0 { DOT } else { 0.0 };
                now += dot;
            } else if now > 2.0 * dot {
                // The dot takes its length from the gap after it.
                now -= dot;
            }
            let space = if i == 0 { "" } else { " " };
            let _ = write!(out, "{space}{now:.3}");
        }
        out.push_str("\" ");
        if start > 0.0 {
            let _ = write!(out, "stroke-dashoffset=\"{:.3}\" ", size(start));
        }
        out
    }
}
