//! What a page of a PDF really draws, counted before the conversion.
//!
//! A part of a page (a form) can draw other parts, and those draw more:
//! ten forms that each draw the next one ten times are a tiny file and
//! ten thousand million draws. So this follows the content the way hayro
//! does, counts every draw as often as it happens, and stops at the first
//! limit. The way hayro unpacks and draws (0.10.0):
//!
//! - Every form is unpacked and followed again at each `Do`, at most
//!   [`DEPTH`] deep. A circle ends: a form is not found inside itself.
//! - A pattern is followed when something is painted with it, and a mask
//!   when it is used, each once for each place (its matrix, and the clip of
//!   a mask). How deep a pattern is counts from where its colour was set.
//! - A glyph of a Type 3 font is content too, and each letter has a place
//!   of its own. A glyph that is only a shape (`d1`) is painted with the
//!   colours of the text, whatever colours it sets.
//!
//! hayro takes a pattern, a mask and a glyph twice, once to find what they
//! need and once to write them. That is a factor of two at most and is not
//! counted. Hidden layers count as drawn.
//!
//! - Every letter of any font counts as a draw, one for each byte of the
//!   text. hayro keeps all letters of a text before it draws them, also
//!   spaces and invisible ones.
//!
//! Gradients that become pictures are measured in `gradients.rs`.
//!
//! Not measured: the streams hayro unpacks when it opens the file, the
//! outlines of fonts (a line around a letter copies its outline), colour
//! profiles, functions and the parts of a shading. A picture packed as
//! JPEG, JPEG 2000, JBIG2 or fax counts by the width and height in its
//! dictionary. A JPEG or JPEG 2000 picture has a size of its own too, and
//! hayro unpacks it at that one: a picture that is larger than its
//! dictionary says is not stopped here. So this stops the known ways to
//! hang the app or fill its memory, not every one.

use std::cell::{Cell, RefCell};
use std::collections::{HashMap, HashSet};
use std::rc::Rc;

use hayro_svg::hayro_syntax::content::TypedIter;
use hayro_svg::hayro_syntax::content::ops::{Transform, TypedInstruction};
use hayro_svg::hayro_syntax::object::dict::keys::{
    ANNOTS, AP, AS, BBOX, CHAR_PROCS, COLORSPACE, CONTENTS, CS, DEVICE_N, DIFFERENCES, ENCODING, F,
    FONT, FORM, G, GROUP, IMAGE, MASK, MATRIX, N, PAINT_TYPE, RESOURCES, SMASK, SUBTYPE, TYPE3,
};
use hayro_svg::hayro_syntax::object::{Array, Dict, Name, Number, Object, Rect, Stream};
use hayro_svg::hayro_syntax::page::{Page, Resources};
use kurbo::Affine;

use super::unpack::unpacked_len;
use super::{Limits, image_bytes};
use crate::ImportError;

/// hayro follows forms, patterns, masks and glyphs this deep.
const DEPTH: u32 = 50;

/// `Ok` when `page` stays within `limits`; it is number `number` of the
/// file, from 0. Nothing is unpacked past them, and the page's own content
/// only after it was measured. Gives whether the page uses gradients.
pub(super) fn check(page: &Page<'_>, number: usize, limits: &Limits) -> Result<bool, ImportError> {
    let mut d = Drawn {
        limits,
        page: number,
        total: Cost::default(),
        tried: Cost::default(),
        unpacked: 0,
        sizes: HashMap::new(),
        contents: HashMap::new(),
        painted: HashSet::new(),
        masks: HashSet::new(),
        ids: 0,
        open_saves: 0,
        clip_waits: false,
        picture_sizes: HashMap::new(),
        fonts: HashMap::new(),
        gradients: false,
    };
    let page_dict = page.raw();
    if let Some(s) = page_dict.get::<Stream<'_>>(CONTENTS) {
        d.measure_and_count(&s)?;
    } else if let Some(all) = page_dict.get::<Array<'_>>(CONTENTS) {
        for s in all.filter_iter::<Stream<'_>>() {
            d.measure_and_count(&s)?;
        }
    }
    // The page's own matrix is the same for everything on it: left out.
    let state = d.state(Affine::IDENTITY);
    d.follow(page.typed_operations(), page.resources(), state, 0)?;
    let annotations = page_dict.get::<Array<'_>>(ANNOTS);
    for a in annotations.iter().flat_map(|a| a.filter_iter::<Dict<'_>>()) {
        if let Some(form) = appearance(&a) {
            // Every annotation has a place of its own.
            let place = d.own_place();
            let state = d.state(place);
            d.form(&form, page.resources(), state, 0)?;
        }
    }
    Ok(d.gradients)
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

