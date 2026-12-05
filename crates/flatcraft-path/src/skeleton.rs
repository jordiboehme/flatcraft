//! The skeleton (medial axis) of a thin shape: the lines that run along
//! its middle, one open polyline per branch between junctions and ends.
//!
//! The shape is a set of closed rings (outer edges and holes, read with
//! the even-odd rule) in millimetres. It must be thin: no point of it
//! farther than `max_half_width` from its edge, so the skeleton is built
//! only for hairlines, necks and strokes, never for a wide area. A later
//! user draws text as a centre line for pens from it, so it knows nothing
//! of cut geometry.
//!
//! How it works (a distance-ordered thinning on a fine grid):
//! 1. The shape is drawn onto a sparse grid of square pixels, a sixth of
//!    its mean width wide (`2 x area / perimeter`; `pixels_per_width`
//!    sets the share): the pixels whose
//!    centre is inside, and every pixel an edge runs through, so a part
//!    thinner than a pixel still gives a connected chain of pixels.
//! 2. Each pixel knows its exact distance to the edge. The pixels are
//!    taken away from the edge inwards, nearest first, as long as taking
//!    one away changes nothing in the topology (a "simple" pixel: one
//!    piece of shape and one piece of background around it) and it is not
//!    the end of a line. What is left is a chain one pixel thin along the
//!    middle, with the same pieces and holes as the shape.
//! 3. The chain becomes a graph: pixels where three or more chains meet
//!    are junctions (a cluster of them is one junction), pixels with one
//!    neighbour are ends. Every branch between them is one polyline; a
//!    loop without junction (a thin ring) is one closed polyline.
//! 4. Spurs are pruned, round after round: every branch from a junction
//!    to a free end shorter than `prune_mm` (the corners of a blunt end,
//!    pixel noise along an edge) is taken away in the same round, except
//!    that a junction never loses all its branches (the longest of them
//!    stays). For a pen line a spur also goes when the shape reaches only
//!    a little past the junction's disc along it (a chain that wanders
//!    into a corner is long, but reaches no farther), and a short stroke
//!    stays however short: two arms that run on straight from each other
//!    across a junction (a crossbar), or an arm that leaves a straight run
//!    at right angles (the middle bar of an "E"). Then the two
//!    branches at every junction left with two are joined into one, and
//!    a junction left with one is a free end. The rounds stop when no
//!    spur is left. Before them, a pen line opens the tiny rings that a
//!    pinhole in a sharp inner corner leaves, closed by a hairline.
//! 5. Each pixel point of a branch is moved to the middle between the two
//!    edges across it (a ray each way, at right angles to the branch),
//!    except near a junction, where "across" means nothing. The points are
//!    then thinned out (Douglas-Peucker, half a pixel). A free end of
//!    the pixel chain bends off to a corner of a blunt end. With
//!    `extend_ends` it is cut back by about the width there and runs on
//!    straight to the edge, so the line reaches the tip of an arm or the
//!    mouth where a neck meets a wider part (a knife). Without, the line
//!    stops where a pen as wide as the stroke still stays inside the
//!    shape, half a stroke short of the tip, and the bent bit goes; a
//!    stroke that ends thinner than the rest (the foot of an "l") stops
//!    half its own width short of its tip.
//!    For a pen line (`pen`) every junction then moves onto the straight
//!    run through it, so a stem stays straight where a bar meets it.
//!
//! The work is bounded: at most [`MAX_PIXELS`] pixels, else
//! [`SkeletonError::TooLarge`], checked from an estimate before any grid
//! is filled. The result depends only on the input: two calls give the
//! same skeleton.

use std::collections::{BinaryHeap, HashMap};
use std::hash::{BuildHasherDefault, Hasher};

use kurbo::Point;

use crate::grid::{SegmentGrid, segment_distance};

/// The most pixels a skeleton is built from; a larger shape has none.
pub const MAX_PIXELS: usize = 4_000_000;

/// The smallest pixel, mm: far below any knife's step. A part thinner
/// than this is still one chain (the pixels its edges run through).
const MIN_PIXEL_MM: f64 = 1e-4;

/// Pixels per mean width of the shape, by default.
pub const PIXELS_PER_WIDTH: f64 = 6.0;

/// Why a shape has no skeleton.
#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub enum SkeletonError {
    /// No ring with area: fewer than three points, or all on a line.
    #[error("the shape has no area")]
    Empty,
    /// A point of the shape lies farther than `max_half_width` from its
    /// edge: it is not thin.
    #[error("the shape is wider than the skeleton is built for")]
    TooWide,
    /// The shape needs more than [`MAX_PIXELS`] pixels.
    #[error("the shape is too large for its width")]
    TooLarge,
    /// A coordinate or an option is not a finite number, or an option is
    /// out of range.
    #[error("the shape or the options are not valid numbers")]
    Invalid,
}

/// What the skeleton is built for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct SkeletonOptions {
    /// Half the width of the widest part, mm: a shape with a point
    /// farther than this from its edge has no skeleton.
    pub max_half_width: f64,
    /// A branch from a junction to a free end shorter than this is a spur
    /// and is pruned, mm.
    pub prune_mm: f64,
    /// Run every free end on to the edge of the shape (a knife). When
    /// false, every free end stops half a stroke short of the edge, where
    /// a pen as wide as the stroke just touches it.
    pub extend_ends: bool,
    /// Built for a pen line rather than a knife: each junction moves onto
    /// the straight run through it, the line keeps closer to a junction
    /// before it runs straight to it, and points whose middle lies far off
    /// the pixel are dropped. A pen line also sets `extend_ends` to false;
    /// the two are separate, so a knife may stop its ends short without
    /// these changes.
    pub pen: bool,
    /// Pixels across the shape's mean width (`2 x area / perimeter`). The
    /// line follows the middle to about half a pixel: more pixels follow
    /// a curve closer, at the square of the cost.
    pub pixels_per_width: f64,
}

impl SkeletonOptions {
    /// Spurs shorter than this many `max_half_width` are pruned by
    /// [`SkeletonOptions::new`]: the corners of a blunt end and the pixel
    /// noise along an edge are at most about one half width long, so 3
    /// leaves a margin of 3. The engine's cut along a thin part uses
    /// [`SkeletonOptions::new`] too, with the full width as the half width
    /// (an arm shorter than 3 widths goes with the spurs there).
    pub const PRUNE_HALF_WIDTHS: f64 = 3.0;

    /// Options for a shape at most twice `max_half_width` wide: spurs up
    /// to [`Self::PRUNE_HALF_WIDTHS`] half widths are pruned, and free
    /// ends run on to the edge (a cut reaches the tips; a pen line that
    /// stops half a stroke short sets `extend_ends` to false).
    pub fn new(max_half_width: f64) -> Self {
        Self {
            max_half_width,
            prune_mm: Self::PRUNE_HALF_WIDTHS * max_half_width,
            extend_ends: true,
            pen: false,
            pixels_per_width: PIXELS_PER_WIDTH,
        }
    }
}

/// One end of a [`Branch`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum End {
    /// A free end: the tip of an arm.
    Free,
    /// A junction, by its index in [`Skeleton::junctions`].
    Junction(usize),
    /// The branch is a closed loop; its first and last points are equal.
    Loop,
}

/// One branch of a skeleton: a polyline between two ends, mm.
#[derive(Debug, Clone, PartialEq)]
pub struct Branch {
    /// The polyline from `start` to `end`, mm: at least two points (one
    /// only for the skeleton of a dot). It begins and ends exactly on its
    /// junctions, so branches that meet share that point; a loop repeats
    /// its first point at the end.
    pub points: Vec<[f64; 2]>,
    /// What the first point is.
    pub start: End,
    /// What the last point is.
    pub end: End,
}

impl Branch {
    /// The length of the polyline, mm.
    pub fn length(&self) -> f64 {
        polyline_length(&self.points)
    }
}

/// The skeleton of a thin shape.
#[derive(Debug, Clone, PartialEq, Default)]
pub struct Skeleton {
    /// Every branch once: a branch runs from an end or a junction to the
    /// next end or junction, never through a junction; a thin ring
    /// without junction is one loop. In no particular order, but the same
    /// for the same input. [`Skeleton::joined`] joins them into lines.
    pub branches: Vec<Branch>,
    /// Where three or more branches meet, mm.
    pub junctions: Vec<[f64; 2]>,
}

/// The skeleton of the thin shape `rings` (closed rings, even-odd rule,
/// mm; anything that holds a slice of points, such as `Vec<[f64; 2]>`).
///
/// # Errors
///
/// [`SkeletonError::Invalid`] for a coordinate or option that is not a
/// finite number (or a `max_half_width` that is not positive),
/// [`SkeletonError::Empty`] when no ring has area,
/// [`SkeletonError::TooWide`] when the shape is wider than
/// `options.max_half_width` allows, and [`SkeletonError::TooLarge`] when
/// it needs more than [`MAX_PIXELS`] pixels.
pub fn skeleton<R: AsRef<[[f64; 2]]>>(
    rings: &[R],
    options: &SkeletonOptions,
) -> Result<Skeleton, SkeletonError> {
    let half = options.max_half_width;
    if !(half.is_finite() && half > 0.0)
        || options.prune_mm.is_nan()
        || !(options.pixels_per_width.is_finite() && options.pixels_per_width >= 1.0)
    {
        return Err(SkeletonError::Invalid);
    }
    if rings
        .iter()
        .flat_map(|r| r.as_ref().iter())
        .any(|p| !(p[0].is_finite() && p[1].is_finite()))
    {
        return Err(SkeletonError::Invalid);
    }
    let rings: Vec<&[[f64; 2]]> = rings
        .iter()
        .map(AsRef::as_ref)
        .filter(|r| r.len() >= 3)
        .collect();
    if rings.is_empty() {
        return Err(SkeletonError::Empty);
    }
    let (area, perimeter) = rings.iter().fold((0.0, 0.0), |(a, p), r| {
        (a + signed_area(r), p + ring_length(r))
    });
    let mean_width = 2.0 * area.abs() / perimeter;
    if !(mean_width.is_finite() && mean_width > 0.0) {
        return Err(if area.is_finite() && perimeter.is_finite() {
            SkeletonError::Empty
        } else {
            SkeletonError::TooLarge
        });
    }
    let pixel = (mean_width / options.pixels_per_width)
        .min(half / 3.0)
        .max(MIN_PIXEL_MM);
    // About the pixels inside and along the edge: fail fast instead of
    // filling a huge grid.
    if area.abs() / (pixel * pixel) + 2.0 * perimeter / pixel > MAX_PIXELS as f64 {
        return Err(SkeletonError::TooLarge);
    }
    let mut edge = SegmentGrid::default();
    for (k, r) in rings.iter().enumerate() {
        for i in 0..r.len() {
            let (a, b) = (r[i], r[(i + 1) % r.len()]);
            edge.insert(Point::new(a[0], a[1]), Point::new(b[0], b[1]), k);
        }
    }
    let mut grid = Raster::draw(&rings, pixel)?;
    // The distance of every pixel to the edge; a pixel deeper than half
    // the widest part says the shape is not thin.
    let limit = half + pixel;
    for k in 0..grid.pixels.len() {
        let c = grid.centre(k);
        let d = edge.nearest(Point::new(c[0], c[1]), |_| true, 0.0, limit + pixel);
        if d > limit {
            return Err(SkeletonError::TooWide);
        }
        // A pixel only an edge runs through lies outside (or on the
        // edge): it goes first, so the outer layer thins evenly.
        grid.pixels[k].dist = if k < grid.inside { d } else { 0.0 };
    }
    grid.thin();
    let mut graph = Graph::of(&grid);
    graph.prune(options.prune_mm, &grid, options.pen);
    Ok(graph.finish(&grid, &edge, options))
}

impl Skeleton {
    /// The branches joined into as few polylines as the junctions allow:
    /// at each junction the two branches that run on straightest are one
    /// line, then the next two, and so on. A "Y" or a "T" gives two lines
    /// (the straight run and the third arm), an "X" two lines that cross.
    /// A closed polyline repeats its first point at the end.
    pub fn joined(&self) -> Vec<Vec<[f64; 2]>> {
        // Per junction, the branch ends that meet there: (branch, at its
        // start).
        let mut at: Vec<Vec<(usize, bool)>> = vec![Vec::new(); self.junctions.len()];
        for (b, br) in self.branches.iter().enumerate() {
            if br.points.len() < 2 {
                continue;
            }
            if let End::Junction(j) = br.start {
                at[j].push((b, true));
            }
            if let End::Junction(j) = br.end {
                at[j].push((b, false));
            }
        }
        // The partner of every branch end: (branch, start) -> (branch, start).
        let mut partner: HashMap<(usize, bool), (usize, bool)> = HashMap::new();
        for ends in &at {
            let reach = |&(b, start): &(usize, bool)| -> [f64; 2] {
                let pts = &self.branches[b].points;
                let dir = leaving(pts, start);
                [dir.0, dir.1]
            };
            let mut free: Vec<((usize, bool), [f64; 2])> =
                ends.iter().map(|e| (*e, reach(e))).collect();
            while free.len() >= 2 {
                let mut best = (f64::INFINITY, 0, 1);
                for i in 0..free.len() {
                    for k in i + 1..free.len() {
                        let (u, v) = (free[i].1, free[k].1);
                        let dot = u[0] * v[0] + u[1] * v[1];
                        if dot < best.0 {
                            best = (dot, i, k);
                        }
                    }
                }
                let (_, i, k) = best;
                let (b, a) = (free.remove(k).0, free.remove(i).0);
                partner.insert(a, b);
                partner.insert(b, a);
            }
        }
        let mut used = vec![false; self.branches.len()];
        let mut out = Vec::new();
        // Walk from `(b, start)`: branch b entered at that end.
        let walk = |b0: usize, start0: bool, used: &mut Vec<bool>| -> Vec<[f64; 2]> {
            let mut line: Vec<[f64; 2]> = Vec::new();
            let (mut b, mut start) = (b0, start0);
            loop {
                used[b] = true;
                let mut pts = self.branches[b].points.clone();
                if !start {
                    pts.reverse();
                }
                if line.is_empty() {
                    line = pts;
                } else {
                    line.extend(pts.into_iter().skip(1));
                }
                // Leave through the other end.
                match partner.get(&(b, !start)) {
                    Some(&(n, n_start)) if !used[n] => {
                        b = n;
                        start = n_start;
                    }
                    _ => break,
                }
            }
            line
        };
        // Lines with an end first, then what is left (closed chains).
        for (b, br) in self.branches.iter().enumerate() {
            if used[b] || br.points.len() < 2 || br.start == End::Loop {
                continue;
            }
            for start in [true, false] {
                if !used[b] && !partner.contains_key(&(b, start)) {
                    out.push(walk(b, start, &mut used));
                }
            }
        }
        for (b, br) in self.branches.iter().enumerate() {
            if !used[b] && br.points.len() >= 2 {
                let mut line = walk(b, true, &mut used);
                if br.start != End::Loop && line.first() != line.last() {
                    let first = line[0];
                    line.push(first);
                }
                out.push(line);
            }
        }
        out
    }
}

