//! DXF import: an own reader for the parts of a drawing that can be cut,
//! written from the public description of the format. It turns them into an
//! SVG for the SVG import.
//!
//! Everything that is not drawn is counted in [`Drawing::left_out`], also
//! what the drawing itself hides. Only blocks that are placed nowhere are
//! not. The width of a line is not looked at: every line is a thin one.

use std::collections::BTreeMap;

use kurbo::{Affine, Vec2};

use crate::ImportError;
use crate::svg::{MAX_INPUT_BYTES, MAX_SEGMENTS};

mod colours;
mod entities;
mod join;
mod lines;
mod pairs;
mod shapes;

pub use colours::closest_number;
use colours::{BLACK, Colour, Rgb};
use entities::{
    Contents, Entity, Insert, Kind, LAYER_0, LINE_OF_BLOCK, LINE_OF_LAYER, Layer, Parts, WHOLE_LINE,
};
pub use join::join_ends;
use pairs::damaged;
use shapes::{Extent, Look, Pen, Room, Shape, UNITS_PER_MM};

/// The most levels of blocks in blocks.
pub const MAX_DEPTH: usize = 50;

/// The largest width and height of a drawing, as for the page of a PDF. The
/// SVG import counts in numbers of about seven digits, so beyond this a
/// drawing would not be exact to 0.01 mm.
pub const MAX_SIZE_MM: f64 = crate::pdf::MAX_PAGE_MM;

/// Millimetres in an inch, the larger of the two units a person is asked
/// about when the file names none.
const INCH: f64 = 25.4;

/// The most work the parts of a drawing may be, with every copy of a block
/// and what is hidden or left out in it: 1 for a line, about 1 for each
/// point of a polyline or a common spline. [`MAX_SEGMENTS`] does not see
/// blocks that draw nothing, so this one ends those. It is larger, so other
/// files meet that one first.
const MAX_WORK: usize = 4 * MAX_SEGMENTS;

/// A part of a drawing that FlatCraft does not cut.
#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum LeftOut {
    Text,
    Dimension,
    Hatch,
    Picture,
    Solid3d,
    Point,
    /// What the drawing itself hides: on a layer that is off or frozen,
    /// switched off on its own, or on a sheet of paper space. A placed
    /// block that is hidden as a whole is one part.
    Hidden,
    /// Endless lines, filled areas and all kinds FlatCraft does not
    /// know. Also a part that draws nothing (a line without a length), a
    /// block that is not in the file and a spline that only has points it
    /// goes through.
    Other,
}

/// A DXF drawing that has been read and checked.
#[derive(Debug, Clone)]
pub struct Drawing {
    /// Millimetres in one unit of the drawing. `None` when the file does not
    /// say, then the person has to.
    pub unit: Option<f64>,
    /// Width and height of all that is drawn, in units of the drawing. Both
    /// are 0 when nothing is.
    pub size: [f64; 2],
    /// What is not drawn and how often, in the order of [`LeftOut`], each
    /// kind at most once.
    pub left_out: Vec<(LeftOut, usize)>,
    contents: Contents,
    /// The upper left corner of all that is drawn, y counted downwards.
    corner: Vec2,
}

/// Reads a text or binary DXF. Damaged files and those over the limits are
/// refused as a whole. What is accepted passes
/// [`import_svg`](crate::svg::import_svg) as the SVG of
/// [`Drawing::svg`], in its own unit or, when it names none, in mm and in
/// inches.
pub fn read(bytes: &[u8]) -> Result<Drawing, ImportError> {
    if bytes.len() > MAX_INPUT_BYTES {
        return Err(ImportError::TooLarge);
    }
    crate::on_a_large_stack("dxf-read", || {
        let contents = entities::contents(bytes)?;
        let units = match contents.unit {
            Some(mm) => vec![mm],
            None => vec![1.0, INCH],
        };
        let finest = units.iter().copied().fold(0.0, f64::max);
        let mut measure = Measure {
            tolerance: 0.1 / (finest * UNITS_PER_MM),
            extent: Extent::new(MAX_SEGMENTS),
            left_out: BTreeMap::new(),
        };
        walk(&contents, FLIP, &mut measure)?;
        let all = measure.extent.all.unwrap_or_default();
        let size = [all.width(), all.height()];
        if size.iter().any(|side| side * units[0] > MAX_SIZE_MM) {
            let size_mm = size.map(|side| side * units[0]);
            return Err(ImportError::DxfTooLarge { size_mm });
        }
        let drawing = Drawing {
            unit: contents.unit,
            size,
            left_out: measure.left_out.into_iter().collect(),
            corner: all.origin().to_vec2(),
            contents,
        };
        for mm in units {
            drawing.write(Room(MAX_INPUT_BYTES), mm)?;
        }
        Ok(drawing)
    })
}

