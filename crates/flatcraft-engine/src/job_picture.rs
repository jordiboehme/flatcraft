//! Where the design is on the picture of a job. The picture shows the
//! whole mat, and a small design in its corner is hard to know by it:
//! [`design_part`] gives the part of the picture with the job's lines.
//!
//! [`crate::preview::render_job_png`] writes the box of the lines into the
//! picture itself, as a text chunk ([`KEY`]). So it stays with the picture
//! in the cut log's folder and in a job's file, no saved shape changes,
//! and a reader that does not know it passes over it.
//!
//! The pictures of FlatCraft up to 0.3.1 have none. FlatCraft drew them
//! itself, so what is background on them is known: the mat's colour, its
//! margin and the lines of its grid ([`find_lines`]). Where that does not
//! add up there is no part, and the whole picture shows.

use std::collections::HashMap;

use flatcraft_core::colour::{GRID_ALPHA, contrast_colour, margin_colour};
use tiny_skia::Pixmap;

/// A box in the pixels of a picture: left, top, right, bottom.
pub type PixelBox = [u32; 4];

/// The keyword of the text chunk: "FlatCraft-Design", then the box of the
/// lines as four whole numbers.
const KEY: &[u8] = b"FlatCraft-Design";
/// The signature of a PNG and its first chunk, always the head.
const HEAD: usize = 8 + 25;
/// The most chunks looked at for the box; ours is the second one.
const MAX_CHUNKS: usize = 16;
/// The most pixels searched for lines: more than any picture without the
/// box has.
const MAX_SEARCHED: u64 = 1024 * 1024;
/// The larger side of a part has at least this many pixels: in the
/// Journal's card of 320 points one pixel gets at most 4 points.
pub const MIN_PART: u32 = 80;
/// The room around the lines, as a share of the design's larger side.
const ROOM: f64 = 0.08;
/// From this share of the picture on, its part is no part any more.
const WHOLE: f64 = 0.7;

// ---------------------------------------------------------------- the part

/// The part of the job picture `png` (its pixels are `pixels`) with the
/// job's lines and some room around them. `None` when it is not known, or
/// about the whole picture.
pub fn design_part(png: &[u8], pixels: &Pixmap) -> Option<PixelBox> {
    let size = [pixels.width(), pixels.height()];
    let lines = match written(png) {
        Some(b) => {
            (b[0] < b[2] && b[1] < b[3] && b[2] <= size[0] && b[3] <= size[1]).then_some(b)?
        }
        None => find_lines(pixels)?,
    };
    part(lines, size)
}

/// The box `lines` with room around it, inside a picture of `size`.
fn part(lines: PixelBox, size: [u32; 2]) -> Option<PixelBox> {
    let side = [lines[2] - lines[0], lines[3] - lines[1]].map(f64::from);
    let larger = side[0].max(side[1]);
    let room = 2.0 * (larger * ROOM).max(3.0);
    // A tiny design gets more of the mat around it, on every side.
    let room = room.max(f64::from(MIN_PART) - larger);
    let mut out = [0; 4];
    for i in 0..2 {
        // Never a thread: at least a third of the other side.
        let want = (side[i] + room).max((larger + room) / 3.0);
        let all = f64::from(size[i]);
        let want = want.min(all);
        let middle = f64::from(lines[i] + lines[i + 2]) / 2.0;
        let from = (middle - want / 2.0).clamp(0.0, all - want);
        out[i] = from.floor() as u32;
        out[i + 2] = ((from + want).ceil() as u32).min(size[i]);
    }
    let share = f64::from(out[2] - out[0]) * f64::from(out[3] - out[1])
        / (f64::from(size[0]) * f64::from(size[1]));
    (share < WHOLE).then_some(out)
}

// ---------------------------------------------------------------- the chunk