/// The direction a branch leaves its end (`start` or the last point),
/// a unit vector, from the end to a point a little way along.
fn leaving(pts: &[[f64; 2]], start: bool) -> (f64, f64) {
    let n = pts.len();
    let at = |k: usize| if start { pts[k] } else { pts[n - 1 - k] };
    let o = at(0);
    let total = polyline_length(pts);
    // Far enough to see past the junction's own pixels, never past the
    // middle of a short branch.
    let want = (total / 2.0).min(total.max(1e-12));
    let mut run = 0.0;
    let mut p = at(n - 1);
    for k in 1..n {
        let (a, b) = (at(k - 1), at(k));
        run += (b[0] - a[0]).hypot(b[1] - a[1]);
        if run >= want.min(LEAVE_MM.max(want / 4.0)) {
            p = b;
            break;
        }
    }
    let (dx, dy) = (p[0] - o[0], p[1] - o[1]);
    let len = dx.hypot(dy);
    if len > 0.0 {
        (dx / len, dy / len)
    } else {
        (0.0, 0.0)
    }
}

/// How far along a branch its direction at a junction is read, mm.
const LEAVE_MM: f64 = 1.0;

fn polyline_length(pts: &[[f64; 2]]) -> f64 {
    pts.windows(2)
        .map(|w| (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]))
        .sum()
}

fn signed_area(r: &[[f64; 2]]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|k| {
            let (a, b) = (r[k], r[(k + 1) % n]);
            a[0] * b[1] - b[0] * a[1]
        })
        .sum::<f64>()
        / 2.0
}

fn ring_length(r: &[[f64; 2]]) -> f64 {
    let n = r.len();
    (0..n)
        .map(|k| {
            let (a, b) = (r[k], r[(k + 1) % n]);
            (b[0] - a[0]).hypot(b[1] - a[1])
        })
        .sum()
}

// ------------------------------------------------------------------ raster

/// A cheap hash for pixel keys (two i32 packed into one u64).
#[derive(Default)]
struct KeyHasher(u64);

impl Hasher for KeyHasher {
    fn finish(&self) -> u64 {
        self.0
    }
    fn write(&mut self, bytes: &[u8]) {
        for b in bytes {
            self.0 = (self.0 ^ u64::from(*b)).wrapping_mul(0x100_0000_01b3);
        }
    }
    fn write_u64(&mut self, v: u64) {
        self.0 = (v ^ (v >> 29)).wrapping_mul(0x9e37_79b9_7f4a_7c15);
    }
}

type KeyMap = HashMap<u64, u32, BuildHasherDefault<KeyHasher>>;

fn key(i: i32, j: i32) -> u64 {
    (u64::from(i as u32) << 32) | u64::from(j as u32)
}

#[derive(Debug, Clone, Copy)]
struct Pixel {
    i: i32,
    j: i32,
    dist: f64,
    alive: bool,
}

/// The pixels of the shape on a sparse grid.
struct Raster {
    origin: [f64; 2],
    size: f64,
    pixels: Vec<Pixel>,
    index: KeyMap,
    /// The pixels before this index have their centre inside the shape.
    inside: usize,
}

/// The eight neighbours of a pixel, in turn round it, the four edge
/// neighbours at even places.
const AROUND: [(i32, i32); 8] = [
    (1, 0),
    (1, 1),
    (0, 1),
    (-1, 1),
    (-1, 0),
    (-1, -1),
    (0, -1),
    (1, -1),
];

impl Raster {
    fn draw(rings: &[&[[f64; 2]]], size: f64) -> Result<Raster, SkeletonError> {
        #[cfg(test)]
        tests::RASTERS.with(|n| n.set(n.get() + 1));
        if !(size.is_finite() && size > 0.0) {
            return Err(SkeletonError::Invalid);
        }
        let (mut x0, mut y0, mut x1, mut y1) = (f64::MAX, f64::MAX, f64::MIN, f64::MIN);
        for p in rings.iter().flat_map(|r| r.iter()) {
            x0 = x0.min(p[0]);
            y0 = y0.min(p[1]);
            x1 = x1.max(p[0]);
            y1 = y1.max(p[1]);
        }
        let origin = [x0 - 2.0 * size, y0 - 2.0 * size];
        let cols = ((x1 - origin[0]) / size).ceil() + 2.0;
        let rows = ((y1 - origin[1]) / size).ceil() + 2.0;
        if !(cols < i32::MAX as f64 && rows < MAX_PIXELS as f64) {
            return Err(SkeletonError::TooLarge);
        }
        let rows = rows as usize;
        let mut grid = Raster {
            origin,
            size,
            pixels: Vec::new(),
            index: KeyMap::default(),
            inside: 0,
        };
        // Every row's crossings with the edges, at the pixel centres.
        let mut cross: Vec<Vec<f64>> = vec![Vec::new(); rows];
        for r in rings {
            for k in 0..r.len() {
                let (a, b) = (r[k], r[(k + 1) % r.len()]);
                if a[1] == b[1] {
                    continue;
                }
                let (lo, hi) = if a[1] < b[1] { (a, b) } else { (b, a) };
                let first = ((lo[1] - origin[1]) / size - 0.5).ceil().max(0.0) as usize;
                let mut j = first;
                while j < rows {
                    let y = origin[1] + (j as f64 + 0.5) * size;
                    if y >= hi[1] {
                        break;
                    }
                    let t = (y - lo[1]) / (hi[1] - lo[1]);
                    cross[j].push(lo[0] + (hi[0] - lo[0]) * t);
                    j += 1;
                }
            }
        }
        for (j, xs) in cross.iter_mut().enumerate() {
            xs.sort_by(f64::total_cmp);
            for [x0, x1] in xs.as_chunks::<2>().0 {
                let i0 = ((x0 - origin[0]) / size - 0.5).ceil() as i32;
                let i1 = ((x1 - origin[0]) / size - 0.5).floor() as i32;
                for i in i0..=i1 {
                    grid.add(i, j as i32)?;
                }
            }
        }
        grid.inside = grid.pixels.len();
        // Every pixel an edge runs through, so a part thinner than a
        // pixel stays one chain.
        for r in rings {
            for k in 0..r.len() {
                let (a, b) = (r[k], r[(k + 1) % r.len()]);
                let steps = ((b[0] - a[0]).hypot(b[1] - a[1]) / (size / 2.0)).ceil() as usize;
                for s in 0..=steps {
                    let t = if steps == 0 {
                        0.0
                    } else {
                        s as f64 / steps as f64
                    };
                    let p = [a[0] + (b[0] - a[0]) * t, a[1] + (b[1] - a[1]) * t];
                    let i = ((p[0] - origin[0]) / size).floor() as i32;
                    let j = ((p[1] - origin[1]) / size).floor() as i32;
                    grid.add(i, j)?;
                }
            }
        }
        if grid.pixels.is_empty() {
            return Err(SkeletonError::Empty);
        }
        Ok(grid)
    }

    fn add(&mut self, i: i32, j: i32) -> Result<(), SkeletonError> {
        let n = self.pixels.len();
        self.index.entry(key(i, j)).or_insert_with(|| {
            self.pixels.push(Pixel {
                i,
                j,
                dist: 0.0,
                alive: true,
            });
            n as u32
        });
        if self.pixels.len() > MAX_PIXELS {
            return Err(SkeletonError::TooLarge);
        }
        Ok(())
    }

    fn centre(&self, k: usize) -> [f64; 2] {
        let p = self.pixels[k];
        [
            self.origin[0] + (f64::from(p.i) + 0.5) * self.size,
            self.origin[1] + (f64::from(p.j) + 0.5) * self.size,
        ]
    }

    /// The live pixel at (`i`, `j`).
    fn at(&self, i: i32, j: i32) -> Option<usize> {
        self.index
            .get(&key(i, j))
            .map(|&k| k as usize)
            .filter(|&k| self.pixels[k].alive)
    }

    /// The live neighbours of pixel `k` as a bit mask in [`AROUND`] order.
    fn mask(&self, k: usize) -> u8 {
        let p = self.pixels[k];
        let mut m = 0u8;
        for (bit, (di, dj)) in AROUND.iter().enumerate() {
            if self.at(p.i + di, p.j + dj).is_some() {
                m |= 1 << bit;
            }
        }
        m
    }

    /// Take pixels away from the edge inwards, nearest first, while
    /// that keeps the topology and leaves every line end.
    fn thin(&mut self) {
        let simple = simple_table();
        let mut queued = vec![true; self.pixels.len()];
        let mut heap: BinaryHeap<std::cmp::Reverse<(u64, u32)>> = (0..self.pixels.len())
            .map(|k| std::cmp::Reverse((self.pixels[k].dist.to_bits(), k as u32)))
            .collect();
        while let Some(std::cmp::Reverse((_, k))) = heap.pop() {
            let k = k as usize;
            queued[k] = false;
            if !self.pixels[k].alive {
                continue;
            }
            let m = self.mask(k);
            if m.count_ones() <= 1 || !simple[m as usize] {
                continue;
            }
            self.pixels[k].alive = false;
            let p = self.pixels[k];
            for (di, dj) in AROUND {
                if let Some(n) = self.at(p.i + di, p.j + dj)
                    && !queued[n]
                {
                    queued[n] = true;
                    heap.push(std::cmp::Reverse((self.pixels[n].dist.to_bits(), n as u32)));
                }
            }
        }
    }
}

/// For every neighbour mask: true when the pixel in the middle is simple,
/// so taking it away keeps the topology: its live neighbours are one
/// 8-connected piece and the background round it is one 4-connected
/// piece that touches it.
fn simple_table() -> &'static [bool; 256] {
    static TABLE: std::sync::OnceLock<[bool; 256]> = std::sync::OnceLock::new();
    TABLE.get_or_init(|| {
        let mut t = [false; 256];
        for (m, slot) in t.iter_mut().enumerate() {
            let on = |k: usize| m & (1 << (k % 8)) != 0;
            // Pieces of the shape among the neighbours: consecutive ones
            // touch, and an edge neighbour touches the next edge
            // neighbour across the corner between them.
            let mut parent: [usize; 8] = std::array::from_fn(|k| k);
            fn find(p: &mut [usize; 8], mut a: usize) -> usize {
                while p[a] != a {
                    a = p[a];
                }
                a
            }
            let join = |p: &mut [usize; 8], a: usize, b: usize| {
                let (ra, rb) = (find(p, a), find(p, b));
                p[ra] = rb;
            };
            for k in 0..8 {
                if on(k) && on(k + 1) {
                    join(&mut parent, k, (k + 1) % 8);
                }
                if k % 2 == 0 && on(k) && on(k + 2) {
                    join(&mut parent, k, (k + 2) % 8);
                }
            }
            let shape_pieces = (0..8)
                .filter(|&k| on(k) && find(&mut parent, k) == k)
                .count();
            // Pieces of background among the neighbours, 4-connected
            // (consecutive ones touch), counted only when they hold an
            // edge neighbour.
            let mut parent: [usize; 8] = std::array::from_fn(|k| k);
            for k in 0..8 {
                if !on(k) && !on(k + 1) {
                    join(&mut parent, k, (k + 1) % 8);
                }
            }
            let mut roots: Vec<usize> = (0..8)
                .step_by(2)
                .filter(|&k| !on(k))
                .map(|k| find(&mut parent, k))
                .collect();
            roots.sort_unstable();
            roots.dedup();
            *slot = shape_pieces == 1 && roots.len() == 1;
        }
        t
    })
}

// ------------------------------------------------------------------ graph

/// A node of the pixel graph: a free end or a junction (a cluster of
/// pixels).
#[derive(Debug, Clone)]
struct Node {
    pixels: Vec<usize>,
    junction: bool,
}

/// A branch of the pixel graph: the pixels from node `a` to node `b`
/// (both ends' pixels included). `a == b == usize::MAX` for a loop.
#[derive(Debug, Clone)]
struct PixelBranch {
    pixels: Vec<usize>,
    a: usize,
    b: usize,
    alive: bool,
}

struct Graph {
    nodes: Vec<Node>,
    branches: Vec<PixelBranch>,
    /// Pixel centres, mm.
    at: Vec<[f64; 2]>,
}

const LOOP: usize = usize::MAX;

impl Graph {
    fn of(grid: &Raster) -> Graph {
        let live: Vec<usize> = (0..grid.pixels.len())
            .filter(|&k| grid.pixels[k].alive)
            .collect();
        let at: Vec<[f64; 2]> = (0..grid.pixels.len()).map(|k| grid.centre(k)).collect();
        // Neighbours: the edge neighbours, and a corner neighbour unless
        // an edge neighbour they share links them already.
        let neighbours = |k: usize| -> Vec<usize> {
            let p = grid.pixels[k];
            let mut out = Vec::new();
            for (di, dj) in AROUND {
                let Some(n) = grid.at(p.i + di, p.j + dj) else {
                    continue;
                };
                if di != 0
                    && dj != 0
                    && (grid.at(p.i + di, p.j).is_some() || grid.at(p.i, p.j + dj).is_some())
                {
                    continue;
                }
                out.push(n);
            }
            out
        };
        let adj: HashMap<usize, Vec<usize>> = live.iter().map(|&k| (k, neighbours(k))).collect();
        // Junction clusters and ends.
        let mut node_of: HashMap<usize, usize> = HashMap::new();
        let mut nodes: Vec<Node> = Vec::new();
        for &k in &live {
            if node_of.contains_key(&k) || adj[&k].len() == 2 {
                continue;
            }
            let junction = adj[&k].len() >= 3;
            let id = nodes.len();
            let mut pixels = vec![k];
            node_of.insert(k, id);
            if junction {
                let mut stack = vec![k];
                while let Some(q) = stack.pop() {
                    for &n in &adj[&q] {
                        if adj[&n].len() >= 3 && !node_of.contains_key(&n) {
                            node_of.insert(n, id);
                            pixels.push(n);
                            stack.push(n);
                        }
                    }
                }
            }
            nodes.push(Node { pixels, junction });
        }
        let mut used: std::collections::HashSet<(usize, usize)> = std::collections::HashSet::new();
        let edge = |a: usize, b: usize| (a.min(b), a.max(b));
        let mut branches = Vec::new();
        for (id, node) in nodes.iter().enumerate() {
            for &s in &node.pixels {
                for &n in &adj[&s] {
                    if used.contains(&edge(s, n)) || node_of.get(&n) == Some(&id) {
                        continue;
                    }
                    used.insert(edge(s, n));
                    let mut pixels = vec![s, n];
                    let (mut prev, mut cur) = (s, n);
                    while !node_of.contains_key(&cur) {
                        let Some(&next) = adj[&cur]
                            .iter()
                            .find(|&&m| m != prev && !used.contains(&edge(cur, m)))
                        else {
                            break;
                        };
                        used.insert(edge(cur, next));
                        pixels.push(next);
                        prev = cur;
                        cur = next;
                    }
                    let b = node_of.get(&cur).copied().unwrap_or(id);
                    branches.push(PixelBranch {
                        pixels,
                        a: id,
                        b,
                        alive: true,
                    });
                }
            }
        }
        // Loops without any node: thin rings.
        for &k in &live {
            if node_of.contains_key(&k) || adj[&k].iter().any(|&n| used.contains(&edge(k, n))) {
                continue;
            }
            let mut pixels = vec![k];
            let (mut prev, mut cur) = (usize::MAX, k);
            while let Some(&next) = adj[&cur]
                .iter()
                .find(|&&m| m != prev && !used.contains(&edge(cur, m)))
            {
                used.insert(edge(cur, next));
                pixels.push(next);
                prev = cur;
                cur = next;
                if cur == k {
                    break;
                }
            }
            if pixels.len() >= 3 {
                branches.push(PixelBranch {
                    pixels,
                    a: LOOP,
                    b: LOOP,
                    alive: true,
                });
            }
        }
        // A lone pixel, the skeleton of a dot.
        if branches.is_empty()
            && let Some(id) = (0..nodes.len()).find(|&n| !nodes[n].junction)
        {
            branches.push(PixelBranch {
                pixels: nodes[id].pixels.clone(),
                a: id,
                b: id,
                alive: true,
            });
        }
        Graph {
            nodes,
            branches,
            at,
        }
    }