/// The colour of a fill or a stroke, as far as it can be a pattern.
#[derive(Clone)]
struct Ink<'a> {
    pattern: Option<Tile<'a>>,
    space: Space,
    alpha: u32,
}

impl Default for Ink<'_> {
    fn default() -> Self {
        Ink {
            pattern: None,
            space: Space::default(),
            alpha: OPAQUE,
        }
    }
}

const OPAQUE: u32 = 1f32.to_bits();

/// A colour space: its name, and the dictionary that says what it means.
type Space = (Option<Key>, Vec<u8>);

/// A tiling pattern as it was when the colour was set.
#[derive(Clone)]
struct Tile<'a> {
    stream: Stream<'a>,
    /// The colour of a pattern without colours of its own.
    colour: Vec<u64>,
    space: Space,
    /// hayro follows the pattern from here, however deep it is painted.
    depth: u32,
}

impl Tile<'_> {
    fn id(&self) -> (Key, u32) {
        (key(self.stream.dict()), self.depth)
    }
}

/// The colours a letter that is only a shape is painted with, and the
/// matrix their patterns sit in.
struct Shape<'a> {
    fill: Ink<'a>,
    stroke: Ink<'a>,
    root: Affine,
}

/// The parts of the graphics state that change what is followed.
#[derive(Clone)]
struct State<'a> {
    ctm: Affine,
    /// The matrix at the start of the form: patterns sit in it.
    root: Affine,
    /// Another number after every clip, and in every part.
    clip: u64,
    fill: Ink<'a>,
    stroke: Ink<'a>,
    /// Set inside a letter that is only a shape: `fill` and `stroke` do not
    /// count there.
    shape: Option<Rc<Shape<'a>>>,
    font: Option<Rc<GlyphFont<'a>>>,
    /// Text is added to the clip when it is shown (`Tr` 4 to 7).
    clip_mode: bool,
    /// Text was added to the clip: it counts from the next `ET` on.
    text_clips: bool,
}

impl<'a> State<'a> {
    /// What fills and strokes are painted with, and where patterns sit.
    fn inks(&self) -> (&Ink<'a>, &Ink<'a>, Affine) {
        match &self.shape {
            Some(s) => (&s.fill, &s.stroke, s.root),
            None => (&self.fill, &self.stroke, self.root),
        }
    }
}

/// A Type 3 font: its glyphs are content streams.
struct GlyphFont<'a> {
    resources: Option<Dict<'a>>,
    /// The letters named in `Differences`; `None` when the font has no
    /// drawing of that name.
    glyphs: HashMap<u8, Option<Stream<'a>>>,
    /// Every drawing: which one another letter shows is not known here.
    all: Vec<Stream<'a>>,
    /// What the drawing that takes the most takes, for each way to show it.
    heaviest: RefCell<HashMap<Shown, Cost>>,
    /// That is being found out: a letter that shows its own font comes here
    /// again.
    asked: Cell<bool>,
}

/// All that changes what a letter of a font takes.
#[derive(PartialEq, Eq, Hash)]
struct Shown {
    /// The patterns of the fill and the stroke: of the text, and those set
    /// in the content. They differ inside a letter that is a shape.
    patterns: [Option<(Key, u32)>; 4],
    depth: u32,
    /// The resources a letter without its own finds things in.
    resources: Option<[Key; 5]>,
}