/// `png` with the box of the job's `lines` in it.
pub(crate) fn with_lines(mut png: Vec<u8>, lines: PixelBox) -> Vec<u8> {
    let [a, b, c, d] = lines;
    let mut chunk = b"tEXt".to_vec();
    chunk.extend_from_slice(KEY);
    chunk.push(0);
    chunk.extend_from_slice(format!("{a} {b} {c} {d}").as_bytes());
    let mut bytes = ((chunk.len() - 4) as u32).to_be_bytes().to_vec();
    bytes.extend_from_slice(&chunk);
    bytes.extend_from_slice(&crc(&chunk).to_be_bytes());
    png.splice(HEAD..HEAD, bytes);
    png
}

/// The box [`with_lines`] wrote. Anybody can edit the file: what is no box
/// of whole numbers reads as an empty one, so nothing is searched.
fn written(png: &[u8]) -> Option<PixelBox> {
    let mut rest = png.get(HEAD..)?;
    for _ in 0..MAX_CHUNKS {
        let len = u32::from_be_bytes(rest.get(..4)?.try_into().ok()?) as usize;
        let kind = rest.get(4..8)?;
        if kind == b"IDAT" {
            return None;
        }
        let data = rest.get(8..8usize.checked_add(len)?)?;
        if kind == b"tEXt"
            && let Some(text) = data.strip_prefix(KEY).and_then(|t| t.strip_prefix(b"\0"))
        {
            let numbers = std::str::from_utf8(text).ok().and_then(|t| {
                let n: Result<Vec<u32>, _> = t.split(' ').map(str::parse).collect();
                n.ok()?.try_into().ok()
            });
            return Some(numbers.unwrap_or_default());
        }
        rest = rest.get(len + 12..)?;
    }
    None
}

/// The checksum of a PNG chunk (CRC-32, PNG specification, annex D).
fn crc(bytes: &[u8]) -> u32 {
    !bytes.iter().fold(u32::MAX, |crc, b| {
        (0..8).fold(crc ^ u32::from(*b), |c, _| {
            if c & 1 == 1 {
                0xEDB8_8320 ^ (c >> 1)
            } else {
                c >> 1
            }
        })
    })
}

// ---------------------------------------------------------------- old pictures

/// How far a channel of a background pixel may be off (rounding).
const OFF: f64 = 3.0;
/// The same where lines cross: each of them was rounded.
const OFF_CROSSING: f64 = 8.0;
/// The most a line of the grid tints the mat.
const GRID: f64 = GRID_ALPHA as f64 / 255.0 + 0.03;
/// The most the edge of the cutting area with a grid line under it does.
const EDGE: f64 = 0.75;

/// How far the edge of the cutting area may lie from the first row or
/// column that is all mat: a line of the grid can stand between them.
const BORDER: usize = 4;
/// The least distance of the grid's lines, in pixels: 10 mm on a mat of
/// 24 inches have 5. Closer ones (a roll used for 700 mm and more) run
/// into each other.
const MIN_STEP: f64 = 4.5;
/// The distance that is looked for first; on a mat of 12 inches it is 10.
const WIDE_STEP: f64 = 6.0;
/// A find this narrow is no design.
const SPECK: u32 = 2;

/// The most lines looked at for the grid's distance: a mat of 96 cm.
const MAX_GRID: usize = 96;

/// The colours of the background of a picture.
struct Background {
    /// The mat, its margin and what is half of each.
    bases: [[f64; 3]; 3],
    /// The colour the grid and the edge are drawn in.
    line: [f64; 3],
}

impl Background {
    /// How strongly `c` is tinted by a line of the grid or the edge, on
    /// the base that fits best; `None` when it is another colour, more than
    /// `off` away from all of these.
    fn tint(&self, c: [u8; 3], off: f64) -> Option<f64> {
        let c = c.map(f64::from);
        self.bases
            .iter()
            .filter_map(|base| {
                let to: [f64; 3] = std::array::from_fn(|i| self.line[i] - base[i]);
                let of: [f64; 3] = std::array::from_fn(|i| c[i] - base[i]);
                let dot = |a: [f64; 3], b: [f64; 3]| -> f64 { (0..3).map(|i| a[i] * b[i]).sum() };
                let t = (dot(of, to) / dot(to, to)).clamp(0.0, EDGE);
                (0..3)
                    .all(|i| (of[i] - t * to[i]).abs() <= off)
                    .then_some(t)
            })
            .min_by(f64::total_cmp)
    }
}

