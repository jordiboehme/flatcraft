//! Reads the sections of a DXF into layers, blocks and shapes.

use std::collections::{BTreeMap, HashMap};

use kurbo::{Affine, Point, Vec2};

use super::LeftOut;
use super::colours::Colour;
use super::lines::LineType;
use super::pairs::{NOT_A_DXF, Pair, Pairs, Place, broken, damaged};
use super::shapes::{Arc, MAX_DEGREE, Shape, Spline};
use crate::ImportError;
use crate::svg::MAX_SEGMENTS;

/// The layer things without one are on. In a block it stands for the layer
/// the block is placed on. The first name, so its number is 0.
pub(super) const LAYER_0: usize = 0;

/// The numbers of the line types that are always there.
pub(super) const WHOLE_LINE: usize = 0;
pub(super) const LINE_OF_LAYER: usize = 1;
pub(super) const LINE_OF_BLOCK: usize = 2;

/// Numbers for names, so that things keep a small number each. Upper and
/// lower case are the same.
#[derive(Debug, Clone, Default)]
struct Names(HashMap<Vec<u8>, usize>);

impl Names {
    fn number(&mut self, name: &[u8]) -> usize {
        // An old file is in the code page of the computer that wrote it.
        // Its names still match byte by byte.
        let same = match std::str::from_utf8(name) {
            Ok(name) => name.to_uppercase().into_bytes(),
            Err(_) => name.to_ascii_uppercase(),
        };
        let next = self.0.len();
        *self.0.entry(same).or_insert(next)
    }

    fn name(&self, number: usize) -> String {
        let name = self.0.iter().find(|(_, n)| **n == number);
        let name = String::from_utf8_lossy(name.map_or(b"", |(name, _)| name));
        let name = name.chars().filter(|c| !c.is_control());
        name.take(60).collect()
    }
}

#[derive(Debug, Clone, Copy)]
pub(super) struct Layer {
    pub colour: Colour,
    pub line: usize,
    pub off: bool,
    pub frozen: bool,
}

impl Layer {
    pub fn hidden(&self) -> bool {
        self.off || self.frozen
    }
}

const PLAIN_LAYER: Layer = Layer {
    colour: Colour::Layer,
    line: WHOLE_LINE,
    off: false,
    frozen: false,
};

#[derive(Debug, Clone)]
pub(super) struct Entity {
    pub layer: usize,
    pub colour: Colour,
    /// The number of its line type, and its own scale for that.
    pub line: usize,
    pub line_scale: f64,
    pub kind: Kind,
}

#[derive(Debug, Clone)]
pub(super) enum Kind {
    Shape(Shape),
    Insert(Box<Insert>),
}

/// A placed block.
#[derive(Debug, Clone)]
pub(super) struct Insert {
    pub block: usize,
    /// From the block, its base point at 0,0, to where the first copy is.
    pub place: Affine,
    pub columns: usize,
    pub rows: usize,
    /// From one column, and from one row, to the next.
    pub column: Vec2,
    pub row: Vec2,
}

/// What a block or the drawing holds.
///
/// Its entities have no limit of their own, only the size of the file: the
/// shortest one that is kept takes 26 bytes there and about 100 here. A
/// file of 50 MB with nothing else took about 560 MB. Points, which can be
/// many in one entity, are counted before they are kept.
#[derive(Debug, Clone, Default)]
pub(super) struct Parts {
    pub entities: Vec<Entity>,
    /// What is not drawn, by layer.
    pub left_out: BTreeMap<(usize, LeftOut), usize>,
}

impl Parts {
    fn leave_out(&mut self, layer: usize, what: LeftOut) {
        *self.left_out.entry((layer, what)).or_default() += 1;
    }

    /// How many entities it has, also those that are not drawn.
    fn count(&self) -> usize {
        self.entities.len() + self.left_out.values().sum::<usize>()
    }