impl Shown {
    fn new(font: &GlyphFont<'_>, resources: &Resources<'_>, state: &State<'_>, depth: u32) -> Self {
        let (fill, stroke, _) = state.inks();
        let r = resources;
        let inherited = [
            &r.ext_g_states,
            &r.fonts,
            &r.color_spaces,
            &r.x_objects,
            &r.patterns,
        ];
        Shown {
            patterns: [fill, stroke, &state.fill, &state.stroke]
                .map(|ink| ink.pattern.as_ref().map(Tile::id)),
            depth,
            resources: font.resources.is_none().then(|| inherited.map(key)),
        }
    }
}

/// What was drawn: how often, and the bytes of content and of pictures.
#[derive(Clone, Copy, Default)]
struct Cost {
    draws: u64,
    /// How many of the draws are letters.
    letters: u64,
    bytes: u64,
    pictures: u64,
}

impl<'a> GlyphFont<'a> {
    /// `None` for every other kind of font: its letters are outlines.
    fn new(font: &Dict<'a>) -> Option<Self> {
        if font.get::<Name<'_>>(SUBTYPE).as_deref() != Some(TYPE3) {
            return None;
        }
        let procs = font.get::<Dict<'_>>(CHAR_PROCS)?;
        // By the text of the name, as hayro does it: it has one text for
        // all names that are not UTF-8.
        let mut named: HashMap<String, Stream<'a>> = HashMap::new();
        for k in procs.keys() {
            if let Some(s) = procs.get(k.as_ref()) {
                named.insert(k.as_str().to_string(), s);
            }
        }
        let differences = font
            .get::<Dict<'_>>(ENCODING)
            .and_then(|e| e.get::<Array<'_>>(DIFFERENCES));
        let mut glyphs = HashMap::new();
        let mut code = 0i64;
        for o in differences.iter().flat_map(|d| d.iter::<Object<'_>>()) {
            match o {
                Object::Number(n) => code = n.as_i64(),
                Object::Name(name) => {
                    if let Ok(c) = u8::try_from(code) {
                        glyphs.insert(c, named.get(name.as_str()).cloned());
                    }
                    code = code.saturating_add(1);
                }
                _ => {}
            }
        }
        Some(GlyphFont {
            resources: font.get(RESOURCES),
            glyphs,
            all: named.into_values().collect(),
            heaviest: RefCell::default(),
            asked: Cell::new(false),
        })
    }
}

fn bits(m: Affine) -> [u64; 6] {
    m.as_coeffs().map(f64::to_bits)
}

fn numbers(all: &[Number]) -> Vec<u64> {
    all.iter().map(|n| n.as_f64().to_bits()).collect()
}

/// Where the text of a dictionary is in the file: one dictionary, one key.
/// The object number is no key, a dictionary written inside another object
/// has the number of that object.
type Key = (usize, usize);

fn key(dict: &Dict<'_>) -> Key {
    let data = dict.data();
    (data.as_ptr() as usize, data.len())
}

/// A pattern at one place, in one colour: hayro draws it once.
#[derive(PartialEq, Eq, Hash)]
struct Painted {
    tile: (Key, u32),
    colour: Vec<u64>,
    space: Space,
    alpha: u32,
    place: [u64; 6],
    root: [u64; 6],
    /// The stencil it is seen through: hayro counts its size to the place.
    stencil: Option<Key>,
}