fn near(a: [u8; 3], b: [u8; 3]) -> bool {
    (0..3).all(|i| a[i].abs_diff(b[i]) <= OFF as u8)
}

/// What a row or a column of the background looks like all along.
struct Bands {
    colour: Vec<[u8; 3]>,
    /// A line of the grid or the edge runs along it.
    line: Vec<bool>,
    /// The first and the last one on the cutting area.
    area: [usize; 2],
}

impl Bands {
    fn outside(&self, at: usize) -> bool {
        at < self.area[0] || at > self.area[1]
    }

    /// `at(i, j)` is the pixel `j` of the band `i`; there are `n` bands of
    /// `len` pixels.
    fn of(
        n: usize,
        len: usize,
        at: impl Fn(usize, usize) -> [u8; 3],
        mat: [u8; 3],
        back: &Background,
    ) -> Option<Self> {
        let mut colour = Vec::with_capacity(n);
        let mut count: HashMap<[u8; 3], u32> = HashMap::new();
        for i in 0..n {
            count.clear();
            for j in 0..len {
                *count.entry(at(i, j)).or_default() += 1;
            }
            // The colour most of it has, of those the background can have:
            // a long line of the design is none.
            let most = count
                .iter()
                .filter(|(c, _)| back.tint(**c, OFF).is_some())
                .max_by_key(|(c, n)| (**n, **c));
            colour.push(most.map_or(mat, |(c, _)| *c));
        }
        let first = colour.iter().position(|c| *c == mat)?;
        let last = colour.iter().rposition(|c| *c == mat)?;
        // The edge is drawn on the border of the cutting area. As strong a
        // line anywhere else is one of the design.
        let border = |i: usize| i.abs_diff(first).min(i.abs_diff(last)) <= BORDER;
        for (i, c) in colour.iter_mut().enumerate() {
            if !border(i) && back.tint(*c, OFF).is_some_and(|t| t > GRID) {
                *c = mat;
            }
        }
        let margin = margin_colour(mat);
        let plain = |c: [u8; 3]| c == mat || c == margin;
        // The lines of the grid have one distance. A faint line elsewhere
        // is one of the design, too.
        let lines: Vec<usize> = (0..n)
            .filter(|i| !border(*i) && !plain(colour[*i]))
            .collect();
        for i in off_the_grid(&lines) {
            colour[i] = mat;
        }
        let line = colour.iter().map(|c| !plain(*c)).collect();
        Some(Self {
            colour,
            line,
            area: [first, last],
        })
    }
}

/// Those of the bands `lines` (in order) that are not on the grid most of
/// them make.
fn off_the_grid(lines: &[usize]) -> Vec<usize> {
    // A line of the grid lies on one band or on two next to each other.
    let touching: Vec<&[usize]> = lines.chunk_by(|a, b| a + 1 == *b).collect();
    let middle = |bands: &[usize]| (bands[0] + bands[bands.len() - 1]) as f64 / 2.0;
    let starts: Vec<f64> = touching.iter().map(|bands| middle(bands)).collect();
    if starts.len() > MAX_GRID {
        return Vec::new();
    }
    // The grid: from which line on, at which distance, most lie.
    let fits = |from: f64, step: f64, at: f64| {
        let k = (at - from) / step;
        (k - k.round()).abs() * step <= 1.1
    };
    let best = |least: f64| {
        let mut best = (0, 0.0, 1.0);
        for (a, from) in starts.iter().enumerate() {
            // The distance over many lines says it best.
            for to in &starts[a + 1..] {
                let first = to - from;
                for n in 1..=(first / least) as usize {
                    let step = first / n as f64;
                    let on = starts.iter().filter(|at| fits(*from, step, **at)).count();
                    // As many lines at a larger distance: that is the grid.
                    if (on, step) > (best.0, best.2) {
                        best = (on, *from, step);
                    }
                }
            }
        }
        best
    };
    // A small distance fits lines of the design between those of a wider
    // grid too, so it counts only where no wider one holds nearly all lines.
    let mut grid = best(WIDE_STEP);
    if grid.0 * 10 < starts.len() * 9 {
        grid = best(MIN_STEP);
    }
    let (_, from, step) = grid;
    let on = |bands: &[usize]| fits(from, step, middle(bands));
    let mut off = Vec::new();
    for bands in touching {
        if bands.len() > 2 {
            // One of the design touches one of the grid.
            off.extend(bands.iter().filter(|i| !on(&[**i])));
        } else if !on(bands) {
            off.extend(bands);
        }
    }
    off
}