    fn append(&mut self, mut more: Parts) {
        self.entities.append(&mut more.entities);
        for (what, times) in more.left_out {
            *self.left_out.entry(what).or_default() += times;
        }
    }
}

#[derive(Debug, Clone)]
pub(super) struct Block {
    pub base: Vec2,
    /// It is another file, which is only named here.
    pub elsewhere: bool,
    pub parts: Parts,
}

/// The least weight of a point of a spline, as a part of the largest one.
const MIN_WEIGHT: f64 = 1e-4;

/// All of a DXF that is drawn or named.
#[derive(Debug, Clone)]
pub(super) struct Contents {
    pub unit: Option<f64>,
    /// `$LTSCALE`, for the line types of the whole drawing.
    pub line_scale: f64,
    line_names: Names,
    lines: HashMap<usize, LineType>,
    layer_names: Names,
    layers: HashMap<usize, Layer>,
    block_names: Names,
    blocks: HashMap<usize, Block>,
    pub drawing: Parts,
}

impl Contents {
    fn new() -> Self {
        let mut contents = Contents {
            unit: None,
            line_scale: 1.0,
            line_names: Names::default(),
            lines: HashMap::from([(WHOLE_LINE, LineType::Whole)]),
            layer_names: Names::default(),
            layers: HashMap::new(),
            block_names: Names::default(),
            blocks: HashMap::new(),
            drawing: Parts::default(),
        };
        // In the order of their numbers.
        contents.layer_names.number(b"0");
        for name in ["CONTINUOUS", "BYLAYER", "BYBLOCK"] {
            contents.line_names.number(name.as_bytes());
        }
        contents
    }

    pub fn line(&self, number: usize) -> &LineType {
        self.lines.get(&number).unwrap_or(&LineType::Unusable)
    }

    pub fn layer(&self, number: usize) -> Layer {
        self.layers.get(&number).copied().unwrap_or(PLAIN_LAYER)
    }

    pub fn block(&self, number: usize) -> Option<&Block> {
        self.blocks.get(&number)
    }

    pub fn block_name(&self, number: usize) -> String {
        self.block_names.name(number)
    }
}

/// Millimetres in the unit with this number (`$INSUNITS`). `None` for no
/// unit, one this list does not know and those nobody cuts in (from a
/// million kilometres up): then the person is asked.
fn unit_mm(number: i64) -> Option<f64> {
    /// The US survey foot, 1200/3937 m.
    const SURVEY_FOOT: f64 = 1_200_000.0 / 3937.0;
    Some(match number {
        1 => 25.4,
        2 => 304.8,
        3 => 1_609_344.0,
        4 => 1.0,
        5 => 10.0,
        6 => 1000.0,
        7 => 1e6,
        8 => 25.4e-6,
        9 => 0.0254,
        10 => 914.4,
        11 => 1e-7,
        12 => 1e-6,
        13 => 1e-3,
        14 => 100.0,
        15 => 1e4,
        16 => 1e5,
        21 => SURVEY_FOOT,
        22 => SURVEY_FOOT / 12.0,
        23 => SURVEY_FOOT * 3.0,
        24 => SURVEY_FOOT * 5280.0,
        _ => return None,
    })
}

/// Which way a flat shape looks (group 210).
enum Side {
    /// To the viewer.
    Up,
    /// Away, so x runs the other way.
    Down,
    Tilted,
}

/// The groups of one entity.
struct Fields<'a> {
    at: Place,
    layer: usize,
    colour: Option<i64>,
    rgb: Option<i64>,
    line: usize,
    /// On a sheet of paper space, or switched off on its own.
    hidden: bool,
    name: Option<&'a [u8]>,
    /// The last value of each of the groups 10 to 79.
    numbers: [Option<f64>; 80],
    normal: [f64; 3],
}