    fn length(&self, b: &PixelBranch) -> f64 {
        b.pixels
            .windows(2)
            .map(|w| {
                let (p, q) = (self.at[w[0]], self.at[w[1]]);
                (q[0] - p[0]).hypot(q[1] - p[1])
            })
            .sum()
    }

    /// How far the shape reaches along branch `b` past the disc of its
    /// junction `at`: the farthest any pixel's disc reaches, counted along
    /// the branch from the junction, less the junction's own depth.
    fn reach(&self, at: usize, b: &PixelBranch, grid: &Raster) -> f64 {
        let disc = self.nodes[at]
            .pixels
            .iter()
            .map(|&q| grid.pixels[q].dist)
            .fold(0.0, f64::max);
        let mut chain: Vec<usize> = b.pixels.clone();
        if b.b == at {
            chain.reverse();
        }
        let (mut run, mut far) = (0.0, 0.0f64);
        for (k, &q) in chain.iter().enumerate() {
            if k > 0 {
                let (p, r) = (self.at[chain[k - 1]], self.at[q]);
                run += (r[0] - p[0]).hypot(r[1] - p[1]);
            }
            far = far.max(run + grid.pixels[q].dist);
        }
        far - disc
    }

    /// The depth of node `n`: its deepest pixel.
    fn disc(&self, n: usize, grid: &Raster) -> f64 {
        self.nodes[n]
            .pixels
            .iter()
            .map(|&q| grid.pixels[q].dist)
            .fold(0.0, f64::max)
    }

    /// The arms that leave junction `n`: (branch, unit direction, reach).
    /// A branch to another junction shorter than this one's depth is no
    /// arm: the two are one crossing, split by the pixels, and the arms
    /// of the other count as this one's. The direction is read from the
    /// node's middle to the branch half way along, at most twice the
    /// depth out, past the pixels that say little. A branch that leaves
    /// and comes back to the node (a ring through it) is two arms.
    fn arms(&self, n: usize, deg: &[usize], grid: &Raster) -> Vec<(usize, [f64; 2], f64)> {
        let disc = self.disc(n, grid);
        let at = |n: usize| {
            self.branches
                .iter()
                .enumerate()
                .filter(move |(_, b)| b.alive && b.a != LOOP && (b.a == n || b.b == n))
        };
        let ends = |n: usize, k: usize, out: &mut Vec<_>| {
            let b = &self.branches[k];
            if b.a == n {
                out.push(self.arm(n, k, false, grid));
            }
            if b.b == n {
                out.push(self.arm(n, k, true, grid));
            }
        };
        let mut out = Vec::new();
        for (k, b) in at(n) {
            let other = if b.a == n { b.b } else { b.a };
            if other != n && deg[other] >= 3 && self.length(b) < disc {
                for (j, c) in at(other) {
                    if j != k && c.a != n && c.b != n {
                        ends(other, j, &mut out);
                    }
                }
            } else {
                ends(n, k, &mut out);
            }
        }
        out
    }

    /// Whether the free arm `k` of junction `n` is only the pointed tip of
    /// an apex (a pen line only): the stub that runs on from the junction
    /// into the sharp point where two legs meet (the foot of a "V", the
    /// apex of a "4"). The shape narrows to nothing along it, so its end
    /// lies on the edge, where a stroke's end lies half a stroke inside:
    /// the shape reaches past the chain's end by less than [`TIP_CAP`] of
    /// the junction's depth. It is short (at most [`STROKE_DISCS`] depths
    /// past the junction) and points away from two other arms, the legs:
    /// each within 60 degrees of straight back, and no short arm itself
    /// (the beak of a serif terminal, as on Georgia's "G" and "s", is two
    /// short arms). An arm that leaves a ring across it (the tail of a
    /// "Q") is no tip.
    fn is_tip(&self, n: usize, k: usize, deg: &[usize], grid: &Raster) -> bool {
        let b = &self.branches[k];
        let disc = self.disc(n, grid);
        let reach = self.reach(n, b, grid);
        let arms = self.arms(n, deg, grid);
        let Some(&(_, dir, _)) = arms.iter().find(|a| a.0 == k) else {
            return false;
        };
        let legs = arms
            .iter()
            .filter(|a| {
                a.0 != k && dir[0] * a.1[0] + dir[1] * a.1[1] < -LEG && a.2 > STROKE_DISCS * disc
            })
            .count();
        legs >= 2 && reach <= STROKE_DISCS * disc && reach + disc - self.length(b) < TIP_CAP * disc
    }

    /// Whether the free arm `k` of junction `n` is a serif (a pen line
    /// only, which is drawn like a single-line font: serifs go, on
    /// capitals and lowercase alike). A serif is judged against the main
    /// stems (`stem`, see [`Graph::stem`]), not the stroke it ends, which
    /// may be a hairline. It is a short arm, at most [`STROKE_DISCS`] main
    /// stem depths past the junction ([`PAIR_DISCS`] for a slab foot across
    /// the bottom of an upright stem), no deeper than [`SERIF_DEEP`] of the
    /// main stems, at the end of a long stroke.
    ///
    /// The stroke ends there: no arm runs on straight from it (the stem
    /// of a "t" goes on above its bar), no long arm runs on straight from
    /// the serif, and every other arm is short too or turns off by more
    /// than a right angle, by [`CORNER`] (the foot of an "L" and the serif
    /// out at its corner; the bowls of a "3", where its tongue leaves
    /// them, are 84 degrees apart). The stroke is no part of a ring (the
    /// bowl of a "Q", which its tail crosses), unless it is a long main
    /// stem ([`RING_REACH`], [`RING_STEM`]) and the serif points out of
    /// the corner, away from every other arm by [`OUTWARD`] (where the
    /// stem of a "B" or "D" meets its bowl).
    ///
    /// The serif leaves the stroke at an obtuse angle, by more than
    /// [`OBTUSE`] (the flag of a "1" leaves square or folds back along its
    /// stem), or runs on within 60 degrees from another short arm one
    /// depth long at least, the other half of a serif across the stroke's
    /// end (a stub at the corner of a "z" is none).
    ///
    /// A stroke that ends free at its other end too is a stem with a bar
    /// or with slabs: it is longer than [`SERIF_STEM`] depths (the stem of
    /// Arial Black's "T" is not), and the slab is short ([`SLAB`]) or
    /// thinner than the stem near the junction by [`SERIF_THIN`] at least
    /// (the bar of a "T" is nearly as thick as its stem and stays).
    fn is_serif(&self, n: usize, k: usize, deg: &[usize], stem: f64, grid: &Raster) -> bool {
        let b = &self.branches[k];
        let other = if b.a == n { b.b } else { b.a };
        if deg[other] != 1 {
            return false;
        }
        let at = self.disc(n, grid);
        let disc = at.max(stem);
        let arms = self.arms(n, deg, grid);
        let Some(&(_, dir, reach)) = arms.iter().find(|a| a.0 == k) else {
            return false;
        };
        if reach > PAIR_DISCS * disc {
            return false;
        }
        let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
        if arms
            .iter()
            .any(|o| o.0 != k && o.2 > PAIR_DISCS * disc && dot(dir, o.1) < -STRAIGHT)
        {
            return false;
        }
        let thin = self.depth(k, grid);
        // The serif points away from every other arm (out of the corner
        // where the stem of a "B" meets its bowl).
        let outward = arms
            .iter()
            .all(|o| o.0 == k || (-STRAIGHT..-OUTWARD).contains(&dot(dir, o.1)));
        // The other half of a serif that runs on straight across the
        // stroke's end.
        let partner = |l: usize, short: f64| {
            arms.iter().any(|o| {
                o.0 != k && o.0 != l && (disc..=short).contains(&o.2) && dot(dir, o.1) < -ACROSS
            })
        };
        arms.iter().enumerate().any(|(i, l)| {
            let c = &self.branches[l.0];
            let far = if c.a == n { c.b } else { c.a };
            // A slab foot across the bottom of an upright stem may reach
            // further.
            let short = if l.1[1] > STRAIGHT {
                PAIR_DISCS
            } else {
                STROKE_DISCS
            } * disc;
            l.0 != k
                && l.2 > STROKE_DISCS * disc
                && reach <= short
                && (deg[far] != 1 || l.2 > SERIF_STEM * at)
                && thin <= SERIF_DEEP * stem
                && (dot(dir, l.1) < -OBTUSE || partner(l.0, short))
                && (deg[far] != 1
                    || reach <= SLAB * disc
                    || thin <= SERIF_THIN * self.depth_near(n, l.0, grid))
                && arms.iter().enumerate().all(|(j, o)| {
                    j == i
                        || (dot(l.1, o.1) >= -STRAIGHT && (o.2 <= short || dot(l.1, o.1) < -CORNER))
                })
                && c.a != c.b
                && ((outward
                    && l.2 > RING_REACH * disc
                    && self.depth_near(n, l.0, grid) >= RING_STEM * stem)
                    || !self.joined_without(l.0, c.a, c.b, f64::INFINITY))
        })
    }

    /// Whether the free arm `k` of junction `n` is the run-on of a
    /// diagonal past the stem it meets at a sharp angle (a pen line only):
    /// the serif at the top corners of Georgia's "M" and the top left of
    /// its "N". Like the tip of an apex it goes, and the line ends where
    /// the diagonal meets the stem. The arm is short (at most
    /// [`STROKE_DISCS`] main stem depths), runs on straight from a long
    /// stroke, leaves the other long stroke, a stem that ends free (not the
    /// bar of an "A", below which its leg runs on), at an obtuse angle (by
    /// [`OBTUSE`]), the two long strokes meet at less than 80 degrees (by
    /// [`SHARP`]), and it is thinner than the main stems (by
    /// [`SERIF_THIN`]; the diagonal may be a hairline).
    fn is_run_on(&self, n: usize, k: usize, deg: &[usize], stem: f64, grid: &Raster) -> bool {
        let b = &self.branches[k];
        let other = if b.a == n { b.b } else { b.a };
        if deg[other] != 1 || deg[n] != 3 {
            return false;
        }
        let disc = self.disc(n, grid).max(stem);
        let arms = self.arms(n, deg, grid);
        let Some(&(_, dir, reach)) = arms.iter().find(|a| a.0 == k) else {
            return false;
        };
        let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
        let long: Vec<_> = arms
            .iter()
            .filter(|o| o.0 != k && o.2 > STROKE_DISCS * disc)
            .collect();
        reach <= STROKE_DISCS * disc
            && long.len() == 2
            && dot(long[0].1, long[1].1) > SHARP
            && (0..2).any(|i| {
                let (l, m) = (long[i], long[1 - i]);
                let c = &self.branches[m.0];
                let far = if c.a == n { c.b } else { c.a };
                deg[far] == 1
                    && dot(dir, l.1) < -STRAIGHT
                    && dot(dir, m.1) < -OBTUSE
                    && self.depth(k, grid) <= SERIF_THIN * stem
            })
    }

    /// The depth of the main stems: the depth that [`STEM_SHARE`] of the
    /// skeleton's pixels stay within (the hairlines and the tapered ends
    /// are thinner).
    fn stem(&self, grid: &Raster) -> f64 {
        let mut d: Vec<f64> = self
            .branches
            .iter()
            .filter(|b| b.alive)
            .flat_map(|b| b.pixels.iter().map(|&q| grid.pixels[q].dist))
            .collect();
        if d.is_empty() {
            return 0.0;
        }
        d.sort_by(f64::total_cmp);
        d[((d.len() - 1) as f64 * STEM_SHARE) as usize]
    }

    /// The median depth of branch `k`'s pixels near node `n`: between
    /// one and [`STROKE_DISCS`] + 1 of the node's depths along it. A long
    /// stroke may thin out far away (the bowl of a "U").
    fn depth_near(&self, n: usize, k: usize, grid: &Raster) -> f64 {
        let b = &self.branches[k];
        let disc = self.disc(n, grid);
        let mut chain: Vec<usize> = b.pixels.clone();
        if b.b == n && b.a != n {
            chain.reverse();
        }
        let mut run = 0.0;
        let mut d = Vec::new();
        for (i, &q) in chain.iter().enumerate() {
            if i > 0 {
                let (p, r) = (self.at[chain[i - 1]], self.at[q]);
                run += (r[0] - p[0]).hypot(r[1] - p[1]);
            }
            if run > (STROKE_DISCS + 1.0) * disc {
                break;
            }
            if run >= disc {
                d.push(grid.pixels[q].dist);
            }
        }
        if d.is_empty() {
            return self.depth(k, grid);
        }
        d.sort_by(f64::total_cmp);
        d[d.len() / 2]
    }

    /// The median depth of branch `k`'s pixels: half its stroke width.
    fn depth(&self, k: usize, grid: &Raster) -> f64 {
        let mut d: Vec<f64> = self.branches[k]
            .pixels
            .iter()
            .map(|&q| grid.pixels[q].dist)
            .collect();
        d.sort_by(f64::total_cmp);
        d[d.len() / 2]
    }

