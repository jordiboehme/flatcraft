//! The gradients of a page that become pictures.
//!
//! SVG knows gradients along a line and between circles. hayro (0.10.0)
//! draws every other one as a picture with a pixel for each point of the
//! shape it fills, also where that lies outside the page, and has no limit
//! for it. So this follows the page the way hayro-svg does, but only
//! measures those pictures.
//!
//! It follows a page as often as the conversion does, so [`super::drawn`]
//! has to say first that the page does not draw too much.

use std::collections::HashSet;

use hayro_svg::hayro_interpret::encode::{EncodedShadingType, texture_dimensions};
use hayro_svg::hayro_interpret::font::{Glyph, GlyphRun};
use hayro_svg::hayro_interpret::pattern::{Pattern, ShadingPattern};
use hayro_svg::hayro_interpret::{
    BlendMode, CacheKey, ClipPath, Context, Device, DrawMode, DrawProps, FillRule, Image,
    ImageDrawProps, InterpreterCache, InterpreterSettings, LumaData, Paint, SoftMask, TransformExt,
    interpret_page,
};
use hayro_svg::hayro_syntax::page::Page;
use kurbo::{Affine, BezPath, Rect, Shape};

use super::Limits;
use crate::ImportError;

/// What hayro takes for a pixel of such a picture: four numbers of 4 bytes
/// to draw it, and 4 bytes for the picture.
const PIXEL_BYTES: u64 = 20;

/// How far a gradient of the SVG may be from the one of the PDF: the value
/// of hayro-svg, so that both take the same ones for pictures.
const TOLERANCE: f32 = 0.01;

/// `Ok` when the gradients of `page` that become pictures stay within the
/// limits for pictures; it is number `number` of the file, from 0.
pub(super) fn check(page: &Page<'_>, number: usize, limits: &Limits) -> Result<(), ImportError> {
    let (w, h) = page.render_dimensions();
    let cache = InterpreterCache::new();
    let mut context = Context::new(
        page.initial_transform(true).to_kurbo(),
        Rect::new(0.0, 0.0, f64::from(w), f64::from(h)),
        &cache,
        page.xref(),
        InterpreterSettings::default(),
    );
    let mut all = Gradients {
        limits,
        page: number,
        bytes: 0,
        seen: HashSet::new(),
        refused: None,
    };
    interpret_page(page, &mut context, &mut all);
    all.refused.map_or(Ok(()), Err)
}

struct Gradients<'l> {
    limits: &'l Limits,
    /// The number of the page, for the errors.
    page: usize,
    /// What all pictures so far take.
    bytes: u64,
    /// What hayro-svg keeps and does not draw again.
    seen: HashSet<Seen>,
    /// The first limit that was passed. Nothing is followed after it.
    refused: Option<ImportError>,
}

#[derive(PartialEq, Eq, Hash)]
enum Seen {
    /// A gradient over a box.
    Gradient(u128, [u64; 4]),
    /// A pattern that repeats, at one place.
    Tile(u128, u128),
    /// A letter that is a drawing: itself, both its places and its paint.
    Letter([u128; 4]),
    Mask(u128),
}