impl Fields<'_> {
    fn or(&self, code: usize, other: f64) -> f64 {
        self.numbers[code].unwrap_or(other)
    }

    fn need(&self, code: usize) -> Result<f64, ImportError> {
        self.numbers[code].ok_or_else(|| self.not_whole())
    }

    fn need_point(&self, x: usize) -> Result<Point, ImportError> {
        Ok(Point::new(self.need(x)?, self.need(x + 10)?))
    }

    fn flags(&self) -> i64 {
        self.or(70, 0.0) as i64
    }

    fn not_whole(&self) -> ImportError {
        broken(format!("a part of what starts at {} is missing", self.at))
    }

    fn side(&self) -> Side {
        let [x, y, z] = self.normal;
        if x.hypot(y) > z.abs() * 1e-6 {
            Side::Tilted
        } else if z < 0.0 {
            Side::Down
        } else {
            Side::Up
        }
    }
}

/// Takes the first of each pair of numbers with one code and joins it with
/// the next one with the other, for shapes that list their points.
#[derive(Default)]
struct PointList {
    points: Vec<(Point, f64)>,
    x: Option<f64>,
}

impl PointList {
    /// Whether the numbers made whole points.
    fn whole(&self) -> bool {
        self.x.is_none()
    }

    fn x(&mut self, x: f64) -> bool {
        self.x.replace(x).is_none()
    }

    fn y(&mut self, y: f64) -> bool {
        match self.x.take() {
            Some(x) => {
                self.points.push((Point::new(x, y), 0.0));
                true
            }
            None => false,
        }
    }
}

struct Reader<'a> {
    pairs: Pairs<'a>,
    contents: Contents,
    /// Points kept so far, those of all splines and polylines.
    points: usize,
}

/// Reads a whole DXF.
pub(super) fn contents(bytes: &[u8]) -> Result<Contents, ImportError> {
    let mut reader = Reader {
        pairs: Pairs::new(bytes),
        contents: Contents::new(),
        points: 0,
    };
    match reader.pairs.next() {
        Ok(pair) if pair.is(0, b"SECTION") => reader.pairs.put_back(pair),
        _ => return Err(damaged(NOT_A_DXF)),
    }
    loop {
        let pair = reader.pairs.next()?;
        if pair.is(0, b"EOF") {
            return Ok(reader.contents);
        }
        if !pair.is(0, b"SECTION") {
            return Err(unexpected(&pair));
        }
        reader.section()?;
    }
}

fn unexpected(pair: &Pair) -> ImportError {
    broken(format!(
        "{} holds something that does not belong there",
        pair.at
    ))
}

fn no_fit(at: Place) -> ImportError {
    broken(format!(
        "the numbers of the curve at {at} do not fit together"
    ))
}

impl<'a> Reader<'a> {
    fn section(&mut self) -> Result<(), ImportError> {
        let name = self.pairs.next()?;
        if name.code != 2 {
            return Err(unexpected(&name));
        }
        match name.text() {
            b"HEADER" => self.header(),
            b"TABLES" => self.tables(),
            b"BLOCKS" => self.blocks(),
            b"ENTITIES" => {
                let more = self.parts(b"ENDSEC")?;
                self.contents.drawing.append(more);
                Ok(())
            }
            _ => self.skip_section(),
        }
    }