struct Drawn<'a, 'l> {
    limits: &'l Limits,
    /// The number of the page, for the errors.
    page: usize,
    /// Forms, patterns, masks, glyphs and pictures drawn, the content
    /// followed and the pictures, both in unpacked bytes.
    total: Cost,
    /// What was followed only to find the heaviest letters. It costs time
    /// too, so the limits hold for it as well.
    tried: Cost,
    /// The content streams used, each counted once, in unpacked bytes.
    unpacked: usize,
    sizes: HashMap<Key, usize>,
    /// Never emptied: a [`Key`] of a picture in the content stays its own.
    contents: HashMap<Key, Rc<[u8]>>,
    painted: HashSet<Painted>,
    /// The masks used, each with its matrix and clip.
    masks: HashSet<(Key, [u64; 6], u64)>,
    /// The last number given to a place or a clip.
    ids: u64,
    /// The saves of the graphics state that are open now.
    open_saves: usize,
    /// After `W`: the clip counts from the end of the next path on, and
    /// that can be one in a form.
    clip_waits: bool,
    /// What the streams of the pictures unpack to.
    picture_sizes: HashMap<(Key, u64), u64>,
    fonts: HashMap<Key, Option<Rc<GlyphFont<'a>>>>,
    /// A gradient was drawn or set as a colour.
    gradients: bool,
}

