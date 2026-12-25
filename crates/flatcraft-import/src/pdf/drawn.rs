//! What page 1 of a PDF really draws, counted before the conversion.
//!
//! A part of a page (a form) can draw other parts, and those draw more:
//! ten forms that each draw the next one ten times are a tiny file and
//! ten thousand million draws. So this follows the content the way hayro
//! does, counts every draw as often as it happens, and stops at the first
//! limit. The way hayro unpacks and draws (0.10.0):
//!
//! - Every form is unpacked and followed again at each `Do`, at most
//!   [`DEPTH`] deep. A circle ends: a form is not found inside itself.
//! - A pattern is followed when something is painted with it, once for
//!   each place (its matrix), and a mask when it is used; both are drawn
//!   twice, once to try and once to write.
//! - A glyph of a Type 3 font is content too, drawn like a pattern, and
//!   each letter has a place of its own.
//!
//! Hidden layers count as drawn.

use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use hayro_svg::hayro_syntax::content::TypedIter;
use hayro_svg::hayro_syntax::content::ops::{Transform, TypedInstruction};
use hayro_svg::hayro_syntax::object::dict::keys::{
    ANNOTS, AP, AS, BBOX, CHAR_PROCS, CONTENTS, DIFFERENCES, ENCODING, F, FORM, G, IMAGE, MATRIX,
    N, RESOURCES, SMASK, SUBTYPE, TYPE3,
};
use hayro_svg::hayro_syntax::object::{
    Array, Dict, Name, Number, Object, ObjectIdentifier, Rect, Stream,
};
use hayro_svg::hayro_syntax::page::{Page, Resources};
use kurbo::Affine;

use super::unpack::unpacked_len;
use super::{Limits, image_bytes};
use crate::ImportError;

/// hayro follows forms, patterns, masks and glyphs this deep.
const DEPTH: u32 = 50;

/// `Ok` when page 1 stays within `limits`. Nothing is unpacked past them,
/// and the page's own content only after it was measured.
pub(super) fn check(page: &Page<'_>, limits: &Limits) -> Result<(), ImportError> {
    let mut d = Drawn {
        limits,
        draws: 0,
        bytes: 0,
        pictures: 0,
        unpacked: 0,
        sizes: HashMap::new(),
        contents: HashMap::new(),
        painted: HashSet::new(),
        own_places: 0,
        fonts: HashMap::new(),
    };
    let page_dict = page.raw();
    if let Some(s) = page_dict.get::<Stream<'_>>(CONTENTS) {
        d.measure_and_count(&s)?;
    } else if let Some(all) = page_dict.get::<Array<'_>>(CONTENTS) {
        for s in all.filter_iter::<Stream<'_>>() {
            d.measure_and_count(&s)?;
        }
    }
    let start = Place { depth: 0, times: 1 };
    // The page's own matrix is the same for everything on it: left out.
    let state = State::new(Affine::IDENTITY);
    d.follow(page.typed_operations(), page.resources(), state, start)?;
    let annotations = page_dict.get::<Array<'_>>(ANNOTS);
    for a in annotations.iter().flat_map(|a| a.filter_iter::<Dict<'_>>()) {
        if let Some(form) = appearance(&a) {
            // Every annotation has a place of its own.
            let state = State::new(d.own_place());
            d.form(&form, page.resources(), state, start)?;
        }
    }
    Ok(())
}

/// The content that draws an annotation (a note, a stamp, a form field).
fn appearance<'a>(annotation: &Dict<'a>) -> Option<Stream<'a>> {
    const HIDDEN_OR_NO_VIEW: u32 = 1 << 1 | 1 << 5;
    if annotation.get::<u32>(F).unwrap_or(0) & HIDDEN_OR_NO_VIEW != 0 {
        return None;
    }
    match annotation.get::<Dict<'_>>(AP)?.get::<Object<'_>>(N)? {
        Object::Stream(s) => Some(s),
        Object::Dict(states) => annotation
            .get::<Name<'_>>(AS)
            .and_then(|state| states.get::<Stream<'_>>(state))
            .or_else(|| states.get::<Stream<'_>>(b"Off")),
        _ => None,
    }
}

/// How deep content is nested, and how often hayro draws it at once.
#[derive(Clone, Copy)]
struct Place {
    depth: u32,
    times: u64,
}

impl Place {
    /// Inside a pattern, a mask or a glyph.
    fn drawn_twice(self) -> Place {
        Place {
            depth: self.depth + 1,
            times: 2,
        }
    }
}

/// The colour of a fill or a stroke, as far as it can be a pattern.
#[derive(Clone, Default)]
struct Ink<'a> {
    pattern: Option<Stream<'a>>,
    colour: Vec<u64>,
    alpha: u32,
}