/// In a DXF y goes up, on the mat it goes down.
const FLIP: Affine = Affine::FLIP_Y;

impl Drawing {
    /// The drawing as an SVG with its true size, one unit being
    /// `mm_per_unit`, its upper left corner at 0,0. Every line and curve of
    /// the file is one path with its colour.
    ///
    /// An error only for a unit [`read`] has not tried, with which it is
    /// over the limits.
    pub fn svg(&self, mm_per_unit: f64) -> Result<String, ImportError> {
        self.write(String::new(), mm_per_unit)
    }

    fn write<W: std::fmt::Write>(&self, out: W, mm_per_unit: f64) -> Result<W, ImportError> {
        let to = Affine::scale(mm_per_unit * UNITS_PER_MM) * Affine::translate(-self.corner) * FLIP;
        let mut pen = Pen::new(out, self.size, mm_per_unit)?;
        walk(&self.contents, to, &mut pen)?;
        pen.finish()
    }
}

/// What is done with every part of a drawing.
trait Visit {
    fn shape(&mut self, shape: &Shape, to: Affine, look: Look) -> Result<(), ImportError>;
    fn left_out(&mut self, what: LeftOut, times: usize);
}

struct Measure {
    tolerance: f64,
    extent: Extent,
    left_out: BTreeMap<LeftOut, usize>,
}

impl Visit for Measure {
    fn shape(&mut self, shape: &Shape, to: Affine, _: Look) -> Result<(), ImportError> {
        if !self.extent.add(shape, to, self.tolerance)? {
            self.left_out(LeftOut::Other, 1);
        }
        Ok(())
    }

    fn left_out(&mut self, what: LeftOut, times: usize) {
        let n = self.left_out.entry(what).or_default();
        *n = n.saturating_add(times);
    }
}

impl<W: std::fmt::Write> Visit for Pen<W> {
    fn shape(&mut self, shape: &Shape, to: Affine, look: Look) -> Result<(), ImportError> {
        self.add(shape, to, look)
    }

    fn left_out(&mut self, _: LeftOut, _: usize) {}
}

/// Where the parts of a block are placed and what they take from there.
#[derive(Clone, Copy)]
struct Placed {
    to: Affine,
    /// The layer, the colour and the line type of the placed block.
    layer: usize,
    colour: Rgb,
    line: usize,
}

/// The colour of `entity` on `layer`, with what it takes from its block.
fn colour(entity: &Entity, layer: Layer, placed: Placed) -> Rgb {
    match (entity.colour, layer.colour) {
        (Colour::Own(rgb), _) | (Colour::Layer, Colour::Own(rgb)) => rgb,
        (Colour::Block, _) => placed.colour,
        (Colour::Layer, _) => BLACK,
    }
}

/// The same for the number of its line type.
fn line(entity: &Entity, layer: Layer, placed: Placed) -> usize {
    match (entity.line, layer.line) {
        (LINE_OF_BLOCK, _) => placed.line,
        (LINE_OF_LAYER, LINE_OF_LAYER | LINE_OF_BLOCK) => WHOLE_LINE,
        (LINE_OF_LAYER, line) | (line, _) => line,
    }
}

struct Walk<'a, V> {
    contents: &'a Contents,
    visit: &'a mut V,
    /// The blocks it is in, the outermost first.
    open: Vec<usize>,
    work: usize,
}

/// Shows `visit` everything that is drawn and everything left out.
fn walk<V: Visit>(contents: &Contents, to: Affine, visit: &mut V) -> Result<(), ImportError> {
    let mut walk = Walk {
        contents,
        visit,
        open: Vec::new(),
        work: MAX_WORK,
    };
    let top = Placed {
        to,
        layer: LAYER_0,
        colour: BLACK,
        line: WHOLE_LINE,
    };
    walk.parts(&contents.drawing, top)
}