    /// The next pair of a section, `None` at its end.
    fn in_section(&mut self) -> Result<Option<Pair<'a>>, ImportError> {
        let pair = self.pairs.next()?;
        match pair.text() {
            b"ENDSEC" if pair.code == 0 => Ok(None),
            b"SECTION" | b"EOF" if pair.code == 0 => Err(unexpected(&pair)),
            _ => Ok(Some(pair)),
        }
    }

    fn skip_section(&mut self) -> Result<(), ImportError> {
        while self.in_section()?.is_some() {}
        Ok(())
    }

    fn header(&mut self) -> Result<(), ImportError> {
        let mut variable: &[u8] = b"";
        while let Some(pair) = self.in_section()? {
            match (variable, pair.code) {
                (_, 9) => variable = pair.text(),
                (b"$INSUNITS", 70) => self.contents.unit = unit_mm(pair.whole()?),
                // $CELTSCALE is not one of these: it is for lines yet to be
                // drawn, and every line has its own in group 48.
                (b"$LTSCALE", 40) => self.contents.line_scale = pair.number()?.abs(),
                _ => {}
            }
        }
        Ok(())
    }

    fn tables(&mut self) -> Result<(), ImportError> {
        while let Some(pair) = self.in_section()? {
            if pair.is(0, b"LTYPE") {
                self.line_type()?;
                continue;
            }
            if !pair.is(0, b"LAYER") {
                continue;
            }
            let f = self.fields(pair.at, false, |_, _| Ok(()))?;
            let name = f.name.ok_or_else(|| f.not_whole())?;
            let number = self.contents.layer_names.number(name);
            let layer = Layer {
                colour: Colour::new(f.colour, f.rgb),
                line: f.line,
                off: f.colour.is_some_and(|c| c < 0),
                frozen: f.flags() & 1 != 0,
            };
            // The first one with a name counts, as for blocks.
            self.contents.layers.entry(number).or_insert(layer);
        }
        Ok(())
    }

    /// A line type. A damaged one is no reason to refuse the drawing.
    fn line_type(&mut self) -> Result<(), ImportError> {
        let (mut name, mut promised, mut whole) = (None, None, true);
        let mut lengths = Vec::new();
        loop {
            let pair = self.pairs.next()?;
            match pair.code {
                0 => {
                    self.pairs.put_back(pair);
                    break;
                }
                2 => name = Some(pair.text()),
                73 => promised = pair.whole().ok(),
                49 => match pair.number() {
                    Ok(n) => lengths.push(n),
                    Err(_) => whole = false,
                },
                _ => {}
            }
        }
        let line = if whole && promised.is_none_or(|n| n == lengths.len() as i64) {
            LineType::new(&lengths)
        } else {
            LineType::Unusable
        };
        if let Some(name) = name {
            let number = self.contents.line_names.number(name);
            self.contents.lines.entry(number).or_insert(line);
        }
        Ok(())
    }

    fn blocks(&mut self) -> Result<(), ImportError> {
        while let Some(pair) = self.in_section()? {
            if !pair.is(0, b"BLOCK") {
                return Err(unexpected(&pair));
            }
            let f = self.fields(pair.at, true, |_, _| Ok(()))?;
            let name = f.name.ok_or_else(|| f.not_whole())?;
            let block = Block {
                base: Vec2::new(f.or(10, 0.0), f.or(20, 0.0)),
                elsewhere: f.flags() & (4 | 8) != 0,
                parts: self.parts(b"ENDBLK")?,
            };
            self.fields(pair.at, false, |_, _| Ok(()))?;
            // The sheets of paper space. Only what is on the open one is
            // with the drawing, marked by group 67.
            if name.to_ascii_uppercase().starts_with(b"*PAPER_SPACE") {
                let hidden = block.parts.count();
                if hidden > 0 {
                    let left_out = &mut self.contents.drawing.left_out;
                    *left_out.entry((LAYER_0, LeftOut::Hidden)).or_default() += hidden;
                }
            }
            let number = self.contents.block_names.number(name);
            // The first one with a name counts.
            self.contents.blocks.entry(number).or_insert(block);
        }
        Ok(())
    }

    /// Reads up to the next thing. With `numbers` every number is read and
    /// `each` gets the ones of groups 10 to 99 in the order of the file;
    /// without, only the flags are, because nothing else is used.
    fn fields(
        &mut self,
        at: Place,
        numbers: bool,
        mut each: impl FnMut(i32, f64) -> Result<(), ImportError>,
    ) -> Result<Fields<'a>, ImportError> {
        let mut f = Fields {
            at,
            layer: LAYER_0,
            colour: None,
            rgb: None,
            line: LINE_OF_LAYER,
            hidden: false,
            name: None,
            numbers: [None; 80],
            normal: [0.0, 0.0, 1.0],
        };
        // In what another program added for itself (group 102 with a brace)
        // and in a part of a text (group 101), the codes mean other things.
        let (mut braces, mut embedded) = (0usize, false);
        loop {
            let pair = self.pairs.next()?;
            if pair.code == 0 {
                if braces > 0 {
                    return Err(unexpected(&pair));
                }
                self.pairs.put_back(pair);
                return Ok(f);
            }
            match pair.code {
                101 => embedded = true,
                102 if pair.text().starts_with(b"{") => braces += 1,
                102 => braces = braces.saturating_sub(1),
                _ if embedded || braces > 0 => {}
                2 => f.name = Some(pair.text()),
                8 => f.layer = self.contents.layer_names.number(pair.text()),
                60 | 67 => f.hidden |= pair.whole()? != 0,
                6 if !pair.text().is_empty() => {
                    f.line = self.contents.line_names.number(pair.text());
                }
                62 => f.colour = Some(pair.whole()?),
                420 => f.rgb = Some(pair.whole()?),
                70 => f.numbers[70] = Some(pair.whole()? as f64),
                code @ (71..=79 | 90..=99) if numbers => {
                    let n = pair.whole()? as f64;
                    if code < 80 {
                        f.numbers[code as usize] = Some(n);
                    }
                    each(code, n)?;
                }
                code @ 10..=59 if numbers => {
                    let n = pair.number()?;
                    f.numbers[code as usize] = Some(n);
                    each(code, n)?;
                }
                210 if numbers => f.normal[0] = pair.number()?,
                220 if numbers => f.normal[1] = pair.number()?,
                230 if numbers => f.normal[2] = pair.number()?,
                _ => {}
            }
        }
    }

    /// The entities up to `end`.
    fn parts(&mut self, end: &[u8]) -> Result<Parts, ImportError> {
        let mut parts = Parts::default();
        loop {
            let pair = self.pairs.next()?;
            if pair.code != 0 {
                return Err(unexpected(&pair));
            }
            let at = pair.at;
            let left_out = match pair.text() {
                t if t == end => return Ok(parts),
                b"SECTION" | b"ENDSEC" | b"EOF" | b"BLOCK" | b"ENDBLK" => {
                    return Err(unexpected(&pair));
                }
                t @ (b"LINE" | b"CIRCLE" | b"ARC" | b"ELLIPSE" | b"LWPOLYLINE" | b"POLYLINE"
                | b"SPLINE" | b"INSERT") => {
                    let (f, kind) = match t {
                        b"LWPOLYLINE" => self.light_polyline(at)?,
                        b"POLYLINE" => self.polyline(at)?,
                        b"SPLINE" => self.spline(at)?,
                        _ => {
                            let f = self.fields(at, true, |_, _| Ok(()))?;
                            let kind = match t {
                                b"LINE" => line(&f),
                                b"ELLIPSE" => ellipse(&f),
                                b"INSERT" => self.insert(&f),
                                _ => round(&f, t == b"ARC"),
                            }?;
                            (f, kind)
                        }
                    };
                    match kind {
                        _ if f.hidden => parts.leave_out(f.layer, LeftOut::Hidden),
                        Ok(kind) => parts.entities.push(Entity {
                            layer: f.layer,
                            colour: Colour::new(f.colour, f.rgb),
                            line: f.line,
                            line_scale: f.or(48, 1.0).abs(),
                            kind,
                        }),
                        Err(left_out) => parts.leave_out(f.layer, left_out),
                    }
                    continue;
                }
                // The end of the texts that come with a placed block, and a
                // window on a sheet of paper space.
                b"SEQEND" | b"VIEWPORT" => None,
                b"TEXT" | b"MTEXT" | b"RTEXT" | b"ARCALIGNEDTEXT" | b"ATTRIB" | b"ATTDEF" => {
                    Some(LeftOut::Text)
                }
                b"DIMENSION"
                | b"ARC_DIMENSION"
                | b"LARGE_RADIAL_DIMENSION"
                | b"LEADER"
                | b"MULTILEADER"
                | b"MLEADER"
                | b"TOLERANCE" => Some(LeftOut::Dimension),
                b"HATCH" | b"MPOLYGON" => Some(LeftOut::Hatch),
                b"IMAGE" | b"OLEFRAME" | b"OLE2FRAME" | b"PDFUNDERLAY" | b"DWFUNDERLAY"
                | b"DGNUNDERLAY" => Some(LeftOut::Picture),
                b"3DSOLID" | b"3DFACE" | b"BODY" | b"REGION" | b"MESH" | b"SURFACE"
                | b"PLANESURFACE" | b"EXTRUDEDSURFACE" | b"LOFTEDSURFACE" | b"REVOLVEDSURFACE"
                | b"SWEPTSURFACE" | b"NURBSURFACE" => Some(LeftOut::Solid3d),
                b"POINT" => Some(LeftOut::Point),
                _ => Some(LeftOut::Other),
            };
            // In a block, only the place for a text: the text itself comes
            // with each placed block. One that is always the same (2) does
            // not.
            let place_for_text = pair.is(0, b"ATTDEF") && end == b"ENDBLK";
            let of_block = place_for_text || pair.is(0, b"ATTRIB");
            let f = self.fields(at, false, |_, _| Ok(()))?;
            let hidden = f.hidden || (of_block && f.flags() & 1 != 0);
            match left_out {
                None => {}
                Some(_) if place_for_text && f.flags() & 2 == 0 => {}
                Some(_) if hidden => parts.leave_out(f.layer, LeftOut::Hidden),
                Some(left_out) => parts.leave_out(f.layer, left_out),
            }
        }
    }

    /// Counts points before they are kept.
    fn keep(&mut self, points: usize) -> Result<(), ImportError> {
        self.points += points;
        if self.points > MAX_SEGMENTS {
            return Err(ImportError::TooManySegments);
        }
        Ok(())
    }

    fn light_polyline(&mut self, at: Place) -> Result<(Fields<'a>, Drawable), ImportError> {
        let mut list = PointList::default();
        let mut promised = None;
        let mut room = MAX_SEGMENTS - self.points;
        let f = self.fields(at, true, |code, n| {
            let fits = match code {
                10 => list.x(n),
                20 => {
                    room = room.checked_sub(1).ok_or(ImportError::TooManySegments)?;
                    list.y(n)
                }
                42 => match list.points.last_mut() {
                    Some(corner) if list.x.is_none() => {
                        corner.1 = n;
                        true
                    }
                    _ => false,
                },
                90 => promised.replace(n).is_none(),
                _ => true,
            };
            if fits { Ok(()) } else { Err(no_fit(at)) }
        })?;
        let corners = list.points.len();
        if !list.whole() || promised.is_some_and(|n| n != corners as f64) {
            return Err(f.not_whole());
        }
        self.keep(corners)?;
        let kind = flat_polyline(&f, list.points);
        Ok((f, kind))
    }

    fn polyline(&mut self, at: Place) -> Result<(Fields<'a>, Drawable), ImportError> {
        const IN_SPACE: i64 = 8;
        const NET: i64 = 16 | 64;
        /// A vertex that only guides a smoothed line.
        const GUIDE: i64 = 16;
        let f = self.fields(at, true, |_, _| Ok(()))?;
        let net = f.flags() & NET != 0;
        let mut corners = Vec::new();
        loop {
            let pair = self.pairs.next()?;
            if pair.is(0, b"SEQEND") {
                self.fields(pair.at, false, |_, _| Ok(()))?;
                break;
            }
            if !pair.is(0, b"VERTEX") {
                return Err(f.not_whole());
            }
            let v = self.fields(pair.at, !net, |_, _| Ok(()))?;
            if !net && v.flags() & GUIDE == 0 {
                self.keep(1)?;
                corners.push((v.need_point(10)?, v.or(42, 0.0)));
            }
        }
        let kind = if net {
            Err(LeftOut::Solid3d)
        } else if f.flags() & IN_SPACE != 0 {
            Ok(Kind::Shape(Shape::Polyline {
                closed: f.flags() & 1 != 0,
                corners,
            }))
        } else {
            flat_polyline(&f, corners)
        };
        Ok((f, kind))
    }

    fn spline(&mut self, at: Place) -> Result<(Fields<'a>, Drawable), ImportError> {
        let mut list = PointList::default();
        let (mut knots, mut weights): (Vec<f64>, Vec<f64>) = Default::default();
        let mut way_points = 0;
        let mut room = MAX_SEGMENTS - self.points;
        let f = self.fields(at, true, |code, n| {
            if matches!(code, 20 | 40 | 41) {
                room = room.checked_sub(1).ok_or(ImportError::TooManySegments)?;
            }
            let fits = match code {
                10 => list.x(n),
                20 => list.y(n),
                11 => {
                    way_points += 1;
                    true
                }
                40 => {
                    knots.push(n);
                    true
                }
                41 => {
                    weights.push(n);
                    true
                }
                _ => true,
            };
            if fits { Ok(()) } else { Err(no_fit(at)) }
        })?;
        let points: Vec<Point> = list.points.iter().map(|p| p.0).collect();
        self.keep(points.len() + knots.len() + weights.len())?;
        let promised = |code: usize, n: usize| f.numbers[code].is_none_or(|p| p == n as f64);
        if !list.whole()
            || !promised(72, knots.len())
            || !promised(73, points.len())
            || !promised(74, way_points)
        {
            return Err(f.not_whole());
        }
        let degree = f.or(71, 3.0);
        if points.is_empty() && way_points > 0 {
            // Every program draws its own curve through these.
            return Ok((f, Err(LeftOut::Other)));
        }
        if degree < 1.0
            || points.len() as f64 <= degree
            || knots.len() as f64 != points.len() as f64 + degree + 1.0
            || !(weights.is_empty() || weights.len() == points.len())
            || knots.windows(2).any(|k| k[0] > k[1])
        {
            return Err(no_fit(at));
        }
        let degree = degree as usize;
        if knots[degree] >= knots[points.len()] {
            return Err(no_fit(at));
        }
        // Weights far apart or below zero make curves without an end.
        let most = weights.iter().copied().fold(0.0, f64::max);
        let kind =
            if degree > MAX_DEGREE || weights.iter().any(|w| *w < most * MIN_WEIGHT || *w <= 0.0) {
                Err(LeftOut::Other)
            } else {
                Ok(Kind::Shape(Shape::Spline(Box::new(Spline {
                    degree,
                    closed: f.flags() & 1 != 0,
                    knots,
                    points,
                    weights,
                }))))
            };
        Ok((f, kind))
    }

    fn insert(&mut self, f: &Fields<'a>) -> Result<Drawable, ImportError> {
        let name = f.name.ok_or_else(|| f.not_whole())?;
        let at = f.need_point(10)?;
        let count = |code| {
            let n = f.or(code, 1.0);
            if n < 0.0 {
                return Err(f.not_whole());
            }
            // 0 stands for one, as if it was not there.
            Ok((n as usize).max(1))
        };
        let (columns, rows) = (count(70)?, count(71)?);
        let mirror = match f.side() {
            Side::Up => Affine::IDENTITY,
            Side::Down => Affine::FLIP_X,
            Side::Tilted => return Ok(Err(LeftOut::Solid3d)),
        };
        let turned = mirror * Affine::rotate(turn(f.or(50, 0.0)));
        let along = |v: Vec2| (turned * v.to_point()).to_vec2();
        let (wide, high) = (f.or(41, 1.0), f.or(42, 1.0));
        if wide == 0.0 || high == 0.0 {
            return Ok(Err(LeftOut::Other));
        }
        Ok(Ok(Kind::Insert(Box::new(Insert {
            block: self.contents.block_names.number(name),
            place: mirror
                * Affine::translate(at.to_vec2())
                * Affine::rotate(turn(f.or(50, 0.0)))
                * Affine::scale_non_uniform(wide, high),
            columns,
            rows,
            column: along(Vec2::new(f.or(44, 0.0), 0.0)),
            row: along(Vec2::new(0.0, f.or(45, 0.0))),
        }))))
    }
}