/// The parts of the graphics state that change what is followed.
#[derive(Clone)]
struct State<'a> {
    ctm: Affine,
    /// The matrix at the start of the form: patterns sit in it.
    root: Affine,
    fill: Ink<'a>,
    stroke: Ink<'a>,
    font: Option<Rc<GlyphFont<'a>>>,
}

impl State<'_> {
    fn new(ctm: Affine) -> Self {
        State {
            ctm,
            root: ctm,
            fill: Ink::default(),
            stroke: Ink::default(),
            font: None,
        }
    }
}

/// A Type 3 font: its glyphs are content streams.
struct GlyphFont<'a> {
    resources: Option<Dict<'a>>,
    glyphs: HashMap<u8, Stream<'a>>,
}

impl<'a> GlyphFont<'a> {
    /// `None` for every other kind of font: its letters are outlines.
    fn new(font: &Dict<'a>) -> Option<Self> {
        if font.get::<Name<'_>>(SUBTYPE).as_deref() != Some(TYPE3) {
            return None;
        }
        let procs = font.get::<Dict<'_>>(CHAR_PROCS)?;
        let differences = font
            .get::<Dict<'_>>(ENCODING)
            .and_then(|e| e.get::<Array<'_>>(DIFFERENCES))?;
        let mut glyphs = HashMap::new();
        let mut code = 0i64;
        for o in differences.iter::<Object<'_>>() {
            match o {
                Object::Number(n) => code = n.as_i64(),
                Object::Name(name) => {
                    if let (Ok(c), Some(s)) = (u8::try_from(code), procs.get(name)) {
                        glyphs.insert(c, s);
                    }
                    code = code.saturating_add(1);
                }
                _ => {}
            }
        }
        Some(GlyphFont {
            resources: font.get(RESOURCES),
            glyphs,
        })
    }
}

fn bits(m: Affine) -> [u64; 6] {
    m.as_coeffs().map(f64::to_bits)
}

fn numbers(all: &[Number]) -> Vec<u64> {
    all.iter().map(|n| n.as_f64().to_bits()).collect()
}

/// A pattern at one place, in one colour: hayro draws it once.
type Painted = (ObjectIdentifier, [u64; 6], [u64; 6], Vec<u64>, u32);

struct Drawn<'a, 'l> {
    limits: &'l Limits,
    /// Forms, patterns, masks, glyphs and pictures drawn.
    draws: u64,
    /// The content followed, in unpacked bytes.
    bytes: u64,
    /// The pictures drawn, in unpacked bytes.
    pictures: u64,
    /// The content streams used, each counted once, in unpacked bytes.
    unpacked: usize,
    sizes: HashMap<ObjectIdentifier, usize>,
    contents: HashMap<ObjectIdentifier, Rc<[u8]>>,
    painted: HashSet<Painted>,
    /// How many places were made up for glyphs and annotations.
    own_places: u64,
    fonts: HashMap<ObjectIdentifier, Option<Rc<GlyphFont<'a>>>>,
}