impl<'a> Drawn<'a, '_> {
    /// A matrix nothing else has.
    fn own_place(&mut self) -> Affine {
        Affine::translate((self.id() as f64, 0.5))
    }

    fn id(&mut self) -> u64 {
        self.ids += 1;
        self.ids
    }

    fn state(&mut self, ctm: Affine) -> State<'a> {
        State {
            ctm,
            root: ctm,
            clip: self.id(),
            fill: Ink::default(),
            stroke: Ink::default(),
            shape: None,
            font: None,
            clip_mode: false,
            text_clips: false,
        }
    }

    fn draws_too_much(&self) -> ImportError {
        ImportError::PdfDrawsTooMuch { page: self.page }
    }

    /// The unpacked size of `s`, within what is left for the whole page.
    fn measure(&mut self, s: &Stream<'a>) -> Result<usize, ImportError> {
        if let Some(size) = self.sizes.get(&key(s.dict())) {
            return Ok(*size);
        }
        let left = self.limits.unpacked - self.unpacked;
        let size = unpacked_len(s, left)
            .map_err(|_| ImportError::PdfUnpacksTooLarge { page: self.page })?;
        self.unpacked += size;
        self.sizes.insert(key(s.dict()), size);
        Ok(size)
    }

    fn measure_and_count(&mut self, s: &Stream<'a>) -> Result<(), ImportError> {
        let size = self.measure(s)?;
        self.count(size as u64)
    }

    /// One more draw, of `bytes` of content.
    fn count(&mut self, bytes: u64) -> Result<(), ImportError> {
        self.add(Cost {
            draws: 1,
            bytes,
            ..Cost::default()
        })
    }

    fn add(&mut self, more: Cost) -> Result<(), ImportError> {
        let t = &mut self.total;
        t.draws = t.draws.saturating_add(more.draws);
        t.letters = t.letters.saturating_add(more.letters);
        t.bytes = t.bytes.saturating_add(more.bytes);
        t.pictures = t.pictures.saturating_add(more.pictures);
        if t.pictures > self.limits.pictures {
            return Err(ImportError::PdfPicturesTooLarge { page: self.page });
        }
        // What takes the most is named.
        if t.draws > self.limits.draws && t.letters > t.draws / 2 {
            return Err(ImportError::PdfTooManyLetters { page: self.page });
        }
        if t.draws > self.limits.draws || t.bytes > self.limits.drawn {
            return Err(self.draws_too_much());
        }
        Ok(())
    }

    /// The content of `s`, measured first and counted as drawn; `None`
    /// when hayro cannot unpack it and so draws nothing.
    fn content(&mut self, s: &Stream<'a>) -> Result<Option<Rc<[u8]>>, ImportError> {
        let size = self.measure(s)?;
        self.count(size as u64)?;
        if let Some(data) = self.contents.get(&key(s.dict())) {
            return Ok(Some(Rc::clone(data)));
        }
        let Ok(data) = s.decoded_data() else {
            return Ok(None);
        };
        let data: Rc<[u8]> = data.into();
        self.contents.insert(key(s.dict()), Rc::clone(&data));
        Ok(Some(data))
    }

    /// A form drawn with `Do`, by an annotation, or as a mask.
    fn form(
        &mut self,
        s: &Stream<'a>,
        parent: &Resources<'a>,
        mut state: State<'a>,
        depth: u32,
    ) -> Result<(), ImportError> {
        if depth >= DEPTH {
            return self.measure(s).and_then(|n| self.count(n as u64));
        }
        let Some(data) = self.content(s)? else {
            return Ok(());
        };
        state.ctm *= s
            .dict()
            .get::<[f64; 6]>(MATRIX)
            .map_or(Affine::IDENTITY, Affine::new);
        state.root = state.ctm;
        state.clip = self.id();
        if s.dict().get::<Dict<'_>>(GROUP).is_some() {
            // hayro gives the group its opacity as a whole.
            state.fill.alpha = OPAQUE;
            state.stroke.alpha = OPAQUE;
        }
        let own = s.dict().get::<Dict<'_>>(RESOURCES).map(Resources::new);
        self.follow(
            TypedIter::new(&data),
            own.as_ref().unwrap_or(parent),
            state,
            depth + 1,
        )
    }

    /// Something painted with `ink` at the matrix `place`, for a stencil
    /// (a picture that is only a shape) with the [`Key`] of it.
    fn paint(
        &mut self,
        ink: &Ink<'a>,
        place: Affine,
        root: Affine,
        stencil: Option<Key>,
    ) -> Result<(), ImportError> {
        let Some(tile) = &ink.pattern else {
            return Ok(());
        };
        let (s, depth) = (&tile.stream, tile.depth);
        let once = Painted {
            tile: tile.id(),
            colour: tile.colour.clone(),
            space: tile.space.clone(),
            alpha: ink.alpha,
            place: bits(place),
            root: bits(root),
            stencil,
        };
        if depth >= DEPTH || !self.painted.insert(once) {
            return Ok(());
        }
        let Some(data) = self.content(s)? else {
            return Ok(());
        };
        let corner = s
            .dict()
            .get::<Rect>(BBOX)
            .map_or((0.0, 0.0), |b| (-b.x0, -b.y0));
        let resources = Resources::new(s.dict().get(RESOURCES).unwrap_or_default());
        let state = self.state(Affine::translate(corner));
        let waits = std::mem::take(&mut self.clip_waits);
        self.follow(TypedIter::new(&data), &resources, state, depth + 1)?;
        self.clip_waits = waits;
        Ok(())
    }

    /// Letters without a drawing of their own: hayro keeps each of them.
    fn letters(&mut self, number: usize) -> Result<(), ImportError> {
        self.add(Cost {
            draws: number as u64,
            letters: number as u64,
            ..Cost::default()
        })
    }

    /// The letters of `text`. Each has a place of its own, so a pattern is
    /// drawn again for each.
    fn text(
        &mut self,
        text: &[u8],
        resources: &Resources<'a>,
        state: &State<'a>,
        depth: u32,
    ) -> Result<(), ImportError> {
        let Some(font) = &state.font else {
            self.letters(text.len())?;
            let (fill, stroke, root) = state.inks();
            if fill.pattern.is_some() {
                for _ in text {
                    let place = self.own_place();
                    self.paint(fill, place, root, None)?;
                }
            }
            // A stroke has the place of the text.
            return self.paint(stroke, state.ctm, root, None);
        };
        if depth >= DEPTH {
            return self.letters(text.len());
        }
        for code in text {
            match font.glyphs.get(code) {
                Some(Some(s)) => self.glyph(s, font, resources, state, depth)?,
                Some(None) => self.letters(1)?,
                None => self.heaviest_glyph(font, resources, state, depth)?,
            }
        }
        Ok(())
    }

    fn glyph(
        &mut self,
        s: &Stream<'a>,
        font: &GlyphFont<'a>,
        resources: &Resources<'a>,
        state: &State<'a>,
        depth: u32,
    ) -> Result<(), ImportError> {
        let Some(data) = self.content(s)? else {
            return Ok(());
        };
        let own = s
            .dict()
            .get::<Dict<'_>>(RESOURCES)
            .or_else(|| font.resources.clone())
            .map(Resources::new);
        let place = self.own_place();
        let shape = is_shape(TypedIter::new(&data)).then(|| {
            let (fill, stroke, root) = state.inks();
            Rc::new(Shape {
                fill: fill.clone(),
                stroke: stroke.clone(),
                root,
            })
        });
        let inside = State {
            ctm: place,
            root: place,
            shape,
            font: None,
            clip_mode: false,
            text_clips: false,
            ..state.clone()
        };
        let waits = std::mem::take(&mut self.clip_waits);
        let letters = self.total.letters;
        self.follow(
            TypedIter::new(&data),
            own.as_ref().unwrap_or(resources),
            inside,
            depth + 1,
        )?;
        self.clip_waits = waits;
        // One letter, whatever its drawing has: letters in there are parts
        // that repeat.
        self.total.letters = letters.saturating_add(1);
        Ok(())
    }

    /// A letter whose drawing is not known: it counts as the one of the
    /// font that takes the most. Each is followed once to find that out,
    /// and again where it can take another amount.
    fn heaviest_glyph(
        &mut self,
        font: &GlyphFont<'a>,
        resources: &Resources<'a>,
        state: &State<'a>,
        depth: u32,
    ) -> Result<(), ImportError> {
        if font.asked.get() {
            return Err(self.draws_too_much());
        }
        let shown = Shown::new(font, resources, state, depth);
        let known = font.heaviest.borrow().get(&shown).copied();
        if let Some(cost) = known {
            return self.add(cost);
        }
        font.asked.set(true);
        let before = self.total;
        let mut most = Cost::default();
        for s in &font.all {
            self.glyph(s, font, resources, state, depth)?;
            let t = std::mem::replace(&mut self.total, before);
            let draws = t.draws.saturating_sub(before.draws);
            let bytes = t.bytes - before.bytes;
            most.draws = most.draws.max(draws);
            most.letters = most.letters.max(t.letters.saturating_sub(before.letters));
            most.bytes = most.bytes.max(bytes);
            most.pictures = most.pictures.max(t.pictures - before.pictures);
            self.tried.draws = self.tried.draws.saturating_add(draws);
            self.tried.bytes = self.tried.bytes.saturating_add(bytes);
            if self.tried.draws > self.limits.draws || self.tried.bytes > self.limits.drawn {
                return Err(self.draws_too_much());
            }
        }
        font.asked.set(false);
        font.heaviest.borrow_mut().insert(shown, most);
        self.add(most)
    }

    /// The font `dict` when its letters are content.
    fn font(&mut self, dict: &Dict<'a>) -> Option<Rc<GlyphFont<'a>>> {
        let read = || GlyphFont::new(dict).map(Rc::new);
        self.fonts.entry(key(dict)).or_insert_with(read).clone()
    }

    /// A picture `Do` draws, with its mask, or one written in the content.
    fn picture(&mut self, s: &Stream<'_>, resources: &Resources<'a>) -> Result<(), ImportError> {
        let mut pictures = self.picture_size(s, colours(s.dict(), resources))?;
        for name in [SMASK, MASK] {
            if let Some(mask) = s.dict().get::<Stream<'_>>(name) {
                pictures = pictures.saturating_add(self.picture_size(&mask, 1)?);
            }
        }
        self.add(Cost {
            draws: 1,
            pictures,
            ..Cost::default()
        })
    }

    /// What one picture takes: its pixels, or its stream when that unpacks
    /// to more. hayro unpacks the whole stream, whatever size it says, and
    /// keeps a byte for each of the `colours` of a pixel.
    fn picture_size(&mut self, s: &Stream<'_>, colours: u64) -> Result<u64, ImportError> {
        let which = (key(s.dict()), colours);
        if let Some(size) = self.picture_sizes.get(&which) {
            return Ok(*size);
        }
        let most = usize::try_from(self.limits.image).unwrap_or(usize::MAX);
        let unpacked = unpacked_len(s, most).map_err(|_| ImportError::PdfImageTooLarge)?;
        let size = image_bytes(s.dict(), colours).max(unpacked as u64);
        if size > self.limits.image {
            return Err(ImportError::PdfImageTooLarge);
        }
        self.picture_sizes.insert(which, size);
        Ok(size)
    }

    /// Follows the content `ops`.
    fn follow(
        &mut self,
        mut ops: TypedIter<'_>,
        resources: &Resources<'a>,
        mut state: State<'a>,
        depth: u32,
    ) -> Result<(), ImportError> {
        use TypedInstruction as Op;
        let mut saved: Vec<State<'a>> = Vec::new();
        while let Some(op) = ops.next() {
            let (mut fill, mut stroke, mut path_ends) = (false, false, false);
            let mut stencil = None;
            match op {
                Op::SaveState(_) => {
                    self.open_saves += 1;
                    if self.open_saves > self.limits.saves {
                        return Err(self.draws_too_much());
                    }
                    saved.push(state.clone());
                }
                Op::RestoreState(_) => {
                    if let Some(s) = saved.pop() {
                        self.open_saves -= 1;
                        state = s;
                    }
                }
                Op::Transform(Transform(a, b, c, d, e, f)) => {
                    state.ctm *= Affine::new([a, b, c, d, e, f].map(|n| n.as_f64()));
                }
                Op::XObject(x) => {
                    if let Some(s) = resources.get_x_object(x.0) {
                        match s.dict().get::<Name<'_>>(SUBTYPE).as_deref() {
                            Some(FORM) => self.form(&s, resources, state.clone(), depth)?,
                            Some(IMAGE) => {
                                self.picture(&s, resources)?;
                                (fill, stencil) = (true, Some(key(s.dict())));
                            }
                            _ => {}
                        }
                    }
                }
                Op::InlineImage(i) => {
                    self.picture(i.0, resources)?;
                    (fill, stencil) = (true, Some(key(i.0.dict())));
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
                    // Without a size the old font stays.
                    if let Some(a) = gs.get::<Array<'_>>(FONT)
                        && let mut parts = a.iter::<Object<'_>>()
                        && let Some(f) = parts.next().and_then(Object::into_dict)
                        && parts.next().and_then(Object::into_number).is_some()
                    {
                        state.font = self.font(&f);
                    }
                    if let Some(mask) = gs.get::<Dict<'_>>(SMASK)
                        && let Some(group) = mask.get::<Stream<'_>>(G)
                        && self.masks.insert((key(&mask), bits(state.ctm), state.clip))
                    {
                        let inside = self.state(state.ctm);
                        let waits = std::mem::take(&mut self.clip_waits);
                        self.form(&group, resources, inside, depth + 1)?;
                        self.clip_waits = waits;
                    }
                }
                Op::NonStrokeColorNamed(n) => {
                    state.fill.pattern = self.tile(resources, n.1, &n.0, &state.fill, depth);
                }
                Op::StrokeColorNamed(n) => {
                    state.stroke.pattern = self.tile(resources, n.1, &n.0, &state.stroke, depth);
                }
                Op::ColorSpaceNonStroke(c) => state.fill.space = space(resources, c.0),
                Op::ColorSpaceStroke(c) => state.stroke.space = space(resources, c.0),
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
                | Op::FillPathNonZeroCompatibility(_) => (fill, path_ends) = (true, true),
                Op::StrokePath(_) | Op::CloseAndStrokePath(_) => {
                    (stroke, path_ends) = (true, true);
                }
                Op::FillAndStrokeEvenOdd(_)
                | Op::FillAndStrokeNonZero(_)
                | Op::CloseFillAndStrokeEvenOdd(_)
                | Op::CloseFillAndStrokeNonZero(_) => {
                    (fill, stroke, path_ends) = (true, true, true);
                }
                Op::EndPath(_) => path_ends = true,
                // A shape paints it with the colour of the text.
                Op::Shading(_) => {
                    self.gradients = true;
                    fill = state.shape.is_some();
                }
                Op::TextFont(t) => {
                    state.font = resources.get_font(t.0).and_then(|f| self.font(&f));
                }
                Op::ShowText(t) => {
                    state.text_clips |= state.clip_mode;
                    self.text(t.0.as_bytes(), resources, &state, depth)?;
                }
                Op::NextLineAndShowText(t) => {
                    state.text_clips |= state.clip_mode;
                    self.text(t.0.as_bytes(), resources, &state, depth)?;
                }
                Op::ShowTextWithParameters(t) => {
                    state.text_clips |= state.clip_mode;
                    self.text(t.2.as_bytes(), resources, &state, depth)?;
                }
                Op::ShowTexts(t) => {
                    state.text_clips |= state.clip_mode;
                    for o in t.0.iter::<Object<'_>>() {
                        if let Object::String(s) = o {
                            self.text(s.as_bytes(), resources, &state, depth)?;
                        }
                    }
                }
                Op::TextRenderingMode(m) => {
                    state.clip_mode = (4..=7).contains(&m.0.as_i64());
                }
                Op::EndText(_) => {
                    if std::mem::take(&mut state.text_clips) {
                        state.clip = self.id();
                    }
                }
                Op::ClipNonZero(_) | Op::ClipEvenOdd(_) => self.clip_waits = true,
                _ => {}
            }
            let (fill_ink, stroke_ink, root) = state.inks();
            if fill {
                self.paint(fill_ink, state.ctm, root, stencil)?;
            }
            if stroke {
                self.paint(stroke_ink, state.ctm, root, None)?;
            }
            if path_ends && std::mem::take(&mut self.clip_waits) {
                state.clip = self.id();
            }
        }
        self.open_saves -= saved.len();
        self.clip_waits = false;
        Ok(())
    }

    /// The tiling pattern `name`, set as the colour of `ink`. A gradient is
    /// no content, it is only noted.
    fn tile(
        &mut self,
        resources: &Resources<'a>,
        name: Option<&Name<'_>>,
        colour: &[Number],
        ink: &Ink<'a>,
        depth: u32,
    ) -> Option<Tile<'a>> {
        let stream = match resources.get_pattern(name?)? {
            Object::Stream(stream) => stream,
            _ => {
                self.gradients = true;
                return None;
            }
        };
        // One with colours of its own takes neither from outside: hayro draws
        // it once for all of them.
        let own_colours = stream.dict().get::<u8>(PAINT_TYPE) == Some(1);
        let (colour, space) = match own_colours {
            true => Default::default(),
            false => (numbers(colour), ink.space.clone()),
        };
        Some(Tile {
            stream,
            colour,
            space,
            depth,
        })
    }
}