/// The box of the design's lines on a picture FlatCraft drew without
/// writing it down: all that is neither mat nor margin nor grid. `None`
/// when the picture does not look like one of those.
fn find_lines(p: &Pixmap) -> Option<PixelBox> {
    let (w, h) = (p.width() as usize, p.height() as usize);
    if w as u64 * h as u64 > MAX_SEARCHED || p.pixels().iter().any(|c| c.alpha() != 255) {
        return None;
    }
    let at = |x: usize, y: usize| {
        let c = p.pixels()[y * w + x];
        [c.red(), c.green(), c.blue()]
    };
    // The mat is the most common colour that comes with its own margin.
    let mut count: HashMap<[u8; 3], usize> = HashMap::new();
    for y in 0..h {
        for x in 0..w {
            *count.entry(at(x, y)).or_default() += 1;
        }
    }
    let margins = |c: &[u8; 3]| count.get(&margin_colour(*c)).copied().unwrap_or(0);
    let (mat, _) = count
        .iter()
        .filter(|(c, n)| **n >= w + h && margin_colour(**c) != **c && margins(c) >= (w + h) / 4)
        .max_by_key(|(c, n)| (**n, **c))?;
    let mat = *mat;
    let [m, margin, line] =
        [mat, margin_colour(mat), contrast_colour(mat)].map(|c| c.map(f64::from));
    let back = Background {
        bases: [m, margin, std::array::from_fn(|i| (m[i] + margin[i]) / 2.0)],
        line,
    };
    let rows = Bands::of(h, w, |y, x| at(x, y), mat, &back)?;
    let columns = Bands::of(w, h, at, mat, &back)?;
    let mut found: Option<PixelBox> = None;
    for y in 0..h {
        for x in 0..w {
            let c = at(x, y);
            if near(c, rows.colour[y]) || near(c, columns.colour[x]) {
                continue;
            }
            // Where lines cross, and where they go on over the margin.
            let crossing = match (columns.line[x], rows.line[y]) {
                (true, true) => true,
                (true, false) => rows.outside(y),
                (false, true) => columns.outside(x),
                (false, false) => false,
            };
            if crossing && back.tint(c, OFF_CROSSING).is_some() {
                continue;
            }
            let (x, y) = (x as u32, y as u32);
            let b = found.get_or_insert([x, y, x + 1, y + 1]);
            *b = [b[0].min(x), b[1].min(y), b[2].max(x + 1), b[3].max(y + 1)];
        }
    }
    found.filter(|b| (b[2] - b[0]).min(b[3] - b[1]) > SPECK)
}

#[cfg(test)]
mod tests {
    /// The check value of CRC-32, and the chunk every PNG ends with.
    #[test]
    fn the_checksum_is_the_one_of_a_png() {
        assert_eq!(super::crc(b"123456789"), 0xCBF4_3926);
        assert_eq!(super::crc(b"IEND"), 0xAE42_6082);
    }
}