    /// Branch `k` as an arm of node `n`, read from its last pixel with
    /// `back` (see [`Graph::arms`]).
    fn arm(&self, n: usize, k: usize, back: bool, grid: &Raster) -> (usize, [f64; 2], f64) {
        let b = &self.branches[k];
        let node = &self.nodes[n].pixels;
        let count = node.len() as f64;
        let mid = node.iter().fold([0.0, 0.0], |m, &q| {
            [m[0] + self.at[q][0] / count, m[1] + self.at[q][1] / count]
        });
        let mut chain: Vec<usize> = b.pixels.clone();
        if back {
            chain.reverse();
        }
        let want = (self.length(b) / 2.0).min(2.0 * self.disc(n, grid));
        let mut run = 0.0;
        let mut p = self.at[chain[chain.len() - 1]];
        for w in chain.windows(2) {
            let (a, c) = (self.at[w[0]], self.at[w[1]]);
            run += (c[0] - a[0]).hypot(c[1] - a[1]);
            if run >= want {
                p = c;
                break;
            }
        }
        let (dx, dy) = (p[0] - mid[0], p[1] - mid[1]);
        let len = dx.hypot(dy);
        let dir = if len > 0.0 {
            [dx / len, dy / len]
        } else {
            [0.0, 0.0]
        };
        (k, dir, self.reach(n, b, grid))
    }

    /// Whether spur `k` at junction `n` is a short stroke rather than a
    /// spur (a pen line only; `short` says which branches are spurs by
    /// their length). Two arms that run on straight from each other across
    /// the junction are a bar: both short (the bar of a "T", which a third
    /// arm meets at right angles), or crossed by a straight run (the bar of
    /// a "t" or "f"). Both arms of a crossed bar reach at least
    /// [`BAR_DISCS`] junction depths past it, or they differ much in
    /// length (on Futura's "f" the left one only just shows past the
    /// stem): then one reaches [`BAR_FAR`] depths, the other [`BAR_NEAR`],
    /// and neither is long (a corner spur that runs on from a leg is no
    /// bar). Or both reach out of the stroke they cross by [`BAR_OUT`] of
    /// their own depths and are as deep within [`BAR_EVEN`] (a heavy
    /// letter, where the crossing is deep: Arial Black's "f", "t", "4"). And an arm that leaves
    /// a straight run at right angles and reaches at least
    /// [`SIDE_ARM_DISCS`] times the depth past it is one (the middle bar of
    /// an "E"). So is the end of a bar that runs on past the leg it rests
    /// on, which leaves it square or leaning back (the top of a Hebrew
    /// "dalet"), and a foot square to the end of a stroke with only a stub
    /// beside it, by [`FOOT`] and [`STUB`] (the left foot of a "tav", the
    /// base of an Arabic "tah"); both reach [`SIDE_ARM_DISCS`] depths. A
    /// stem's end beyond a junction, which runs on from the stem alone,
    /// with the next stroke leaving towards it (the top of an "n"), stays a
    /// spur. So does an arm that reaches more than
    /// [`STROKE_DISCS`] depths: it is pruned only by a trim set larger on
    /// purpose (to take long slab serifs away), and that trim has its way.
    fn is_stroke(&self, n: usize, k: usize, short: &[bool], deg: &[usize], grid: &Raster) -> bool {
        let disc = self.disc(n, grid);
        let arms = self.arms(n, deg, grid);
        let Some(&(_, dir, reach)) = arms.iter().find(|a| a.0 == k) else {
            return false;
        };
        if reach > STROKE_DISCS * disc {
            return false;
        }
        let dot = |u: [f64; 2], v: [f64; 2]| u[0] * v[0] + u[1] * v[1];
        let others: Vec<_> = arms.iter().filter(|a| a.0 != k).collect();
        // A straight run across `dir` of two arms, neither the `skip`th.
        let run_across = |skip: usize| {
            (0..others.len()).any(|i| {
                (i + 1..others.len()).any(|j| {
                    let (o, p) = (others[i], others[j]);
                    i != skip
                        && j != skip
                        && dot(o.1, p.1) < -STRAIGHT
                        && dot(dir, o.1).abs() < ACROSS
                        && dot(dir, p.1).abs() < ACROSS
                })
            })
        };
        // The depth of the stroke across `dir` here, and how far an arm
        // reaches out of it, in its own depths.
        let across = others
            .iter()
            .filter(|o| dot(dir, o.1).abs() < ACROSS)
            .map(|o| self.depth(o.0, grid))
            .fold(0.0, f64::max);
        let out = |a: usize, r: f64| (r + disc - across) / self.depth(a, grid);
        // A bar is as thick on both sides; the tip of a leg running on past
        // a vertex (Copperplate's "W") is thinner than the leg.
        let even = |o: usize| {
            let (a, b) = (self.depth(k, grid), self.depth(o, grid));
            a.min(b) >= BAR_EVEN * a.max(b)
        };
        let bar = reach >= BAR_NEAR * disc
            && others.iter().enumerate().any(|(i, o)| {
                let (near, far) = (reach.min(o.2), reach.max(o.2));
                let crossed = dot(dir, o.1) < -STRAIGHT
                    && (near >= BAR_DISCS * disc
                        || (near >= BAR_NEAR * disc
                            && far >= BAR_FAR * disc
                            && o.2 <= STROKE_DISCS * disc)
                        || (out(k, reach) >= BAR_OUT && out(o.0, o.2) >= BAR_OUT && even(o.0)))
                    && run_across(i);
                // The two halves of a "T" bar: their directions, read from
                // the junction's middle, which sits below the bar, may
                // bend down by 20 degrees each (Bebas Neue). A serif on a
                // hairline (Georgia's "y") is thicker than the stroke it
                // sits on; a bar is not.
                let top = short[o.0]
                    && dot(dir, o.1) < -BENT
                    && reach.min(o.2) >= SIDE_ARM_DISCS * disc
                    && others.iter().enumerate().any(|(j, p)| {
                        j != i
                            && dot(dir, p.1) < 0.0
                            && dot(o.1, p.1) < 0.0
                            && self.depth(k, grid).max(self.depth(o.0, grid))
                                <= self.depth(p.0, grid)
                    });
                crossed || top
            });
        let side = reach >= SIDE_ARM_DISCS * disc && run_across(usize::MAX);
        // The end of a bar that runs on past the leg it rests on (the top
        // of a Hebrew "dalet" or "zayin").
        let overhang = reach >= SIDE_ARM_DISCS * disc
            && others
                .iter()
                .any(|o| !short[o.0] && dot(dir, o.1) < -STRAIGHT)
            && others
                .iter()
                .any(|p| !short[p.0] && (-ACROSS..FOOT).contains(&dot(dir, p.1)));
        // A short foot at right angles to the end of a stroke (the left
        // foot of a Hebrew "tav"); only a stub beside it.
        let foot = reach >= SIDE_ARM_DISCS * disc
            && others.iter().all(|o| {
                o.2 < STUB * disc || (o.2 > STROKE_DISCS * disc && dot(dir, o.1).abs() < FOOT)
            })
            && others.iter().filter(|o| o.2 >= STUB * disc).count() == 1;
        bar || side || overhang || foot
    }

    /// Open the tiny rings closed by a hairline (a pen line only). Where
    /// two strokes meet at a sharp inner corner (the flag and the bowl of
    /// Georgia's "5", the tail of American Typewriter's "Q"), the pixels
    /// may leave a hole of a pixel or two, and the skeleton runs round it:
    /// one side along the strokes, the other a thin, short branch between
    /// two junctions. A branch is such a hairline when it is no longer than
    /// [`STROKE_DISCS`] depths of its deeper junction, thinner than
    /// [`HAIRLINE`] of that depth, and the two junctions are also joined
    /// the other way round the hole within twice that length: it goes,
    /// and the corner is one line. (The middle bar of a "B" is thin and
    /// short too, but the way round is a whole bowl.)
    fn open_hairline_rings(&mut self, grid: &Raster) {
        loop {
            let mut gone = false;
            for k in 0..self.branches.len() {
                let b = &self.branches[k];
                if !b.alive || b.a == LOOP || b.a == b.b {
                    continue;
                }
                let (a, z) = (b.a, b.b);
                if !(self.nodes[a].junction && self.nodes[z].junction) {
                    continue;
                }
                let disc = self.disc(a, grid).max(self.disc(z, grid));
                if self.length(b) > STROKE_DISCS * disc
                    || self.depth(k, grid) >= HAIRLINE * disc
                    || !self.joined_without(k, a, z, 2.0 * STROKE_DISCS * disc)
                {
                    continue;
                }
                self.branches[k].alive = false;
                gone = true;
            }
            if !gone {
                break;
            }
        }
    }

    /// Whether nodes `a` and `z` are joined by live branches other than
    /// branch `skip`, along a way no longer than `within`.
    fn joined_without(&self, skip: usize, a: usize, z: usize, within: f64) -> bool {
        let mut best = vec![f64::INFINITY; self.nodes.len()];
        let mut todo = vec![(a, 0.0)];
        best[a] = 0.0;
        while let Some((n, run)) = todo.pop() {
            if n == z {
                return true;
            }
            for (k, b) in self.branches.iter().enumerate() {
                if k == skip || !b.alive || b.a == LOOP {
                    continue;
                }
                let next = if b.a == n {
                    b.b
                } else if b.b == n {
                    b.a
                } else {
                    continue;
                };
                let far = run + self.length(b);
                if far <= within && far < best[next] {
                    best[next] = far;
                    todo.push((next, far));
                }
            }
        }
        false
    }

    /// How many live branch ends meet at each node.
    fn degrees(&self) -> Vec<usize> {
        let mut d = vec![0; self.nodes.len()];
        for b in self.branches.iter().filter(|b| b.alive && b.a != LOOP) {
            d[b.a] += 1;
            d[b.b] += 1;
        }
        d
    }

    /// Take away the spurs shorter than `prune` and join the two branches
    /// at every node left with two, round after round until nothing
    /// changes. All spurs at a junction go in the same round (the two
    /// corners of a blunt end), but never every branch of one: the
    /// longest of them stays.
    ///
    /// With `beyond` (a pen line) a spur also goes when the shape reaches
    /// less than [`REACH_SHARE`] of `prune` past the junction's disc along
    /// it ([`Graph::reach`]). The pixel chain of a short arm may wander off
    /// into a corner of its blunt end, and that bend counts in its length
    /// but not in its reach: so the two serifs of an "I" go alike, where
    /// the one whose chain ran into the corner stayed by its length.
    ///
    /// But with `beyond` a short stroke stays, however short
    /// ([`Graph::is_stroke`]): the two arms of a crossbar, the bar of a
    /// "T", the middle bar of an "E". The pen end trims each.
    fn prune(&mut self, prune: f64, grid: &Raster, beyond: bool) {
        if beyond {
            self.open_hairline_rings(grid);
        }
        let stem = self.stem(grid);
        loop {
            let deg = self.degrees();
            let mut by_node: HashMap<usize, Vec<(f64, usize)>> = HashMap::new();
            let mut short = vec![false; self.branches.len()];
            let mut spur_at = Vec::new();
            for k in 0..self.branches.len() {
                let b = &self.branches[k];
                if !b.alive || b.a == LOOP || b.a == b.b {
                    continue;
                }
                let at = if deg[b.a] == 1 && deg[b.b] >= 3 {
                    b.b
                } else if deg[b.b] == 1 && deg[b.a] >= 3 {
                    b.a
                } else {
                    continue;
                };
                let len = self.length(b);
                if beyond && self.is_serif(at, k, &deg, stem, grid) {
                    by_node.entry(at).or_default().push((len, k));
                } else if len < prune || (beyond && self.reach(at, b, grid) < REACH_SHARE * prune) {
                    short[k] = true;
                    spur_at.push((at, len, k));
                } else if beyond
                    && (self.is_tip(at, k, &deg, grid) || self.is_run_on(at, k, &deg, stem, grid))
                {
                    by_node.entry(at).or_default().push((len, k));
                }
            }
            for (at, len, k) in spur_at {
                if !(beyond && self.is_stroke(at, k, &short, &deg, grid)) {
                    by_node.entry(at).or_default().push((len, k));
                }
            }
            if by_node.is_empty() {
                break;
            }
            for (n, mut spurs) in by_node {
                if spurs.len() >= deg[n] {
                    spurs.sort_by(|x, y| x.0.total_cmp(&y.0));
                    spurs.pop();
                }
                for (_, k) in spurs {
                    self.branches[k].alive = false;
                }
            }
            self.merge();
        }
        self.merge();
    }

    /// Join the two branches at every node with exactly two branch ends;
    /// a node left with one is a free end.
    fn merge(&mut self) {
        loop {
            let deg = self.degrees();
            let Some(n) = (0..self.nodes.len()).find(|&n| deg[n] == 2 && self.nodes[n].junction)
            else {
                break;
            };
            let ends: Vec<usize> = (0..self.branches.len())
                .filter(|&k| {
                    let b = &self.branches[k];
                    b.alive && b.a != LOOP && (b.a == n || b.b == n)
                })
                .collect();
            self.nodes[n].junction = false;
            match ends.as_slice() {
                [k] => {
                    // One branch with both ends here: a loop.
                    let b = &mut self.branches[*k];
                    b.a = LOOP;
                    b.b = LOOP;
                }
                [k1, k2] => {
                    let (b1, b2) = (self.branches[*k1].clone(), self.branches[*k2].clone());
                    let mut p1 = b1.pixels.clone();
                    let mut p2 = b2.pixels.clone();
                    let far1 = if b1.b == n {
                        b1.a
                    } else {
                        p1.reverse();
                        b1.b
                    };
                    let far2 = if b2.a == n {
                        b2.b
                    } else {
                        p2.reverse();
                        b2.a
                    };
                    // p1 ends at node n, p2 starts there: the node's own
                    // pixels between them.
                    let (last, first) = (*p1.last().unwrap_or(&0), p2[0]);
                    if last != first {
                        p1.extend(self.bridge(n, last, first));
                    }
                    p1.extend(p2.into_iter().skip_while(|&q| q == last));
                    self.branches[*k2].alive = false;
                    let b = &mut self.branches[*k1];
                    b.pixels = p1;
                    b.a = far1;
                    b.b = far2;
                    if far1 == far2 && far1 == n {
                        b.a = LOOP;
                        b.b = LOOP;
                    }
                }
                _ => {}
            }
        }
        // A junction left with one branch is the end of that branch.
        let deg = self.degrees();
        for (n, node) in self.nodes.iter_mut().enumerate() {
            if deg[n] <= 1 {
                node.junction = false;
            }
        }
    }