impl<'a> Drawn<'a, '_> {
    /// A matrix nothing else has.
    fn own_place(&mut self) -> Affine {
        self.own_places += 1;
        Affine::translate((self.own_places as f64, 0.5))
    }

    /// The unpacked size of `s`, within what is left for the whole page.
    fn measure(&mut self, s: &Stream<'a>) -> Result<usize, ImportError> {
        if let Some(size) = self.sizes.get(&s.obj_id()) {
            return Ok(*size);
        }
        let left = self.limits.unpacked - self.unpacked;
        let size = unpacked_len(s, left).map_err(|_| ImportError::PdfUnpacksTooLarge)?;
        self.unpacked += size;
        self.sizes.insert(s.obj_id(), size);
        Ok(size)
    }

    fn measure_and_count(&mut self, s: &Stream<'a>) -> Result<(), ImportError> {
        let size = self.measure(s)?;
        self.count(1, size as u64)
    }

    fn count(&mut self, times: u64, bytes: u64) -> Result<(), ImportError> {
        self.draws = self.draws.saturating_add(times);
        self.bytes = self.bytes.saturating_add(times.saturating_mul(bytes));
        if self.draws > self.limits.draws || self.bytes > self.limits.drawn {
            return Err(ImportError::PdfDrawsTooMuch);
        }
        Ok(())
    }

    /// The content of `s`, measured first and counted as drawn; `None`
    /// when hayro cannot unpack it and so draws nothing.
    fn content(&mut self, s: &Stream<'a>, times: u64) -> Result<Option<Rc<[u8]>>, ImportError> {
        let size = self.measure(s)?;
        self.count(times, size as u64)?;
        if let Some(data) = self.contents.get(&s.obj_id()) {
            return Ok(Some(Rc::clone(data)));
        }
        let Ok(data) = s.decoded_data() else {
            return Ok(None);
        };
        let data: Rc<[u8]> = data.into();
        self.contents.insert(s.obj_id(), Rc::clone(&data));
        Ok(Some(data))
    }

    /// A form drawn with `Do`, by an annotation, or as a mask.
    fn form(
        &mut self,
        s: &Stream<'a>,
        parent: &Resources<'a>,
        mut state: State<'a>,
        at: Place,
    ) -> Result<(), ImportError> {
        if at.depth >= DEPTH {
            return self.measure(s).and_then(|n| self.count(at.times, n as u64));
        }
        let Some(data) = self.content(s, at.times)? else {
            return Ok(());
        };
        state.ctm *= s
            .dict()
            .get::<[f64; 6]>(MATRIX)
            .map_or(Affine::IDENTITY, Affine::new);
        state.root = state.ctm;
        let own = s.dict().get::<Dict<'_>>(RESOURCES).map(Resources::new);
        let inside = Place {
            depth: at.depth + 1,
            ..at
        };
        self.follow(
            TypedIter::new(&data),
            own.as_ref().unwrap_or(parent),
            state,
            inside,
        )
    }

    /// Something painted with `ink` at the matrix `ctm`.
    fn paint(
        &mut self,
        ink: &Ink<'a>,
        ctm: Affine,
        root: Affine,
        at: Place,
    ) -> Result<(), ImportError> {
        let Some(s) = &ink.pattern else {
            return Ok(());
        };
        let once = (
            s.obj_id(),
            bits(ctm),
            bits(root),
            ink.colour.clone(),
            ink.alpha,
        );
        let at = at.drawn_twice();
        if at.depth > DEPTH || !self.painted.insert(once) {
            return Ok(());
        }
        let Some(data) = self.content(s, at.times)? else {
            return Ok(());
        };
        let corner = s
            .dict()
            .get::<Rect>(BBOX)
            .map_or((0.0, 0.0), |b| (-b.x0, -b.y0));
        let resources = Resources::new(s.dict().get(RESOURCES).unwrap_or_default());
        self.follow(
            TypedIter::new(&data),
            &resources,
            State::new(Affine::translate(corner)),
            at,
        )
    }

    /// The letters of `text`. Each has a place of its own, so a pattern is
    /// drawn again for each.
    fn text(
        &mut self,
        text: &[u8],
        resources: &Resources<'a>,
        state: &State<'a>,
        at: Place,
    ) -> Result<(), ImportError> {
        let Some(font) = &state.font else {
            if state.fill.pattern.is_some() || state.stroke.pattern.is_some() {
                for _ in text {
                    let place = self.own_place();
                    self.paint(&state.fill, place, state.root, at)?;
                    self.paint(&state.stroke, place, state.root, at)?;
                }
            }
            return Ok(());
        };
        let at = at.drawn_twice();
        for code in text {
            let Some(s) = font.glyphs.get(code).filter(|_| at.depth <= DEPTH) else {
                continue;
            };
            let Some(data) = self.content(s, at.times)? else {
                continue;
            };
            let own = s
                .dict()
                .get::<Dict<'_>>(RESOURCES)
                .or_else(|| font.resources.clone())
                .map(Resources::new);
            let place = self.own_place();
            let inside = State {
                ctm: place,
                root: place,
                font: None,
                ..state.clone()
            };
            self.follow(
                TypedIter::new(&data),
                own.as_ref().unwrap_or(resources),
                inside,
                at,
            )?;
        }
        Ok(())
    }

    /// The font `dict` when its letters are content.
    fn font(&mut self, dict: &Dict<'a>) -> Option<Rc<GlyphFont<'a>>> {
        let read = || GlyphFont::new(dict).map(Rc::new);
        match dict.obj_id() {
            Some(id) => self.fonts.entry(id).or_insert_with(read).clone(),
            None => read(),
        }
    }

    /// A picture `Do` draws, with its mask, or one written in the content.
    fn picture(&mut self, dict: &Dict<'_>, at: Place) -> Result<(), ImportError> {
        let mask = dict.get::<Stream<'_>>(SMASK);
        let bytes = image_bytes(dict) + mask.map_or(0, |m| image_bytes(m.dict()));
        self.pictures = self.pictures.saturating_add(bytes.saturating_mul(at.times));
        if self.pictures > self.limits.pictures {
            return Err(ImportError::PdfDrawsTooMuch);
        }
        self.count(at.times, 0)
    }

    /// Follows the content `ops`.
    fn follow(
        &mut self,
        mut ops: TypedIter<'_>,
        resources: &Resources<'a>,
        mut state: State<'a>,
        at: Place,
    ) -> Result<(), ImportError> {
        use TypedInstruction as Op;
        let mut saved: Vec<State<'a>> = Vec::new();
        while let Some(op) = ops.next() {
            let (mut fill, mut stroke) = (false, false);
            match op {
                Op::SaveState(_) => saved.push(state.clone()),
                Op::RestoreState(_) => {
                    if let Some(s) = saved.pop() {
                        state = s;
                    }
                }
                Op::Transform(Transform(a, b, c, d, e, f)) => {
                    state.ctm *= Affine::new([a, b, c, d, e, f].map(|n| n.as_f64()));
                }
                Op::XObject(x) => {
                    if let Some(s) = resources.get_x_object(x.0) {
                        match s.dict().get::<Name<'_>>(SUBTYPE).as_deref() {
                            Some(FORM) => self.form(&s, resources, state.clone(), at)?,
                            Some(IMAGE) => {
                                self.picture(s.dict(), at)?;
                                fill = true;
                            }
                            _ => {}
                        }
                    }
                }
                Op::InlineImage(i) => {
                    if image_bytes(i.0.dict()) > self.limits.image {
                        return Err(ImportError::PdfImageTooLarge);
                    }
                    self.picture(i.0.dict(), at)?;
                    fill = true;
                }
                Op::SetGraphicsState(g) => {
                    let Some(gs) = resources.get_ext_g_state(g.0) else {
                        continue;
                    };
                    if let Some(a) = gs.get::<f32>(b"ca") {
                        state.fill.alpha = a.to_bits();
                    }
                    if let Some(a) = gs.get::<f32>(b"CA") {
                        state.stroke.alpha = a.to_bits();
                    }
                    let mask = gs.get::<Dict<'_>>(SMASK);
                    if let Some(group) = mask.and_then(|m| m.get::<Stream<'_>>(G)) {
                        let at = at.drawn_twice();
                        self.form(&group, resources, State::new(state.ctm), at)?;
                    }
                }
                Op::NonStrokeColorNamed(n) => {
                    state.fill.colour = numbers(&n.0);
                    state.fill.pattern = pattern(resources, n.1);
                }
                Op::StrokeColorNamed(n) => {
                    state.stroke.colour = numbers(&n.0);
                    state.stroke.pattern = pattern(resources, n.1);
                }
                Op::NonStrokeColor(_)
                | Op::NonStrokeColorDeviceGray(_)
                | Op::NonStrokeColorDeviceRgb(_)
                | Op::NonStrokeColorCmyk(_) => state.fill.pattern = None,
                Op::StrokeColor(_)
                | Op::StrokeColorDeviceGray(_)
                | Op::StrokeColorDeviceRgb(_)
                | Op::StrokeColorCmyk(_) => state.stroke.pattern = None,
                Op::FillPathEvenOdd(_)
                | Op::FillPathNonZero(_)
                | Op::FillPathNonZeroCompatibility(_) => fill = true,
                Op::StrokePath(_) | Op::CloseAndStrokePath(_) => stroke = true,
                Op::FillAndStrokeEvenOdd(_)
                | Op::FillAndStrokeNonZero(_)
                | Op::CloseFillAndStrokeEvenOdd(_)
                | Op::CloseFillAndStrokeNonZero(_) => (fill, stroke) = (true, true),
                Op::TextFont(t) => {
                    state.font = resources.get_font(t.0).and_then(|f| self.font(&f));
                }
                Op::ShowText(t) => self.text(t.0.as_bytes(), resources, &state, at)?,
                Op::NextLineAndShowText(t) => self.text(t.0.as_bytes(), resources, &state, at)?,
                Op::ShowTextWithParameters(t) => {
                    self.text(t.2.as_bytes(), resources, &state, at)?;
                }
                Op::ShowTexts(t) => {
                    for o in t.0.iter::<Object<'_>>() {
                        if let Object::String(s) = o {
                            self.text(s.as_bytes(), resources, &state, at)?;
                        }
                    }
                }
                _ => {}
            }
            if fill {
                self.paint(&state.fill, state.ctm, state.root, at)?;
            }
            if stroke {
                self.paint(&state.stroke, state.ctm, state.root, at)?;
            }
        }
        Ok(())
    }
}

/// The tiling pattern `name`. A shading is no content.
fn pattern<'a>(resources: &Resources<'a>, name: Option<&Name<'_>>) -> Option<Stream<'a>> {
    resources.get_pattern(name?)?.into_stream()
}