impl Gradients<'_> {
    /// Something is painted with `paint` that has the box `shape`, placed
    /// by `to`.
    fn paint<'a>(
        &mut self,
        paint: &Paint<'a>,
        shape: impl FnOnce() -> Rect,
        to: Affine,
        mode: &DrawMode,
    ) {
        let Paint::Pattern(pattern) = paint else {
            return;
        };
        if self.refused.is_some() || matches!(mode, DrawMode::Invisible) {
            return;
        }
        match pattern.as_ref() {
            Pattern::Shading(gradient) => {
                let mut shape = shape();
                if let DrawMode::Stroke(line) | DrawMode::FillAndStroke(_, line) = mode {
                    let width = f64::from(line.line_width);
                    shape = shape.inflate(width, width);
                }
                self.gradient(gradient, (to * shape.to_path(0.0)).bounding_box());
            }
            Pattern::Tiling(tile) => {
                let place = to.inverse().cache_key();
                if self.seen.insert(Seen::Tile(tile.cache_key(), place)) {
                    tile.interpret(self, Affine::translate((-tile.bbox.x0, -tile.bbox.y0)));
                }
            }
        }
    }

    fn gradient(&mut self, gradient: &ShadingPattern, over: Rect) {
        let place = [over.x0, over.y0, over.x1, over.y1].map(f64::to_bits);
        if !self
            .seen
            .insert(Seen::Gradient(gradient.cache_key(), place))
        {
            return;
        }
        let encoded = gradient.encode();
        if let EncodedShadingType::RadialAxial(plain) = &encoded.shading_type
            && plain.as_svg_gradient(&encoded, TOLERANCE).is_some()
        {
            return;
        }
        let (w, h) = texture_dimensions(over, 1.0);
        let pixels = u64::from(w).saturating_mul(u64::from(h));
        let bytes = pixels.saturating_mul(PIXEL_BYTES);
        self.bytes = self.bytes.saturating_add(bytes);
        if bytes > self.limits.image {
            self.refused = Some(ImportError::PdfImageTooLarge);
        } else if self.bytes > self.limits.pictures {
            self.refused = Some(ImportError::PdfPicturesTooLarge { page: self.page });
        }
    }

    fn mask<'a>(&mut self, mask: Option<SoftMask<'a>>) {
        if let Some(mask) = mask
            && self.refused.is_none()
            && self.seen.insert(Seen::Mask(mask.cache_key()))
        {
            mask.interpret(self);
        }
    }
}

impl<'a> Device<'a> for Gradients<'_> {
    fn draw_path(&mut self, path: &BezPath, props: DrawProps<'a>, mode: &DrawMode) {
        self.mask(props.soft_mask);
        self.paint(&props.paint, || path.bounding_box(), props.transform, mode);
    }

    fn draw_rect(&mut self, rect: &Rect, props: DrawProps<'a>, mode: &DrawMode) {
        self.mask(props.soft_mask);
        self.paint(&props.paint, || *rect, props.transform, mode);
    }

    fn draw_glyph_run(&mut self, run: &GlyphRun<'_, 'a>, props: DrawProps<'a>, mode: &DrawMode) {
        self.mask(props.soft_mask.clone());
        if matches!(mode, DrawMode::Invisible) {
            return;
        }
        for letter in run.glyphs() {
            if self.refused.is_some() {
                return;
            }
            let at = letter.transform();
            match &**letter {
                Glyph::Outline(outline) => {
                    // For a line around a letter hayro-svg takes the box of
                    // the letter in its own size, not in that of the text.
                    let to = match mode {
                        DrawMode::Fill(_) => props.transform * at,
                        _ => props.transform,
                    };
                    self.paint(&props.paint, || outline.outline().bounding_box(), to, mode);
                }
                Glyph::Type3(drawing) => {
                    let which = [
                        drawing.cache_key(),
                        props.transform.cache_key(),
                        at.cache_key(),
                        props.paint.cache_key(),
                    ];
                    if self.seen.insert(Seen::Letter(which)) {
                        drawing.interpret(self, props.transform, at, &props.paint);
                    }
                }
            }
        }
    }

    fn draw_image(&mut self, image: Image<'a, '_>, props: ImageDrawProps<'a>) {
        self.mask(props.soft_mask);
        // A picture that is only a shape is filled with the paint.
        if let Image::Stencil(shape) = image
            && self.refused.is_none()
        {
            let fill = |s: LumaData, paint: &Paint<'a>| {
                let (x, y) = s.scale_factors;
                let to = props.transform * Affine::scale_non_uniform(x.into(), y.into());
                let all = Rect::new(0.0, 0.0, s.width.into(), s.height.into());
                self.paint(paint, || all, to, &DrawMode::Fill(FillRule::NonZero));
            };
            shape.with_stencil(fill, None);
        }
    }

    fn push_transparency_group(
        &mut self,
        _: f32,
        mask: Option<SoftMask<'a>>,
        _: BlendMode,
        _: bool,
        _: bool,
    ) {
        self.mask(mask);
    }

    fn push_clip_path(&mut self, _: &ClipPath) {}
    fn pop_clip(&mut self) {}
    fn pop_transparency_group(&mut self) {}
}