    /// How many pixels to cut off a free end, given the chain from that
    /// end inwards: until the length cut is twice the distance to the
    /// edge where the cut is (the width there) and two pixels more.
    fn end_trim<'a>(&self, mut chain: impl Iterator<Item = &'a usize>, grid: &Raster) -> usize {
        let Some(&first) = chain.next() else {
            return 0;
        };
        let (mut run, mut prev, mut cut) = (0.0, first, 0);
        for &q in chain {
            let (p, r) = (self.at[prev], self.at[q]);
            run += (r[0] - p[0]).hypot(r[1] - p[1]);
            cut += 1;
            if run >= 2.0 * grid.pixels[q].dist + 2.0 * grid.size {
                return cut;
            }
            prev = q;
        }
        0
    }

    /// The pixels of node `n` from `from` to `to` (both excluded): a
    /// junction cluster is a few pixels, so the nearest ones in turn.
    fn bridge(&self, n: usize, from: usize, to: usize) -> Vec<usize> {
        let mut left: Vec<usize> = self.nodes[n]
            .pixels
            .iter()
            .copied()
            .filter(|&q| q != from && q != to)
            .collect();
        let mut out = Vec::new();
        let mut cur = from;
        let goal = self.at[to];
        let d = |a: [f64; 2], b: [f64; 2]| (a[0] - b[0]).hypot(a[1] - b[1]);
        while let Some((i, _)) = left
            .iter()
            .enumerate()
            .filter(|(_, q)| d(self.at[**q], goal) < d(self.at[cur], goal))
            .min_by(|x, y| {
                d(self.at[*x.1], self.at[cur]).total_cmp(&d(self.at[*y.1], self.at[cur]))
            })
        {
            cur = left.swap_remove(i);
            out.push(cur);
        }
        out
    }

    /// The branches as polylines in mm, centred and thinned out.
    fn finish(self, grid: &Raster, edge: &SegmentGrid, options: &SkeletonOptions) -> Skeleton {
        let deg = self.degrees();
        let size = grid.size;
        let pen = options.pen;
        // Junction positions: the mean of their pixels.
        let mut junction_of = vec![None; self.nodes.len()];
        let mut junctions: Vec<[f64; 2]> = Vec::new();
        let mut junction_reach: Vec<f64> = Vec::new();
        for (n, node) in self.nodes.iter().enumerate() {
            if node.junction && deg[n] >= 3 {
                let k = node.pixels.len() as f64;
                let (sx, sy) = node.pixels.iter().fold((0.0, 0.0), |(x, y), &q| {
                    (x + self.at[q][0], y + self.at[q][1])
                });
                junction_of[n] = Some(junctions.len());
                junctions.push([sx / k, sy / k]);
                let deepest = node
                    .pixels
                    .iter()
                    .map(|&q| grid.pixels[q].dist)
                    .fold(0.0, f64::max);
                // Within it the pixels say little. For a knife, twice the
                // junction's disc; a pen line keeps the chain from just
                // outside the disc, so a curve that meets a bar stays a
                // curve.
                junction_reach.push(if pen {
                    deepest + 2.0 * size
                } else {
                    2.0 * deepest + 2.0 * size
                });
            }
        }
        let reach = 2.0 * options.max_half_width + 2.0 * size;
        let mut branches = Vec::new();
        for b in self.branches.iter().filter(|b| b.alive) {
            let (start, end) = if b.a == LOOP {
                (End::Loop, End::Loop)
            } else {
                let end_of = |n: usize| match junction_of[n] {
                    Some(j) => End::Junction(j),
                    None => End::Free,
                };
                (end_of(b.a), end_of(b.b))
            };
            let near_junction = |p: [f64; 2]| {
                junctions
                    .iter()
                    .zip(&junction_reach)
                    .any(|(j, r)| (p[0] - j[0]).hypot(p[1] - j[1]) < *r)
            };
            // A free end of the pixel chain bends off to a corner of a
            // blunt end or wanders at a tip. For a knife it is cut back by
            // about the width there, and runs on straight to the edge
            // below. A pen line keeps it, and stops below where a pen as
            // wide as the stroke (the middle depth of the half of the
            // branch at that end) still stays inside.
            let mut pixels: &[usize] = &b.pixels;
            let (mut half_start, mut half_end) = (0.0, 0.0);
            if !options.extend_ends {
                let n = pixels.len();
                half_start = middle_depth(&pixels[..n.div_ceil(2)], grid);
                half_end = middle_depth(&pixels[n / 2..], grid);
            } else {
                if start == End::Free {
                    pixels = &pixels[self.end_trim(pixels.iter(), grid)..];
                }
                if end == End::Free {
                    let cut = self.end_trim(pixels.iter().rev(), grid);
                    pixels = &pixels[..pixels.len() - cut];
                }
            }
            let pixels = if pixels.len() >= 2 {
                pixels
            } else {
                &b.pixels[..]
            };
            let pts: Vec<[f64; 2]> = pixels.iter().map(|&q| self.at[q]).collect();
            let n = pts.len();
            // The points whose centring failed (their middle lies far off
            // the pixel): a pen line runs past them, as past a junction.
            let mut failed = vec![false; n];
            let mut centred: Vec<[f64; 2]> = (0..n)
                .map(|k| {
                    let p = pts[k];
                    if near_junction(p) || n < 3 {
                        return p;
                    }
                    let w = ((grid.pixels[pixels[k]].dist / size).ceil() as usize).max(2);
                    let (lo, hi) = if start == End::Loop {
                        (
                            pts[(k + n - 1 - w % (n - 1)) % (n - 1)],
                            pts[(k + w) % (n - 1)],
                        )
                    } else {
                        (pts[k.saturating_sub(w)], pts[(k + w).min(n - 1)])
                    };
                    let t = (hi[0] - lo[0], hi[1] - lo[1]);
                    let len = t.0.hypot(t.1);
                    if len == 0.0 {
                        return p;
                    }
                    let normal = (-t.1 / len, t.0 / len);
                    let hit = |s: f64| ray(edge, p, (normal.0 * s, normal.1 * s), reach);
                    match (hit(1.0), hit(-1.0)) {
                        (Some(a), Some(c)) => {
                            let mid = [(a[0] + c[0]) / 2.0, (a[1] + c[1]) / 2.0];
                            // A cut much longer than the stroke is wide
                            // there runs out of the stroke into another
                            // one (where the bar of an "e" turns into the
                            // bowl): its middle says nothing, and a pen
                            // line keeps the pixel point, which lies on
                            // the ridge.
                            let across = (a[0] - c[0]).hypot(a[1] - c[1]);
                            if pen
                                && across > 2.0 * grid.pixels[pixels[k]].dist + ACROSS_SLACK * size
                            {
                                p
                            } else if (mid[0] - p[0]).hypot(mid[1] - p[1]) <= 2.0 * size {
                                mid
                            } else {
                                failed[k] = true;
                                p
                            }
                        }
                        _ => p,
                    }
                })
                .collect();
            // The ends sit exactly on their junctions, so branches meet.
            if let End::Junction(j) = start {
                centred[0] = junctions[j];
            }
            if let End::Junction(j) = end {
                centred[n - 1] = junctions[j];
            }
            if start == End::Loop {
                centred[n - 1] = centred[0];
            }
            // Inside a junction's reach the pixels say little: the line
            // runs straight from the last centred point to the junction.
            let keep: Vec<[f64; 2]> = (0..n)
                .filter(|&k| k == 0 || k == n - 1 || !(near_junction(pts[k]) || (pen && failed[k])))
                .map(|k| centred[k])
                .collect();
            let mut points = simplify(&keep, size / 2.0);
            if points.len() >= 2 {
                if options.extend_ends {
                    if start == End::Free {
                        extend(&mut points, true, edge, reach);
                    }
                    if end == End::Free {
                        extend(&mut points, false, edge, reach);
                    }
                } else {
                    let pull = |free: bool, at_start: bool, half: f64| {
                        if free {
                            pen_end(&points, at_start, half, edge, size)
                        } else {
                            0.0
                        }
                    };
                    let a = pull(start == End::Free, true, half_start);
                    let z = pull(end == End::Free, false, half_end);
                    shorten(&mut points, a, z);
                }
            }
            branches.push(Branch { points, start, end });
        }
        let mut s = Skeleton {
            branches,
            junctions,
        };
        if pen {
            s.straighten_junctions(&junction_reach);
        }
        s
    }
}

impl Skeleton {
    /// Moves each junction onto the straight run through it: the two
    /// branches that leave it most nearly opposite (their directions'
    /// dot product below -0.9). The junction goes to its foot on the line
    /// through the nearest kept point of each, and every branch ending
    /// there follows. The mean of the junction's pixels lies off that run
    /// towards the third arm, which bends a stem into a crossbar. A
    /// junction stays where it is when its foot lies farther than its
    /// `reach` (the pixels around it that say little): where two curves
    /// meet, the line through their kept points is a chord that passes
    /// off the stroke.
    fn straighten_junctions(&mut self, reach: &[f64]) {
        for j in 0..self.junctions.len() {
            let at = self.junctions[j];
            // (branch, at its start, its nearest kept point).
            let mut ends: Vec<(usize, bool, [f64; 2])> = Vec::new();
            for (k, b) in self.branches.iter().enumerate() {
                let n = b.points.len();
                if n < 2 {
                    continue;
                }
                if b.start == End::Junction(j) {
                    ends.push((k, true, b.points[1]));
                }
                if b.end == End::Junction(j) {
                    ends.push((k, false, b.points[n - 2]));
                }
            }
            let dir = |q: [f64; 2]| {
                let (dx, dy) = (q[0] - at[0], q[1] - at[1]);
                let len = dx.hypot(dy);
                (len > 0.0).then(|| [dx / len, dy / len])
            };
            let mut best: Option<(f64, usize, usize)> = None;
            for a in 0..ends.len() {
                for c in a + 1..ends.len() {
                    let (Some(u), Some(v)) = (dir(ends[a].2), dir(ends[c].2)) else {
                        continue;
                    };
                    let d = u[0] * v[0] + u[1] * v[1];
                    if best.is_none_or(|(bd, _, _)| d < bd) {
                        best = Some((d, a, c));
                    }
                }
            }
            let Some((_, a, c)) = best.filter(|(d, _, _)| *d < -0.9) else {
                continue;
            };
            let (p, q) = (ends[a].2, ends[c].2);
            let (dx, dy) = (q[0] - p[0], q[1] - p[1]);
            let len2 = dx * dx + dy * dy;
            if len2 == 0.0 {
                continue;
            }
            let t = ((at[0] - p[0]) * dx + (at[1] - p[1]) * dy) / len2;
            let foot = [p[0] + dx * t, p[1] + dy * t];
            if (foot[0] - at[0]).hypot(foot[1] - at[1]) > reach[j] {
                continue;
            }
            self.junctions[j] = foot;
            for &(k, start, _) in &ends {
                let points = &mut self.branches[k].points;
                let n = points.len();
                if start {
                    points[0] = foot;
                } else {
                    points[n - 1] = foot;
                }
            }
        }
    }
}

/// The first point where the ray from `p` along `dir` (a unit vector,
/// scaled by the sign wanted) meets the edge within `reach`.
fn ray(edge: &SegmentGrid, p: [f64; 2], dir: (f64, f64), reach: f64) -> Option<[f64; 2]> {
    let a = Point::new(p[0], p[1]);
    let b = Point::new(p[0] + dir.0 * reach, p[1] + dir.1 * reach);
    let mut best: Option<(f64, [f64; 2])> = None;
    for id in edge.along(a, b) {
        let (c, d, _) = edge.segment(id);
        if let Some(t) = crossing(a, b, c, d)
            && best.is_none_or(|(bt, _)| t < bt)
        {
            best = Some((t, [a.x + (b.x - a.x) * t, a.y + (b.y - a.y) * t]));
        }
    }
    best.map(|(_, q)| q)
}

/// Where `a`-`b` crosses `c`-`d`, as the share along `a`-`b`.
fn crossing(a: Point, b: Point, c: Point, d: Point) -> Option<f64> {
    let r = b - a;
    let s = d - c;
    let den = r.cross(s);
    if den == 0.0 {
        return None;
    }
    let t = (c - a).cross(s) / den;
    let u = (c - a).cross(r) / den;
    ((0.0..=1.0).contains(&t) && (0.0..=1.0).contains(&u)).then_some(t)
}

/// Run the free end (`start` or the last point) of `points` on along its
/// last direction to the edge.
fn extend(points: &mut Vec<[f64; 2]>, start: bool, edge: &SegmentGrid, reach: f64) {
    let n = points.len();
    let (end, before) = if start {
        (points[0], points[1])
    } else {
        (points[n - 1], points[n - 2])
    };
    let (dx, dy) = (end[0] - before[0], end[1] - before[1]);
    let len = dx.hypot(dy);
    if len == 0.0 {
        return;
    }
    if let Some(q) = ray(edge, end, (dx / len, dy / len), reach) {
        // A hit right at the end point adds nothing.
        if segment_distance(
            Point::new(q[0], q[1]),
            Point::new(end[0], end[1]),
            Point::new(end[0], end[1]),
        ) > 1e-9
        {
            if start {
                points.insert(0, q);
            } else {
                points.push(q);
            }
        }
    }
}

/// The middle (median) distance to the edge of the pixels `run`.
fn middle_depth(run: &[usize], grid: &Raster) -> f64 {
    let mut d: Vec<f64> = run.iter().map(|&q| grid.pixels[q].dist).collect();
    d.sort_by(f64::total_cmp);
    d.get(d.len() / 2).copied().unwrap_or(0.0)
}

/// How far back from its start (or end) the pen line `points` must stop so
/// a pen as wide as the stroke stays inside the shape: the first point,
/// walking back in steps of half a pixel, at least `half` (less a quarter
/// pixel) from every edge. At most half the line.
///
/// A stroke can end thinner than `half` (the middle depth of its half of
/// the branch): the foot of an "l" or the hook of a "J" beside a thicker
/// stem. No point there is `half` deep, so the walk would climb back to
/// the stem and leave the foot out. The end also stops at the first point
/// at least [`PLATEAU_FLOOR`] of `half` deep that is as deep as any point
/// within [`PLATEAU_PIXELS`] further back: there the edges beside the line
/// are nearer than the tip, so it is half the stroke's own width short of
/// it. Along a narrow point the depth keeps growing, and the walk goes on
/// to `half` as before.
fn pen_end(points: &[[f64; 2]], at_start: bool, half: f64, edge: &SegmentGrid, size: f64) -> f64 {
    let total = polyline_length(points);
    let step = size / 2.0;
    let depth = |back: f64| {
        let p = point_at(points, if at_start { back } else { total - back });
        edge.nearest(Point::new(p[0], p[1]), |_| true, 0.0, f64::INFINITY)
    };
    let ahead = (PLATEAU_PIXELS * 2.0).ceil() as usize;
    let mut back = 0.0;
    while back < total / 2.0 {
        let d = depth(back);
        if d >= half - size / 4.0 {
            return back;
        }
        if d >= PLATEAU_FLOOR * half
            && (1..=ahead).all(|k| depth(back + k as f64 * step) <= d + size / 8.0)
        {
            return back;
        }
        back += step;
    }
    total / 2.0
}

