//! Joins the lines of a drawing that meet at their ends. A DXF often has an
//! outline as single lines and arcs. A job joins ends only within one path,
//! so the parts of an outline have to be one.

use std::collections::{BTreeSet, HashMap};

use kurbo::{BezPath, PathEl, Point, Rect};

use crate::svg::{FileDash, SvgImport};
use flatcraft_core::geometry::CutPath;

/// Ends this close meet, in mm. It is the join tolerance of a job.
const MEET_MM: f64 = 0.01;

/// Ends this close are the same point, in mm.
const EXACT_MM: f64 = 0.001;

/// The most ends looked at in one square of the grid. Only drawings with
/// more ends than this almost in one place have more.
const LOOKED_AT: usize = 8;

/// Makes one path of open paths that look the same and meet at their ends.
/// Where more than two meet, the first one in the file goes on. A joined
/// path takes the place and the direction of its first part.
pub fn join_ends(mut import: SvgImport) -> SvgImport {
    let mut ends = Ends::default();
    for (i, path) in import.paths.iter().enumerate() {
        if let Some(both) = open_ends(&path.path) {
            ends.both.insert(i, both);
            for p in both {
                ends.at.entry(square(p)).or_default().insert(i);
            }
        }
    }
    let looks = import.paths.iter().zip(&import.dashes);
    let looks: Vec<Look> = looks.map(|(p, d)| Look::of(p, d)).collect();
    let mut gone = vec![false; import.paths.len()];
    for first in 0..import.paths.len() {
        let Some([mut start, mut end]) = ends.take(first) else {
            continue;
        };
        let mut all = import.paths[first].path.control_box();
        let mut path = std::mem::take(&mut import.paths[first].path);
        // On from its end, then the same from its start.
        for _ in 0..2 {
            while !is_ring(start, end, all)
                && let Some((next, turned)) = ends.next(end, |i| looks[i] == looks[first])
                && let Some([a, b]) = ends.take(next)
            {
                gone[next] = true;
                end = if turned { a } else { b };
                let more = std::mem::take(&mut import.paths[next].path);
                let more = if turned {
                    more.reverse_subpaths()
                } else {
                    more
                };
                all = all.union(more.control_box());
                // The point they share is kept once, from the first.
                path.extend(more.elements().iter().skip(1).copied());
            }
            path = path.reverse_subpaths();
            std::mem::swap(&mut start, &mut end);
        }
        import.paths[first].path = path;
    }
    let mut keep = gone.iter().map(|gone| !gone);
    import.paths.retain(|_| keep.next().unwrap_or(true));
    let mut keep = gone.iter().map(|gone| !gone);
    import.dashes.retain(|_| keep.next().unwrap_or(true));
    import
}

/// What has to be the same for two paths to become one.
#[derive(PartialEq)]
struct Look {
    colour: Option<[u8; 3]>,
    paint: flatcraft_core::geometry::Paint,
    label: Option<String>,
    dash: Option<FileDash>,
}

impl Look {
    fn of(path: &CutPath, dash: &Option<FileDash>) -> Self {
        Look {
            colour: path.color,
            paint: path.paint,
            label: path.label.clone(),
            dash: dash.clone(),
        }
    }
}

/// The free ends of paths, found by where they are.
#[derive(Default)]
struct Ends {
    both: HashMap<usize, [Point; 2]>,
    at: HashMap<[i64; 2], BTreeSet<usize>>,
}

/// The square of a grid `p` is in.
fn square(p: Point) -> [i64; 2] {
    [p.x, p.y].map(|v| (v / MEET_MM).floor() as i64)
}

impl Ends {
    /// Takes the ends of path `i` away.
    fn take(&mut self, i: usize) -> Option<[Point; 2]> {
        let both = self.both.remove(&i)?;
        for p in both {
            if let Some(here) = self.at.get_mut(&square(p)) {
                here.remove(&i);
            }
        }
        Some(both)
    }

    /// The path that fits and has an end at `p`, and whether it has to be
    /// turned round to go on from there. An end closer by more than
    /// [`EXACT_MM`] counts before the order in the file, so none of many
    /// very short lines is skipped.
    fn next(&self, p: Point, fits: impl Fn(usize) -> bool) -> Option<(usize, bool)> {
        let [x, y] = square(p);
        let squares = (-1..=1).flat_map(|dx| (-1..=1).map(move |dy| [x + dx, y + dy]));
        squares
            .filter_map(|s| self.at.get(&s))
            .flat_map(|here| here.iter().take(LOOKED_AT))
            .filter(|i| fits(**i))
            .filter_map(|i| {
                let [start, end] = self.both.get(i)?.map(|e| e.distance(p));
                let near = start.min(end);
                let off = (near / EXACT_MM).round() as i64;
                (near <= MEET_MM).then_some((off, *i, end < start))
            })
            .min()
            .map(|(_, i, turned)| (i, turned))
    }
}