/// An entity, or what it is named as when it is not drawn.
type Drawable = Result<Kind, LeftOut>;

/// Degrees within one turn, in radians.
fn turn(degrees: f64) -> f64 {
    (degrees % 360.0).to_radians()
}

fn line(f: &Fields) -> Result<Drawable, ImportError> {
    let (a, b) = (f.need_point(10)?, f.need_point(11)?);
    Ok(Ok(Kind::Shape(Shape::Line(a, b))))
}

/// The way in radians from one angle to another, always to the left, for
/// angles that are `more` apart and `whole` for a turn. Exactly the same
/// angle is a whole turn, and so is any number of turns but for rounding. A
/// difference near zero is a short way, also over the start of the circle,
/// where the end is the smaller number: there only the same angle is a turn.
fn sweep(more: f64, whole: f64) -> f64 {
    use std::f64::consts::TAU;
    let turns = (more / whole).round();
    let rest = (more - turns * whole) / whole * TAU;
    let rounding = if more < 0.0 { 1e-9 } else { 5e-7 };
    if more == 0.0 || (turns != 0.0 && rest.abs() < rounding) {
        TAU
    } else {
        rest.rem_euclid(TAU)
    }
}

/// A circle or an arc.
fn round(f: &Fields, arc: bool) -> Result<Drawable, ImportError> {
    let (centre, r) = (f.need_point(10)?, f.need(40)?.abs());
    let (start, end) = if arc {
        (f.need(50)?, f.need(51)?)
    } else {
        (0.0, 0.0)
    };
    let x = match f.side() {
        Side::Up => 1.0,
        Side::Down => -1.0,
        Side::Tilted => return Ok(Err(LeftOut::Solid3d)),
    };
    Ok(Ok(Kind::Shape(Shape::Arc(Box::new(Arc {
        centre: Point::new(centre.x * x, centre.y),
        u: Vec2::new(r * x, 0.0),
        v: Vec2::new(0.0, r),
        start: turn(start),
        sweep: sweep(end - start, 360.0),
    })))))
}