/// The share of `prune_mm` a pen line's spur must reach past its
/// junction's disc to stay (see `Graph::prune`). Plex: a serif of the bold
/// "I" reaches 2.2 half strokes, the stem of the "k" below its arms 2.9,
/// the crossbar of the "t" 2.8; the old rule of 3 half strokes of length
/// stays as well.
const REACH_SHARE: f64 = 2.5 / 3.0;

/// Two arms run straight on across a junction when their directions'
/// dot product is below minus this (within about 25 degrees).
const STRAIGHT: f64 = 0.9;

/// How many junction depths both arms of a bar may reach past the
/// junction (see `Graph::is_stroke`): the shortest arm of a "t" or "f" bar
/// reaches 0.72 (Plex SemiBold), the corner spurs of a flat apex, which
/// run on from its legs, 0.65 at most (Copperplate "V", "W").
const BAR_DISCS: f64 = 0.7;

/// How many junction depths the longer arm of a lopsided crossed bar must
/// reach (see `Graph::is_stroke`): the longer arm of a "t" or "f" bar
/// reaches 1.06 to 1.41.
const BAR_FAR: f64 = 1.0;

/// How many junction depths the shorter arm of a crossed bar must reach:
/// Futura's "f" 0.25, the others 0.72 and more.
const BAR_NEAR: f64 = 0.2;

/// The two halves of a "T" bar run on from each other when their
/// directions' dot product is below minus this (within 40 degrees),
/// as long as both reach [`SIDE_ARM_DISCS`] junction depths past it:
/// the serifs of Plex's bold "I", 36 to 44 degrees bent, reach 1.3.
const BENT: f64 = 0.75;

/// An arm leaves a run at right angles when its direction's dot product
/// with the run's is below this (within 30 degrees of square).
const ACROSS: f64 = 0.5;

/// How many junction depths a short arm at right angles to a straight run
/// must reach past the junction to stay: Bebas Neue's "E" and "F" middle
/// bars reach 1.8 to 2 (see `Graph::is_stroke`).
const SIDE_ARM_DISCS: f64 = 1.5;

/// A short stroke reaches at most this many junction depths past its
/// junction; the bar arms found in the fonts reach 0.7 to 2.6.
const STROKE_DISCS: f64 = 3.0;

/// The shape reaches past the end of an apex tip's chain by less than this
/// share of the junction's depth (Futura's "V", "M" and "4": 0 to 0.01);
/// past a stroke's end by half its width (Plex "k", Helvetica "Q": 0.6
/// and more). See `Graph::is_tip`.
const TIP_CAP: f64 = 0.2;

/// A branch between two junctions thinner than this share of the deeper
/// junction's depth is a hairline (see `Graph::open_hairline_rings`):
/// Georgia's "5" and American Typewriter's "Q" have 0.38 to 0.6, the
/// strokes between two junctions of a "k" 0.69 and more.
const HAIRLINE: f64 = 0.6;

/// How many pixels longer than the disc across at a point the cut across
/// it may be before it no longer runs across the stroke alone.
const ACROSS_SLACK: f64 = 3.0;

/// A serif is thinner than the stroke it ends, by this share at least
/// (see `Graph::is_serif`): Georgia about 0.5, American Typewriter 0.79,
/// Plex Regular's "I" 0.84; the bar of Bebas Neue's "T" 0.9.
const SERIF_THIN: f64 = 0.87;

/// The main stems are as deep as this share of a skeleton's pixels at
/// least (see `Graph::stem`).
const STEM_SHARE: f64 = 0.8;

/// A slab no longer than this many main stem depths is a serif however
/// thick it is (see `Graph::is_serif`): Plex SemiBold's "I" 1.3 to 1.65,
/// the bar of Bebas Neue's "T" 1.78.
const SLAB: f64 = 1.7;

/// A serif is no deeper than this share of the main stems (see
/// `Graph::is_serif`): serifs 0.45 to 0.85; the stems of Arial Black's
/// "m", short beside their depth, 0.97.
const SERIF_DEEP: f64 = 0.9;

/// A serif on a ring leaves every other arm at its junction by more than
/// 107 degrees: their directions' dot product is below minus this (see
/// `Graph::is_serif`). The serifs where the stem of a "B", "D", "P" or "R"
/// meets its bowl: -0.37 to -0.68; the ear of Plex's "g" -0.17.
const OUTWARD: f64 = 0.3;

/// A stroke of a ring with a serif is a main stem: at least this share of
/// its depth (see `Graph::is_serif`). The bowl of Gill Sans' "a", whose
/// foot is a stroke, is 0.66.
const RING_STEM: f64 = 0.8;

/// A stroke of a ring with a serif also reaches more than this many main
/// stem depths: "B", "D", "P" and "R" 4.66 and more; the stem of Gill
/// Sans' "a" 3.96.
const RING_REACH: f64 = 4.4;

/// A slab foot across the bottom of an upright stem reaches this many
/// main stem depths at most (see `Graph::is_serif`): the feet of Menlo's
/// "i", "l" and "r" 3.65; other serifs [`STROKE_DISCS`] (the bar of
/// Copperplate's "T", 3.4, stays).
const PAIR_DISCS: f64 = 4.0;

/// Both arms of a bar across a stroke reach out of it by this many of
/// their own depths at least (see `Graph::is_stroke`): the bars of Arial
/// Black's "f" and "t" 0.8 to 1.4, the bar of its "4" right of the stem
/// 1.1. Their reach past the junction, deep where the strokes cross, is
/// short.
const BAR_OUT: f64 = 0.5;

/// The two arms of such a bar are as deep within this share (see
/// `Graph::is_stroke`): Arial Black 0.9 and more; the tips of
/// Copperplate's "W" past its vertices 0.54 of the legs.
const BAR_EVEN: f64 = 0.75;

/// Two long strokes meet at a sharp angle, under 80 degrees: their
/// directions' dot product is above this (see `Graph::is_run_on`): the
/// stem and the diagonal of Georgia's "M" and "N" 0.39 to 0.59.
const SHARP: f64 = 0.17;

/// A foot leaves the end of its stroke at right angles, within this dot
/// product of their directions (see `Graph::is_stroke`): the foot of
/// Plex Hebrew's "tav" -0.12. A serif leaves by more, see [`OBTUSE`].
const FOOT: f64 = 0.2;

/// A stub beside a foot reaches less than this many junction depths (see
/// `Graph::is_stroke`).
const STUB: f64 = 0.5;

/// A stroke with serifs that ends free at its other end too is longer
/// than this many depths of the serifs' junction (see `Graph::is_serif`):
/// the stem of Arial Black's "T" reaches 3.9 below its bar, which stays.
const SERIF_STEM: f64 = 6.0;

/// Another long arm at a serif's junction turns off the stroke by more
/// than a right angle: their directions' dot product is below minus this
/// (see `Graph::is_serif`).
const CORNER: f64 = 0.05;

/// A serif leaves its stroke at an obtuse angle: their directions' dot
/// product is below minus this (Georgia, American Typewriter and Plex:
/// -0.26 to -0.48; the flag of Georgia's "1" -0.02, the foot of Plex
/// Hebrew's "tav" -0.12).
const OBTUSE: f64 = 0.2;

/// A leg of an apex points back from its tip within 60 degrees: their
/// directions' dot product is below minus this (Futura: 148 to 153
/// degrees apart).
const LEG: f64 = 0.5;

/// How far back (pixels) a pen end in a thinner stroke looks for a deeper
/// point (see [`pen_end`]): less than the foot of an "l" is long.
const PLATEAU_PIXELS: f64 = 2.0;

/// How deep, as a share of the branch's half width, a thinner stroke must
/// be for its own end to count (see [`pen_end`]).
const PLATEAU_FLOOR: f64 = 0.5;

