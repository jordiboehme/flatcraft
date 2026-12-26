//! The test pattern as an object: its source, geometry and frame made
//! from its [`TestPattern`], and what a pattern always is (true size, the
//! right way round, every line cut on its own).

use std::sync::Arc;

use flatcraft_core::document::{
    CutMode, CutOptions, KeepMode, Object, ObjectId, Source, StrokeMode,
};
use flatcraft_core::test_pattern::TestPattern;
use flatcraft_core::transform::Transform;
use kurbo::{Point, Rect};

use super::PATTERN_NAME;
use super::layout::{Layout, import, pattern_svg};

/// The name of a pattern's source.
pub const SOURCE_NAME: &str = "test-pattern.svg";

/// Makes `o` the pattern `p`: its `test_pattern`, its SVG source, its
/// geometry and its frame (the page, `0,0,w,h`). The page's top-left stays
/// where it was on the mat ([`Object::set_geometry_anchored`]). It also
/// sets what a pattern always is: the cut mode All lines with no override
/// of strokes or threshold, scale 1, rotation 0, no mirror and no link
/// group. Everything else (overcut, keep mode, name, visibility, cut on or
/// off, position) stays. Returns the layout.
pub fn build(o: &mut Object, p: TestPattern) -> Layout {
    let (svg, layout) = pattern_svg(&p);
    let geometry = import(&svg);
    o.cut.mode = CutMode::AllLines;
    o.cut.strokes = StrokeMode::Auto;
    o.cut.auto_threshold_mm = None;
    o.transform.scale_x = 1.0;
    o.transform.scale_y = 1.0;
    o.transform.rotation_deg = 0.0;
    o.transform.mirror = false;
    o.link_group = None;
    o.source = Source::Svg {
        name: SOURCE_NAME.into(),
        bytes: Arc::from(svg.into_bytes()),
    };
    o.test_pattern = Some(p);
    o.set_geometry_anchored(geometry, Rect::new(0.0, 0.0, layout.page.x, layout.page.y));
    layout
}

/// A new pattern object `id`, named [`PATTERN_NAME`], with its page's
/// top-left at `top_left` on the mat (mm, the grid's 0,0, y down).
pub fn new_object(id: ObjectId, p: TestPattern, top_left: Point) -> Object {
    let mut o = Object {
        id,
        name: PATTERN_NAME.into(),
        source: Source::Svg {
            name: SOURCE_NAME.into(),
            bytes: Arc::from(Vec::new()),
        },
        // With no frame and no geometry yet, the anchor is the local 0,0,
        // placed at `center_mm`: the page's top-left lands there.
        transform: Transform {
            center_mm: top_left,
            ..Transform::default()
        },
        visible: true,
        step: flatcraft_core::document::StepId(1),
        projection: None,
        cut_enabled: true,
        cut_alone: false,
        cut: CutOptions::default(),
        keep: KeepMode::Pieces,
        link: None,
        geometry: Arc::default(),
        local_bounds: Rect::ZERO,
        frame: Rect::ZERO,
        link_group: None,
        parent: None,
        test_pattern: None,
        offset: None,
        text: None,
        bridge: None,
        shapes: None,
        basic_shape: None,
        line_style: flatcraft_core::line_style::LineStyle::Cut,
        line_styles: Default::default(),
        handwriting: None,
    };
    build(&mut o, p);
    o
}