fn ellipse(f: &Fields) -> Result<Drawable, ImportError> {
    use std::f64::consts::TAU;
    let (centre, u) = (f.need_point(10)?, f.need_point(11)?.to_vec2());
    let ratio = f.need(40)?.abs();
    let (start, end) = (f.or(41, 0.0), f.or(42, TAU));
    // Its place is not mirrored, only the way round.
    let v = match f.side() {
        Side::Up => Vec2::new(-u.y, u.x) * ratio,
        Side::Down => Vec2::new(u.y, -u.x) * ratio,
        Side::Tilted => return Ok(Err(LeftOut::Solid3d)),
    };
    Ok(Ok(Kind::Shape(Shape::Arc(Box::new(Arc {
        centre,
        u,
        v,
        start: start % TAU,
        sweep: sweep(end - start, TAU),
    })))))
}

fn flat_polyline(f: &Fields, mut corners: Vec<(Point, f64)>) -> Drawable {
    match f.side() {
        Side::Up => {}
        Side::Down => {
            for (p, bulge) in &mut corners {
                (p.x, *bulge) = (-p.x, -*bulge);
            }
        }
        Side::Tilted => return Err(LeftOut::Solid3d),
    }
    Ok(Kind::Shape(Shape::Polyline {
        corners,
        closed: f.flags() & 1 != 0,
    }))
}