/// Takes `from_start` off the start of the polyline `points` and
/// `from_end` off its end, measured along it. A line too short for both
/// shrinks to the one point that splits it in their ratio.
fn shorten(points: &mut Vec<[f64; 2]>, from_start: f64, from_end: f64) {
    let total = polyline_length(points);
    if from_start + from_end <= 0.0 {
        return;
    }
    if from_start + from_end >= total {
        let at = total * from_start / (from_start + from_end);
        let p = point_at(points, at);
        *points = vec![p];
        return;
    }
    let (a, b) = (from_start, total - from_end);
    let mut out = vec![point_at(points, a)];
    let mut run = 0.0;
    for w in points.windows(2) {
        run += (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        if run > a && run < b {
            out.push(w[1]);
        }
    }
    out.push(point_at(points, b));
    *points = out;
}

/// The point `at` along the polyline `points` (clamped to its ends).
fn point_at(points: &[[f64; 2]], at: f64) -> [f64; 2] {
    let mut run = 0.0;
    for w in points.windows(2) {
        let len = (w[1][0] - w[0][0]).hypot(w[1][1] - w[0][1]);
        if len > 0.0 && run + len >= at {
            let t = ((at - run) / len).clamp(0.0, 1.0);
            return [
                w[0][0] + (w[1][0] - w[0][0]) * t,
                w[0][1] + (w[1][1] - w[0][1]) * t,
            ];
        }
        run += len;
    }
    points[points.len() - 1]
}

/// `points` with every point dropped that lies within `tol` of the line
/// between the points kept on either side (Douglas-Peucker).
fn simplify(points: &[[f64; 2]], tol: f64) -> Vec<[f64; 2]> {
    let n = points.len();
    if n <= 2 {
        return points.to_vec();
    }
    let mut keep = vec![false; n];
    keep[0] = true;
    keep[n - 1] = true;
    let mut stack = vec![(0, n - 1)];
    let pt = |k: usize| Point::new(points[k][0], points[k][1]);
    while let Some((i, j)) = stack.pop() {
        let mut far = (0.0, 0);
        for k in i + 1..j {
            let d = segment_distance(pt(k), pt(i), pt(j));
            if d > far.0 {
                far = (d, k);
            }
        }
        if far.0 > tol {
            keep[far.1] = true;
            stack.push((i, far.1));
            stack.push((far.1, j));
        }
    }
    (0..n).filter(|&k| keep[k]).map(|k| points[k]).collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    thread_local! {
        /// How many rasters `Raster::draw` started on this thread.
        pub(super) static RASTERS: std::cell::Cell<usize> = const { std::cell::Cell::new(0) };
    }

    fn options(half: f64) -> SkeletonOptions {
        SkeletonOptions {
            max_half_width: half,
            prune_mm: 4.0 * half,
            extend_ends: true,
            pen: false,
            pixels_per_width: PIXELS_PER_WIDTH,
        }
    }

    /// The distance from `p` to the polyline `line`.
    fn dist(line: &[[f64; 2]], p: [f64; 2]) -> f64 {
        let q = Point::new(p[0], p[1]);
        line.windows(2)
            .map(|w| {
                segment_distance(
                    q,
                    Point::new(w[0][0], w[0][1]),
                    Point::new(w[1][0], w[1][1]),
                )
            })
            .fold(f64::INFINITY, f64::min)
    }

    fn lines_dist(lines: &[Vec<[f64; 2]>], p: [f64; 2]) -> f64 {
        lines
            .iter()
            .map(|l| dist(l, p))
            .fold(f64::INFINITY, f64::min)
    }

    /// A bar `w` wide from `a` to `b`, as a ring.
    fn bar(a: [f64; 2], b: [f64; 2], w: f64) -> Vec<[f64; 2]> {
        let (dx, dy) = (b[0] - a[0], b[1] - a[1]);
        let len = dx.hypot(dy);
        let (nx, ny) = (-dy / len * w / 2.0, dx / len * w / 2.0);
        vec![
            [a[0] + nx, a[1] + ny],
            [a[0] - nx, a[1] - ny],
            [b[0] - nx, b[1] - ny],
            [b[0] + nx, b[1] + ny],
        ]
    }

    /// Arms of width `w` from the centre `c` to each tip, joined: a star
    /// as one ring (each arm's sides meet the next arm's sides).
    fn star(c: [f64; 2], tips: &[[f64; 2]], w: f64) -> Vec<[f64; 2]> {
        // The arms sorted by angle; between two arms the corner where
        // their sides cross.
        let mut arms: Vec<(f64, [f64; 2])> = tips
            .iter()
            .map(|t| ((t[1] - c[1]).atan2(t[0] - c[0]), *t))
            .collect();
        arms.sort_by(|a, b| a.0.total_cmp(&b.0));
        let n = arms.len();
        let h = w / 2.0;
        let mut ring = Vec::new();
        for k in 0..n {
            let (a1, t1) = arms[k];
            let (a2, _) = arms[(k + 1) % n];
            // Right side of arm k (seen from c), out to the tip and back
            // on the left side.
            let (u1, n1) = ((a1.cos(), a1.sin()), (-a1.sin(), a1.cos()));
            ring.push([t1[0] - n1.0 * h, t1[1] - n1.1 * h]);
            ring.push([t1[0] + n1.0 * h, t1[1] + n1.1 * h]);
            // The corner between the left side of arm k and the right
            // side of arm k+1.
            let mut gap = a2 - a1;
            if gap <= 0.0 {
                gap += std::f64::consts::TAU;
            }
            let mid = a1 + gap / 2.0;
            let r = h / (gap / 2.0).sin();
            ring.push([c[0] + r * mid.cos(), c[1] + r * mid.sin()]);
            let _ = u1;
        }
        // Start at a corner so each arm is contiguous.
        ring.rotate_left(2);
        ring
    }

    fn total(lines: &[Vec<[f64; 2]>]) -> f64 {
        lines.iter().map(|l| polyline_length(l)).sum()
    }

    #[test]
    fn a_straight_bar_gives_one_line_along_its_middle() {
        let ring = bar([10.0, 10.0], [30.0, 10.0], 0.1);
        let s = skeleton(&[ring], &options(0.1)).unwrap();
        assert_eq!(s.branches.len(), 1, "{s:?}");
        assert!(s.junctions.is_empty());
        let b = &s.branches[0];
        assert_eq!((b.start, b.end), (End::Free, End::Free));
        // Run on to the blunt ends: as long as the bar.
        assert!((b.length() - 20.0).abs() < 0.02, "{}", b.length());
        for p in &b.points {
            assert!((p[1] - 10.0).abs() < 0.005, "{p:?}");
        }
    }

    #[test]
    fn a_pen_line_stops_half_a_stroke_short_of_each_tip() {
        // A bold bar, 2 mm wide: a pen of that width fills the last
        // millimetre at each end itself.
        let ring = bar([10.0, 10.0], [30.0, 10.0], 2.0);
        let o = SkeletonOptions {
            extend_ends: false,
            pen: true,
            ..SkeletonOptions::new(1.5)
        };
        let s = skeleton(&[ring], &o).unwrap();
        assert_eq!(s.branches.len(), 1, "{s:?}");
        let b = &s.branches[0];
        let (first, last) = (b.points[0], b.points[b.points.len() - 1]);
        let (lo, hi) = if first[0] < last[0] {
            (first, last)
        } else {
            (last, first)
        };
        // A pixel is a third of the width here: within about one.
        assert!((lo[0] - 11.0).abs() < 0.35, "{lo:?}");
        assert!((hi[0] - 29.0).abs() < 0.35, "{hi:?}");
        for p in &b.points {
            assert!((p[1] - 10.0).abs() < 0.05, "{p:?}");
        }
        // An end cut at a slant: the line still ends on the middle, where
        // a pen of the stroke's width just touches the slanted edge
        // (30 - sqrt 2 = 28.59), not bent off to a corner.
        let slant = [vec![[10.0, 9.0], [29.0, 9.0], [31.0, 11.0], [10.0, 11.0]]];
        let s = skeleton(&slant, &o).unwrap();
        assert_eq!(s.branches.len(), 1, "{s:?}");
        let b = &s.branches[0];
        let right = if b.points[0][0] > b.points[b.points.len() - 1][0] {
            b.points[0]
        } else {
            b.points[b.points.len() - 1]
        };
        assert!(
            (right[0] - 28.59).abs() < 0.35 && (right[1] - 10.0).abs() < 0.1,
            "{right:?} {b:?}"
        );
        for p in &b.points {
            assert!((p[1] - 10.0).abs() < 0.1, "{p:?} {b:?}");
        }
        // A T: the arms stop short of their tips too, never at a corner.
        let united = [vec![
            [0.0, -1.0],
            [20.0, -1.0],
            [20.0, 1.0],
            [11.0, 1.0],
            [11.0, 15.0],
            [9.0, 15.0],
            [9.0, 1.0],
            [0.0, 1.0],
        ]];
        let s = skeleton(&united, &o).unwrap();
        let ends: Vec<[f64; 2]> = s
            .branches
            .iter()
            .flat_map(|b| {
                let mut e = Vec::new();
                if b.start == End::Free {
                    e.push(b.points[0]);
                }
                if b.end == End::Free {
                    e.push(b.points[b.points.len() - 1]);
                }
                e
            })
            .collect();
        assert_eq!(ends.len(), 3, "{s:?}");
        for tip in [[1.0, 0.0], [19.0, 0.0], [10.0, 14.0]] {
            assert!(
                ends.iter()
                    .any(|e| (e[0] - tip[0]).hypot(e[1] - tip[1]) < 0.4),
                "{tip:?} {ends:?}"
            );
        }
    }

    #[test]
    fn a_pen_line_ends_in_a_thinner_foot() {
        // An "L" stroke: a stem 2 wide (x 0 to 2) and a foot 1.4 thick
        // (y 0 to 1.4) out to x 4. Most of the branch is stem, half width
        // 1, but no point of the foot is that deep: the line must still
        // run into the foot and stop half the foot's stroke short of its
        // tip, at (3.3, 0.7), not back up the stem.
        let l = [vec![
            [0.0, 0.0],
            [4.0, 0.0],
            [4.0, 1.4],
            [2.0, 1.4],
            [2.0, 20.0],
            [0.0, 20.0],
        ]];
        let o = SkeletonOptions {
            extend_ends: false,
            pen: true,
            pixels_per_width: 32.0,
            ..SkeletonOptions::new(1.5)
        };
        let s = skeleton(&l, &o).unwrap();
        let lines = s.joined();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let line = &lines[0];
        let foot = if line[0][1] < line[line.len() - 1][1] {
            line[0]
        } else {
            line[line.len() - 1]
        };
        assert!(
            (foot[0] - 3.3).abs() < 0.25 && (foot[1] - 0.7).abs() < 0.1,
            "{foot:?} {line:?}"
        );
    }

    /// Pen options for a stroke 2 wide: the trim is three half widths.
    fn pen_options() -> SkeletonOptions {
        SkeletonOptions {
            extend_ends: false,
            pen: true,
            pixels_per_width: 32.0,
            prune_mm: 3.0,
            ..SkeletonOptions::new(1.5)
        }
    }

    /// The x range of the line points within 0.3 of height `y`.
    fn span_at(lines: &[Vec<[f64; 2]>], y: f64) -> (f64, f64) {
        lines
            .iter()
            .flatten()
            .filter(|p| (p[1] - y).abs() < 0.3)
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p[0]), hi.max(p[0]))
            })
    }

    #[test]
    fn a_pen_line_keeps_a_short_middle_bar() {
        // An "E": a stem 2 wide and three bars 2 thick; the middle one
        // stands out only 2.5 past the stem, shorter than the trim. It
        // leaves the stem at right angles: a stroke, not a spur.
        let e = [vec![
            [0.0, 0.0],
            [8.0, 0.0],
            [8.0, 2.0],
            [2.0, 2.0],
            [2.0, 9.0],
            [4.5, 9.0],
            [4.5, 11.0],
            [2.0, 11.0],
            [2.0, 18.0],
            [8.0, 18.0],
            [8.0, 20.0],
            [0.0, 20.0],
        ]];
        let lines = skeleton(&e, &pen_options()).unwrap().joined();
        let (lo, hi) = span_at(&lines, 10.0);
        assert!(lo < 1.3 && hi > 3.0, "{lo} {hi} {lines:?}");
    }

    #[test]
    fn a_pen_line_keeps_both_halves_of_a_short_bar() {
        // A "T" whose bar halves stand out only 2.5 past the stem, and a
        // cross whose arms do: two arms that run on from each other
        // across a junction are one bar, however short.
        let t = [vec![
            [4.0, 0.0],
            [6.0, 0.0],
            [6.0, 18.0],
            [8.5, 18.0],
            [8.5, 20.0],
            [1.5, 20.0],
            [1.5, 18.0],
            [4.0, 18.0],
        ]];
        let lines = skeleton(&t, &pen_options()).unwrap().joined();
        let (lo, hi) = span_at(&lines, 19.0);
        assert!(lo < 3.0 && hi > 7.0, "T {lo} {hi} {lines:?}");
        let cross = [vec![
            [4.0, 0.0],
            [6.0, 0.0],
            [6.0, 12.0],
            [8.5, 12.0],
            [8.5, 14.0],
            [6.0, 14.0],
            [6.0, 20.0],
            [4.0, 20.0],
            [4.0, 14.0],
            [1.5, 14.0],
            [1.5, 12.0],
            [4.0, 12.0],
        ]];
        let lines = skeleton(&cross, &pen_options()).unwrap().joined();
        let (lo, hi) = span_at(&lines, 13.0);
        assert!(lo < 3.0 && hi > 7.0, "cross {lo} {hi} {lines:?}");
    }

    #[test]
    fn a_pen_line_keeps_a_lopsided_crossbar() {
        // An "f" stem 2 wide whose bar, 2 thick, only just shows on the
        // left (1.0, reaching 0.4 junction depths) and stands out 2.0 on
        // the right (Futura). The right arm is shorter than the trim, but
        // it is a bar across the stem.
        let f = [vec![
            [4.0, 0.0],
            [6.0, 0.0],
            [6.0, 12.0],
            [8.0, 12.0],
            [8.0, 14.0],
            [6.0, 14.0],
            [6.0, 20.0],
            [4.0, 20.0],
            [4.0, 14.0],
            [3.0, 14.0],
            [3.0, 12.0],
            [4.0, 12.0],
        ]];
        let lines = skeleton(&f, &pen_options()).unwrap().joined();
        let (_, hi) = span_at(&lines, 13.0);
        assert!(hi > 6.5, "{hi} {lines:?}");
    }

    #[test]
    fn a_pen_line_keeps_a_heavy_crossbar() {
        // A heavy "t": a stem 2 wide and a bar 1.75 thick that stands out
        // 0.75 on the left and 1 on the right. Where they cross the
        // junction is deep, so both arms reach little past it, but both
        // reach well out of the stem: a bar. (Its line stops half the
        // bar short of each end.)
        let t = [vec![
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 6.0],
            [3.0, 6.0],
            [3.0, 7.75],
            [2.0, 7.75],
            [2.0, 10.0],
            [0.0, 10.0],
            [0.0, 7.75],
            [-0.75, 7.75],
            [-0.75, 6.0],
            [0.0, 6.0],
        ]];
        let lines = skeleton(&t, &pen_options()).unwrap().joined();
        let (lo, hi) = span_at(&lines, 6.875);
        assert!(lo < 0.6 && hi > 1.6, "{lo} {hi} {lines:?}");
    }

    #[test]
    fn a_pen_line_ends_a_diagonal_where_it_meets_its_stem() {
        // The top left of a serif "N": a thin stem 1 wide, and a thick
        // diagonal that meets its top and runs on past it into a serif
        // to the upper left. The line ends where the diagonal meets the
        // stem, like the tip of an apex.
        let n = [vec![
            [0.0, 0.0],
            [1.0, 0.0],
            [1.0, 14.0],
            [8.5, 0.0],
            [10.5, 0.0],
            [1.5, 20.0],
            [-1.8, 20.0],
            [-1.8, 18.8],
            [0.0, 18.8],
        ]];
        let options = SkeletonOptions {
            pixels_per_width: 64.0,
            ..SkeletonOptions::new(3.0)
        };
        let options = SkeletonOptions {
            extend_ends: false,
            pen: true,
            prune_mm: 1.0,
            ..options
        };
        let lines = skeleton(&n, &options).unwrap().joined();
        let lo = lines
            .iter()
            .flatten()
            .map(|p| p[0])
            .fold(f64::INFINITY, f64::min);
        assert!(lo > -0.5, "{lo} {lines:?}");
    }

    #[test]
    fn a_pen_line_drops_slab_serifs() {
        // An "I" stem 2 wide with slab serifs 1 thick standing out 2.5 on
        // both sides at its top and its foot. A pen line is drawn like a
        // single-line font: one straight stroke, no serifs.
        let i = [vec![
            [1.5, 0.0],
            [8.5, 0.0],
            [8.5, 1.0],
            [6.0, 1.0],
            [6.0, 19.0],
            [8.5, 19.0],
            [8.5, 20.0],
            [1.5, 20.0],
            [1.5, 19.0],
            [4.0, 19.0],
            [4.0, 1.0],
            [1.5, 1.0],
        ]];
        let lines = skeleton(&i, &pen_options()).unwrap().joined();
        let (lo, hi) = lines
            .iter()
            .flatten()
            .fold((f64::INFINITY, f64::NEG_INFINITY), |(lo, hi), p| {
                (lo.min(p[0]), hi.max(p[0]))
            });
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(hi - lo < 1.0, "{lo} {hi} {lines:?}");
    }

    #[test]
    fn a_pen_line_drops_a_serif_thicker_than_its_hairline() {
        // A stem 3 wide and, beside it, a hairline 1 wide whose slabs at
        // both ends, 1.4 thick, stand out 3.5 on both sides. The serif is thicker than
        // the hairline it ends but thin beside the main stem: it goes.
        let shape = [
            vec![[0.0, 0.0], [3.0, 0.0], [3.0, 20.0], [0.0, 20.0]],
            vec![
                [6.5, 0.0],
                [14.5, 0.0],
                [14.5, 1.4],
                [11.0, 1.4],
                [11.0, 18.6],
                [14.5, 18.6],
                [14.5, 20.0],
                [6.5, 20.0],
                [6.5, 18.6],
                [10.0, 18.6],
                [10.0, 1.4],
                [6.5, 1.4],
            ],
        ];
        let lines = skeleton(&shape, &pen_options()).unwrap().joined();
        let hairline: Vec<_> = lines.into_iter().filter(|l| l[0][0] > 5.0).collect();
        for y in [0.7, 19.3] {
            let (lo, hi) = span_at(&hairline, y);
            assert!(lo > 9.5 && hi < 11.5, "{y} {lo} {hi} {hairline:?}");
        }
    }

    #[test]
    fn a_pen_line_keeps_a_bar_running_on_past_its_leg() {
        // A Hebrew "dalet": a bar 2 thick from 0 to 11 resting on a leg 2
        // wide at 7 to 9. The bar runs on 2 past the leg: a stroke.
        let dalet = [vec![
            [7.0, 0.0],
            [9.0, 0.0],
            [9.0, 18.0],
            [11.0, 18.0],
            [11.0, 20.0],
            [0.0, 20.0],
            [0.0, 18.0],
            [7.0, 18.0],
        ]];
        let lines = skeleton(&dalet, &pen_options()).unwrap().joined();
        let (_, hi) = span_at(&lines, 19.0);
        assert!(hi > 9.6, "{hi} {lines:?}");
    }

    #[test]
    fn a_pen_line_runs_round_a_corner_past_a_pinhole() {
        // An "L" 2 wide whose corner has a tiny hole near its outer edges:
        // the skeleton runs round it, one side a thin hairline. The hole
        // is no counter: the line is one stroke round the corner.
        let l = [
            vec![
                [0.0, 0.0],
                [12.0, 0.0],
                [12.0, 2.0],
                [2.0, 2.0],
                [2.0, 20.0],
                [0.0, 20.0],
            ],
            vec![[1.0, 1.0], [1.4, 1.9], [1.9, 1.4]],
        ];
        let lines = skeleton(&l, &pen_options()).unwrap().joined();
        assert_eq!(lines.len(), 1, "{lines:?}");
        assert!(lines[0].first() != lines[0].last(), "{lines:?}");
    }

    #[test]
    fn a_pen_line_drops_the_pointed_tip_of_an_apex() {
        // A "V" whose legs, about 2.4 wide, meet in a sharp point at
        // (6, 0). The skeleton runs from the legs' junction straight down
        // into the point: no stroke, only the point. The line is the two
        // legs alone, which meet above it.
        let v = [vec![
            [6.0, 0.0],
            [12.0, 20.0],
            [9.5, 20.0],
            [6.0, 8.33],
            [2.5, 20.0],
            [0.0, 20.0],
        ]];
        let o = SkeletonOptions {
            max_half_width: 3.0,
            ..pen_options()
        };
        let lines = skeleton(&v, &o).unwrap().joined();
        assert_eq!(lines.len(), 1, "{lines:?}");
        let low = lines[0].iter().map(|p| p[1]).fold(f64::INFINITY, f64::min);
        assert!(low > 4.0, "{low} {lines:?}");
    }

    #[test]
    fn a_pen_line_runs_straight_through_a_junction() {
        // An H: stems 2 wide, a crossbar 1.6 thick. The middle of the
        // stems is x = 1 and x = 11; the crossbar ends on them.
        let h = [vec![
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 9.2],
            [10.0, 9.2],
            [10.0, 0.0],
            [12.0, 0.0],
            [12.0, 20.0],
            [10.0, 20.0],
            [10.0, 10.8],
            [2.0, 10.8],
            [2.0, 20.0],
            [0.0, 20.0],
        ]];
        let o = SkeletonOptions {
            extend_ends: false,
            pen: true,
            pixels_per_width: 32.0,
            ..SkeletonOptions::new(2.5)
        };
        let s = skeleton(&h, &o).unwrap();
        // A pixel: the mean width over 32.
        let (area, edge) = (2.0 * 2.0 * 20.0 + 8.0 * 1.6, ring_length(&h[0]));
        let px = 2.0 * area / edge / 32.0;
        let lines = s.joined();
        assert_eq!(lines.len(), 3, "{lines:?}");
        for x in [1.0, 11.0] {
            let stem = lines
                .iter()
                .find(|l| l.iter().all(|p| (p[0] - x).abs() < 0.5))
                .unwrap_or_else(|| panic!("no stem at {x}: {lines:?}"));
            for p in stem {
                assert!((p[0] - x).abs() <= px, "{p:?} off the stem {x}");
            }
        }
        for j in &s.junctions {
            assert!(
                (j[0] - 1.0).abs() <= px || (j[0] - 11.0).abs() <= px,
                "junction {j:?} off its stem"
            );
        }
        let bar = lines
            .iter()
            .find(|l| l.iter().all(|p| (p[1] - 10.0).abs() < 0.5))
            .unwrap_or_else(|| panic!("no bar: {lines:?}"));
        let xs: Vec<f64> = [bar[0], bar[bar.len() - 1]].iter().map(|p| p[0]).collect();
        let (lo, hi) = (xs[0].min(xs[1]), xs[0].max(xs[1]));
        assert!((lo - 1.0).abs() <= px && (hi - 11.0).abs() <= px, "{bar:?}");
        for p in bar {
            assert!((p[1] - 10.0).abs() <= px, "{p:?} off the bar");
        }
    }

    #[test]
    fn only_a_pen_line_moves_its_junctions() {
        // The H of the test above: short ends alone (a knife that stops
        // short) leave the junctions where the pixels put them.
        let h = [vec![
            [0.0, 0.0],
            [2.0, 0.0],
            [2.0, 9.2],
            [10.0, 9.2],
            [10.0, 0.0],
            [12.0, 0.0],
            [12.0, 20.0],
            [10.0, 20.0],
            [10.0, 10.8],
            [2.0, 10.8],
            [2.0, 20.0],
            [0.0, 20.0],
        ]];
        let short = SkeletonOptions {
            extend_ends: false,
            pixels_per_width: 32.0,
            ..SkeletonOptions::new(2.5)
        };
        let pen = SkeletonOptions { pen: true, ..short };
        let (a, b) = (skeleton(&h, &short).unwrap(), skeleton(&h, &pen).unwrap());
        assert_eq!(a.junctions.len(), 2);
        assert_eq!(b.junctions.len(), 2);
        assert_ne!(a.junctions, b.junctions);
    }

    #[test]
    fn a_junction_moves_onto_its_straight_run_only_within_its_reach() {
        // Two arms 160 degrees apart, kept only at their far ends (as
        // after a corner), and a third one down: the line through the
        // kept points passes 1.74 mm above the junction.
        let a = 10f64.to_radians();
        let (dx, dy) = (10.0 * a.cos(), 10.0 * a.sin());
        let arms = |reach: f64| {
            let mut s = Skeleton {
                branches: [[-dx, -dy], [dx, -dy], [0.0, 10.0]]
                    .iter()
                    .map(|&tip| Branch {
                        points: vec![[0.0, 0.0], tip],
                        start: End::Junction(0),
                        end: End::Free,
                    })
                    .collect(),
                junctions: vec![[0.0, 0.0]],
            };
            s.straighten_junctions(&[reach]);
            s
        };
        // Beyond the reach: the line is a chord off the strokes.
        let s = arms(0.6);
        assert_eq!(s.junctions[0], [0.0, 0.0]);
        assert!(s.branches.iter().all(|b| b.points[0] == [0.0, 0.0]));
        // Within it: the junction and every branch end move there.
        let s = arms(2.0);
        let j = s.junctions[0];
        assert!(j[0].abs() < 1e-9 && (j[1] + dy).abs() < 1e-9, "{j:?}");
        assert!(s.branches.iter().all(|b| b.points[0] == j));
    }

    #[test]
    fn a_y_has_one_junction_and_three_arms() {
        let tips = [[50.0, 30.0], [50.0 + 17.32, 60.0], [50.0 - 17.32, 60.0]];
        let ring = star([50.0, 50.0], &tips, 0.08);
        let s = skeleton(&[ring], &options(0.1)).unwrap();
        assert_eq!(s.junctions.len(), 1, "{s:?}");
        let j = s.junctions[0];
        assert!(
            (j[0] - 50.0).abs() < 0.05 && (j[1] - 50.0).abs() < 0.05,
            "{j:?}"
        );
        assert_eq!(s.branches.len(), 3, "{s:?}");
        // Along the middle of each arm, reaching its tip.
        let lines: Vec<Vec<[f64; 2]>> = s.branches.iter().map(|b| b.points.clone()).collect();
        for t in tips {
            for i in 0..=100 {
                let u = f64::from(i) / 100.0;
                let p = [50.0 + (t[0] - 50.0) * u, 50.0 + (t[1] - 50.0) * u];
                assert!(lines_dist(&lines, p) < 0.02, "{p:?}");
            }
        }
        for l in &lines {
            for p in l {
                let on_arm = tips.iter().any(|t| dist(&[[50.0, 50.0], *t], *p) < 0.02);
                assert!(on_arm, "{p:?}");
            }
        }
        assert!((total(&lines) - 60.0).abs() < 0.1, "{}", total(&lines));
        // Joined: the straightest pair runs on through the junction.
        let joined = s.joined();
        assert_eq!(joined.len(), 2, "{joined:?}");
        assert!((total(&joined) - 60.0).abs() < 0.1);
    }

    #[test]
    fn a_t_and_an_x_have_their_arms() {
        // T: a bar 20 mm long with a stem down from its middle.
        let t = star(
            [50.0, 50.0],
            &[[40.0, 50.0], [60.0, 50.0], [50.0, 60.0]],
            0.06,
        );
        let s = skeleton(&[t], &options(0.1)).unwrap();
        assert_eq!(s.junctions.len(), 1, "{s:?}");
        assert_eq!(s.branches.len(), 3);
        let joined = s.joined();
        assert_eq!(joined.len(), 2, "{joined:?}");
        // The straight bar is one line, 20 mm long.
        assert!(
            joined
                .iter()
                .any(|l| (polyline_length(l) - 20.0).abs() < 0.05
                    && l.iter().all(|p| (p[1] - 50.0).abs() < 0.02)),
            "{joined:?}"
        );
        assert!((total(&joined) - 30.0).abs() < 0.1);
        // X: two bars crossing.
        let x = star(
            [50.0, 50.0],
            &[[40.0, 40.0], [60.0, 60.0], [40.0, 60.0], [60.0, 40.0]],
            0.06,
        );
        let s = skeleton(&[x], &options(0.1)).unwrap();
        assert_eq!(s.branches.len(), 4, "{s:?}");
        let joined = s.joined();
        assert_eq!(joined.len(), 2, "{joined:?}");
        let diag = 2.0 * 200f64.sqrt();
        for l in &joined {
            assert!(
                (polyline_length(l) - diag).abs() < 0.1,
                "{}",
                polyline_length(l)
            );
        }
    }

    #[test]
    fn a_ring_keeps_its_loop_and_loses_a_short_spur() {
        // A square frame 0.06 mm wide with a 0.15 mm tab on its outside.
        let w = 0.06;
        let outer = vec![
            [0.0, 0.0],
            [10.0 - 0.03, 0.0],
            [10.0 - 0.03, -0.15],
            [10.0 + 0.03, -0.15],
            [10.0 + 0.03, 0.0],
            [20.0, 0.0],
            [20.0, 20.0],
            [0.0, 20.0],
        ];
        let hole = vec![[w, w], [w, 20.0 - w], [20.0 - w, 20.0 - w], [20.0 - w, w]];
        let s = skeleton(&[outer, hole.clone()], &options(0.1)).unwrap();
        assert_eq!(s.branches.len(), 1, "{s:?}");
        assert!(s.junctions.is_empty());
        let b = &s.branches[0];
        assert_eq!(b.start, End::Loop);
        assert_eq!(b.points.first(), b.points.last());
        let side = 20.0 - w;
        assert!((b.length() - 4.0 * side).abs() < 0.1, "{}", b.length());
        for p in &b.points {
            let d = [
                p[0] - w / 2.0,
                20.0 - w / 2.0 - p[0],
                p[1] - w / 2.0,
                20.0 - w / 2.0 - p[1],
            ]
            .into_iter()
            .map(f64::abs)
            .fold(f64::INFINITY, f64::min);
            assert!(d < 0.02, "{p:?}");
        }
        // A long tab (2 mm) is an arm, not a spur.
        let outer = vec![
            [0.0, 0.0],
            [10.0 - 0.03, 0.0],
            [10.0 - 0.03, -2.0],
            [10.0 + 0.03, -2.0],
            [10.0 + 0.03, 0.0],
            [20.0, 0.0],
            [20.0, 20.0],
            [0.0, 20.0],
        ];
        let s = skeleton(&[outer, hole], &options(0.1)).unwrap();
        assert_eq!(s.junctions.len(), 1, "{s:?}");
        assert_eq!(s.branches.len(), 2, "{s:?}");
        let joined = s.joined();
        assert!(
            (total(&joined) - (4.0 * side + 2.0 + w / 2.0)).abs() < 0.15,
            "{}",
            total(&joined)
        );
    }

    #[test]
    fn a_wide_shape_has_no_skeleton() {
        let square = vec![[0.0, 0.0], [10.0, 0.0], [10.0, 10.0], [0.0, 10.0]];
        assert_eq!(
            skeleton(&[square], &options(0.1)),
            Err(SkeletonError::TooWide)
        );
        let none: [&[[f64; 2]]; 0] = [];
        assert_eq!(skeleton(&none, &options(0.1)), Err(SkeletonError::Empty));
        let ring = bar([0.0, 0.0], [10.0, 0.0], 0.05);
        let mut bad = options(0.1);
        bad.max_half_width = f64::NAN;
        assert_eq!(skeleton(&[&ring], &bad), Err(SkeletonError::Invalid));
        let broken = vec![[0.0, 0.0], [f64::INFINITY, 0.0], [1.0, 1.0]];
        assert_eq!(
            skeleton(&[broken], &options(0.1)),
            Err(SkeletonError::Invalid)
        );
    }

    #[test]
    fn a_huge_thin_shape_is_refused_at_once() {
        // A bar 0.01 mm wide and 100 m long: some 4e8 pixels. The estimate
        // refuses it before any grid is drawn (no wall clock: a loaded
        // runner must not fail it).
        let ring = bar([0.0, 0.0], [100_000.0, 0.0], 0.01);
        let before = RASTERS.with(std::cell::Cell::get);
        assert_eq!(
            skeleton(&[ring], &options(0.1)),
            Err(SkeletonError::TooLarge)
        );
        assert_eq!(
            RASTERS.with(std::cell::Cell::get),
            before,
            "a grid was drawn"
        );
    }

    #[test]
    fn degenerate_shapes_neither_panic_nor_lie() {
        // No area: all points on a line.
        let flat = vec![[0.0, 0.0], [5.0, 0.0], [10.0, 0.0]];
        assert_eq!(skeleton(&[flat], &options(0.1)), Err(SkeletonError::Empty));
        // A ring that touches itself: two thin bars crossing in one point
        // drawn as one bow tie. Whatever comes out stays on the shape.
        let bow = vec![[0.0, -0.03], [10.0, 0.03], [10.0, -0.03], [0.0, 0.03]];
        if let Ok(s) = skeleton(&[bow], &options(0.1)) {
            for p in s.branches.iter().flat_map(|b| &b.points) {
                assert!(p[0] > -0.05 && p[0] < 10.05 && p[1].abs() < 0.05, "{p:?}");
            }
        }
        // A sliver 1e-6 mm wide: still one line along it.
        let sliver = bar([0.0, 0.0], [10.0, 0.0], 1e-6);
        let s = skeleton(&[sliver], &options(0.1)).unwrap();
        let total: f64 = s.branches.iter().map(Branch::length).sum();
        assert!((total - 10.0).abs() < 0.01, "{total}: {s:?}");
        for p in s.branches.iter().flat_map(|b| &b.points) {
            assert!(p[1].abs() < 1e-3, "{p:?}");
        }
    }

    #[test]
    fn the_same_shape_gives_the_same_skeleton() {
        let tips = [[50.0, 30.0], [50.0 + 17.32, 60.0], [50.0 - 17.32, 60.0]];
        let ring = star([50.0, 50.0], &tips, 0.08);
        let a = skeleton(std::slice::from_ref(&ring), &options(0.1)).unwrap();
        let b = skeleton(&[ring], &options(0.1)).unwrap();
        assert_eq!(a, b);
        assert_eq!(a.joined(), b.joined());
    }

    #[test]
    fn a_star_of_five_pairs_four_arms_and_leaves_one() {
        let c = [50.0, 50.0];
        let tips: Vec<[f64; 2]> = (0..5)
            .map(|k| {
                let a = (90.0 + 72.0 * f64::from(k)).to_radians();
                [c[0] + 10.0 * a.cos(), c[1] + 10.0 * a.sin()]
            })
            .collect();
        let ring = star(c, &tips, 0.06);
        let s = skeleton(&[ring], &options(0.1)).unwrap();
        assert_eq!(s.junctions.len(), 1, "{s:?}");
        assert_eq!(s.branches.len(), 5, "{s:?}");
        let joined = s.joined();
        // Two pairs run on through the junction; the odd arm is alone.
        assert_eq!(joined.len(), 3, "{joined:?}");
        let mut lengths: Vec<f64> = joined.iter().map(|l| polyline_length(l)).collect();
        lengths.sort_by(f64::total_cmp);
        assert!((lengths[0] - 10.0).abs() < 0.1, "{lengths:?}");
        assert!(
            (lengths[1] - 20.0).abs() < 0.1 && (lengths[2] - 20.0).abs() < 0.1,
            "{lengths:?}"
        );
        for t in &tips {
            for i in 0..=50 {
                let u = f64::from(i) / 50.0;
                let p = [c[0] + (t[0] - c[0]) * u, c[1] + (t[1] - c[1]) * u];
                assert!(lines_dist(&joined, p) < 0.03, "{p:?}");
            }
        }
    }

    #[test]
    fn options_have_a_default_for_a_width() {
        let o = SkeletonOptions::new(0.1);
        assert_eq!(o.max_half_width, 0.1);
        assert!((o.prune_mm - 0.3).abs() < 1e-12);
        assert!(o.extend_ends);
        assert!(!o.pen);
    }
}