/// The start and the end of a path that is one open line. `None` for one
/// that is closed, also when only its ends meet.
fn open_ends(path: &BezPath) -> Option<[Point; 2]> {
    let elements = path.elements();
    let (Some(PathEl::MoveTo(start)), Some(end)) = (
        elements.first(),
        elements.last().and_then(PathEl::end_point),
    ) else {
        return None;
    };
    // All other parts of a drawing are one line each.
    let one = |el: &PathEl| !matches!(el, PathEl::MoveTo(_) | PathEl::ClosePath);
    if !elements[1..].iter().all(one) {
        return None;
    }
    (!is_ring(*start, end, path.control_box())).then_some([*start, end])
}

/// Whether the ends of a line that reaches over `all` meet. Those of a very
/// short line are close too, but it is no ring.
fn is_ring(start: Point, end: Point, all: Rect) -> bool {
    start.distance(end) <= MEET_MM && all.width().max(all.height()) > 2.0 * MEET_MM
}

#[cfg(test)]
mod tests {
    use super::*;

    /// The paths after joining, each as its points, for lines given as
    /// their points and a colour.
    fn joined(lines: &[(&[(f64, f64)], u8)]) -> Vec<Vec<(f64, f64)>> {
        let paths = lines.iter().map(|(points, red)| CutPath {
            path: points
                .iter()
                .enumerate()
                .map(|(i, p)| match i {
                    0 => PathEl::MoveTo((*p).into()),
                    _ => PathEl::LineTo((*p).into()),
                })
                .collect(),
            color: Some([*red, 0, 0]),
            label: None,
            paint: Default::default(),
        });
        let import = join_ends(SvgImport {
            paths: paths.collect(),
            dashes: vec![None; lines.len()],
            warnings: Vec::new(),
            page_frame_mm: Rect::ZERO,
        });
        assert_eq!(import.paths.len(), import.dashes.len());
        let points = |p: &CutPath| {
            let ends = p.path.elements().iter().filter_map(PathEl::end_point);
            ends.map(|p| (p.x, p.y)).collect()
        };
        import.paths.iter().map(points).collect()
    }

    #[test]
    fn parts_in_any_order_and_direction_become_one() {
        let (a, b, c, d) = ((0.0, 0.0), (9.0, 0.0), (9.0, 9.0), (0.0, 9.0));
        // A ring, and a line that goes on at both ends of the first part.
        let ring = joined(&[(&[a, b], 0), (&[d, c], 0), (&[a, d], 0), (&[c, b], 0)]);
        assert_eq!(ring, [[a, b, c, d, a]]);
        let line = joined(&[(&[b, c], 0), (&[b, a], 0), (&[d, c], 0)]);
        assert_eq!(line, [[a, b, c, d]]);
        // Up to 0.01 mm apart, also over a line of the grid.
        let near = joined(&[(&[a, b], 0), (&[(9.004, -0.004), c], 0)]);
        assert_eq!(near, [[a, b, c]]);
        let apart = joined(&[(&[a, b], 0), (&[(9.011, 0.0), c], 0)]);
        assert_eq!(apart.len(), 2);
    }

    #[test]
    fn other_colours_and_closed_lines_stay_alone() {
        let (a, b, c) = ((0.0, 0.0), (9.0, 0.0), (9.0, 9.0));
        assert_eq!(joined(&[(&[a, b], 0), (&[b, c], 1)]).len(), 2);
        let ring = [a, b, c, a];
        let lines = joined(&[(&ring, 0), (&[a, (-5.0, 0.0)], 0), (&ring, 0)]);
        assert_eq!(lines.len(), 3);
        // The first one goes on, and a finished ring takes nothing more.
        let tee = joined(&[
            (&[a, b], 0),
            (&[b, c], 0),
            (&[c, a], 0),
            (&[a, (-5.0, 0.0)], 0),
        ]);
        assert_eq!(tee, [vec![a, b, c, a], vec![a, (-5.0, 0.0)]]);
    }

    /// Lines shorter than the tolerance are not taken for rings.
    #[test]
    fn a_curve_of_very_short_lines_becomes_one() {
        let at = |i: i32| (f64::from(i) * 0.004, 0.0);
        let lines: Vec<[(f64, f64); 2]> = (0..100).map(|i| [at(i), at(i + 1)]).collect();
        let lines: Vec<(&[(f64, f64)], u8)> = lines.iter().map(|l| (&l[..], 0)).collect();
        assert_eq!(joined(&lines).len(), 1);
        // Also when the file has them in another order.
        let mixed: Vec<_> = (0..100).map(|i| lines[i * 37 % 100]).collect();
        assert_eq!(joined(&mixed).len(), 1);
    }
}