impl<V: Visit> Walk<'_, V> {
    fn work(&mut self, more: usize) -> Result<(), ImportError> {
        let left = self.work.checked_sub(more);
        self.work = left.ok_or(ImportError::TooManySegments)?;
        Ok(())
    }

    /// The layer a part of a block is on: layer 0 stands for that of the
    /// placed block.
    fn layer(&self, own: usize, placed: Placed) -> (usize, Layer) {
        let number = if own == LAYER_0 { placed.layer } else { own };
        (number, self.contents.layer(number))
    }

    fn parts(&mut self, parts: &Parts, placed: Placed) -> Result<(), ImportError> {
        self.work(1 + parts.left_out.len())?;
        for ((layer, what), times) in &parts.left_out {
            let hidden = self.layer(*layer, placed).1.hidden();
            let what = if hidden { LeftOut::Hidden } else { *what };
            self.visit.left_out(what, *times);
        }
        for entity in &parts.entities {
            let (number, layer) = self.layer(entity.layer, placed);
            let own = Placed {
                to: placed.to,
                layer: number,
                colour: colour(entity, layer, placed),
                line: line(entity, layer, placed),
            };
            match &entity.kind {
                Kind::Shape(shape) => {
                    self.work(shape.weight())?;
                    if layer.hidden() {
                        self.visit.left_out(LeftOut::Hidden, 1);
                        continue;
                    }
                    let contents = self.contents;
                    // As AutoCAD does it, the size of a placed block changes
                    // its dashes not at all.
                    let look = Look {
                        colour: own.colour,
                        line: contents.line(own.line),
                        line_scale: contents.line_scale * entity.line_scale,
                    };
                    self.visit.shape(shape, own.to, look)?;
                }
                Kind::Insert(insert) => {
                    self.work(1)?;
                    // A layer that is only off hides what lies on it, not
                    // the parts of the block that are on other layers.
                    if layer.frozen {
                        self.visit.left_out(LeftOut::Hidden, 1);
                    } else {
                        self.insert(insert, own, layer.off)?;
                    }
                }
            }
        }
        Ok(())
    }

    fn insert(&mut self, insert: &Insert, placed: Placed, off: bool) -> Result<(), ImportError> {
        let contents = self.contents;
        let block = contents.block(insert.block).filter(|b| !b.elsewhere);
        let Some(block) = block else {
            let what = if off { LeftOut::Hidden } else { LeftOut::Other };
            self.visit.left_out(what, 1);
            return Ok(());
        };
        if self.open.contains(&insert.block) {
            return Err(damaged(format!(
                "the block \"{}\" is placed inside itself",
                contents.block_name(insert.block)
            )));
        }
        if self.open.len() == MAX_DEPTH {
            return Err(damaged(format!(
                "it has blocks in blocks over more than {MAX_DEPTH} levels"
            )));
        }
        // Before the first copy: a block with nothing in it is a copy too.
        if insert.columns.saturating_mul(insert.rows) > self.work {
            return Err(ImportError::TooManySegments);
        }
        self.open.push(insert.block);
        let inside = insert.place * Affine::translate(-block.base);
        for row in 0..insert.rows {
            for column in 0..insert.columns {
                let step = insert.column * column as f64 + insert.row * row as f64;
                let to = placed.to * Affine::translate(step) * inside;
                self.parts(&block.parts, Placed { to, ..placed })?;
            }
        }
        self.open.pop();
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Counts the lines it is shown.
    #[derive(Default)]
    struct Count(usize);

    impl Visit for Count {
        fn shape(&mut self, _: &Shape, _: Affine, _: Look) -> Result<(), ImportError> {
            self.0 += 1;
            Ok(())
        }

        fn left_out(&mut self, _: LeftOut, _: usize) {}
    }

    /// The lines seen before `blocks` with a placed "A" are refused.
    fn seen(blocks: &str) -> usize {
        let text = format!(
            "0 SECTION,2 BLOCKS,{blocks},0 ENDSEC,0 SECTION,2 ENTITIES,\
             0 INSERT,2 A,10 0,20 0,70 50,71 50,0 ENDSEC,0 EOF"
        );
        let text = text.replace([',', ' '], "\n");
        let contents = entities::contents(text.as_bytes()).unwrap();
        let mut count = Count::default();
        walk(&contents, FLIP, &mut count).unwrap_err();
        count.0
    }

    /// A block in itself is found on the way down, before any copy.
    #[test]
    fn a_block_in_itself_is_found_at_once() {
        let line = "0 LINE,10 0,20 0,11 1,21 1";
        let holds = |name: &str| format!("{line},0 INSERT,2 {name},10 0,20 0,70 50,71 50");
        let block = |name: &str, holds: &str| format!("0 BLOCK,2 {name},{holds},0 ENDBLK");
        assert_eq!(seen(&block("A", &holds("A"))), 1);
        let blocks = [
            block("A", &holds("B")),
            block("B", &holds("C")),
            block("C", &holds("A")),
        ];
        assert_eq!(seen(&blocks.join(",")), 3);
    }

    /// Copies beyond the limit are refused before the first one.
    #[test]
    fn too_many_copies_are_refused_before_the_first() {
        let block = "0 BLOCK,2 A,0 LINE,10 0,20 0,11 1,21 1,\
                     0 INSERT,2 B,10 0,20 0,70 99999,71 99999,0 ENDBLK,\
                     0 BLOCK,2 B,0 LINE,10 0,20 0,11 1,21 1,0 ENDBLK";
        assert_eq!(seen(block), 1);
    }
}