fn space(resources: &Resources<'_>, name: &Name<'_>) -> Space {
    let own = resources.get_color_space(name).is_some();
    let place = own.then(|| key(&resources.color_spaces));
    (place, name.as_ref().to_vec())
}

/// How many colours a pixel of the picture `dict` has, when they are more
/// than the four of a printer: only `DeviceN` has them. Its colour space is
/// written in it or has a name in the resources.
fn colours(dict: &Dict<'_>, resources: &Resources<'_>) -> u64 {
    let many = |space: Object<'_>| {
        let mut parts = space.into_array()?.flex_iter();
        let kind = parts.next::<Name<'_>>()?;
        let names = (*kind == *DEVICE_N).then(|| parts.next::<Array<'_>>())??;
        Some(names.raw_iter().count() as u64)
    };
    let space = dict.get(CS).or_else(|| dict.get(COLORSPACE));
    match space {
        Some(Object::Name(name)) => resources.get_color_space(&name).and_then(many),
        Some(space) => many(space),
        None => None,
    }
    .unwrap_or(1)
}

/// Whether the drawing of a letter is only a shape: the first of `d0` and
/// `d1` says it, and one without them is a shape.
fn is_shape(mut ops: TypedIter<'_>) -> bool {
    while let Some(op) = ops.next() {
        match op {
            TypedInstruction::ShapeGlyph(_) => return true,
            TypedInstruction::ColorGlyph(_) => return false,
            _ => {}
        }
    }
    true
}
