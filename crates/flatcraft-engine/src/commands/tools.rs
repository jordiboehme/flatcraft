//! Tools: the test pattern, the test shape, the blade offset test series
//! and document previews.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flatcraft_core::test_pattern::{
    LADDER_AVAILABLE, PatternSize, PatternTest, Preset, TestPattern,
};
use kurbo::Point;
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::{
    PresetParam, add_svg, check_pattern_size, default_ladder, pattern_reply, pattern_tests,
    refuse_ladder, size_param,
};
use super::project::{CheckedTarget, write_target};
use super::{command, cutting_area, object_mut};
use crate::patterns;
use crate::preview::{MAX_PX, MIN_PX, PreviewKind, render_png};
use crate::session::{CommandError, Origin, Session};

// ---------------------------------------------------------------- tools.test_patterns

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestPatternsParams {
    /// The tests to start with: quick_check (default), everything or force_only. tests wins over it.
    #[schemars(with = "Option<PresetParam>")]
    pub preset: Option<Preset>,
    /// The tests by key, instead of a preset: peel, offset, details, mirror, ruler_x, ruler_y, tips, overcut_pair, circles, s_curve (force_ladder waits for Steps).
    pub tests: Option<Vec<String>>,
    /// The page's width in mm; the height follows. Default: the width of the cutting area. Not with height_mm.
    pub width_mm: Option<f64>,
    /// The page's height in mm; the width follows. Not with width_mm.
    pub height_mm: Option<f64>,
    /// Add the pattern to the active document (default true).
    #[serde(default = "default_true")]
    pub add_to_document: bool,
    /// Also write the pattern as an SVG file at this path.
    pub svg_path: Option<PathBuf>,
}

/// Writes `text` crash-safely (temp file, sync, rename) to `target`, the
/// file [`write_target`] resolved and checked for `path`. Links are not
/// followed again.
fn write_atomic(path: &Path, target: &CheckedTarget, text: &str) -> Result<(), CommandError> {
    target
        .write(text.as_bytes())
        .map_err(|e| CommandError::Failed(format!("cannot write {}: {e}", path.display())))
}

fn run_test_patterns(
    s: &mut Session,
    p: TestPatternsParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    if !p.add_to_document && p.svg_path.is_none() {
        return Err(CommandError::InvalidParams(
            "nothing to do: add_to_document is false and no svg_path is given".into(),
        ));
    }
    let size = size_param(p.width_mm, p.height_mm)?;
    let tests: BTreeSet<PatternTest> = match &p.tests {
        Some(keys) => {
            let tests = pattern_tests(keys)?;
            if tests.is_empty() {
                return Err(CommandError::InvalidParams(
                    "tests is empty: a test pattern needs at least one test".into(),
                ));
            }
            refuse_ladder(&tests)?;
            tests
        }
        None => p
            .preset
            .unwrap_or(Preset::QuickCheck)
            .tests(LADDER_AVAILABLE),
    };
    let ladder = default_ladder(s);
    let target = match &p.svg_path {
        Some(path) if path.file_name().is_none() => {
            return Err(CommandError::InvalidParams(
                "svg_path has no file name".into(),
            ));
        }
        Some(path) => Some(write_target(path, &s.config_dir, origin)?),
        None => None,
    };
    // Placing on the mat and the default width need the cutting area; a
    // sized pattern written as a file needs none.
    let area = if p.add_to_document || size.is_none() {
        Some(cutting_area(s)?)
    } else {
        None
    };
    let mut pattern = TestPattern {
        tests,
        size: PatternSize::Width(0.0),
        ladder,
    };
    pattern.size = match (size, area) {
        (Some(size), _) => {
            check_pattern_size(&pattern, size)?;
            size
        }
        // Not set on purpose: a narrower area holds it at the smallest.
        (None, Some(area)) => PatternSize::Width(area.width()),
        (None, None) => {
            return Err(CommandError::Failed(
                "there is no cutting area to take the width from; give width_mm or height_mm"
                    .into(),
            ));
        }
    };
    let (svg, layout) = patterns::pattern_svg(&pattern);
    let mut id = None;
    if let (Some(path), Some(target)) = (&p.svg_path, &target) {
        write_atomic(path, target, &svg)?;
    }
    if let (true, Some(area)) = (p.add_to_document, area) {
        let doc = &mut s.doc_mut().document;
        let new = doc.take_id();
        let o = patterns::object::new_object(new, pattern.clone(), Point::new(area.x0, area.y0));
        doc.objects.push(o);
        let st = s.doc_mut();
        st.selection.clear();
        st.selection.insert(new);
        append_guide(s, &pattern.tests)?;
        id = Some(new);
    }
    let mut out = pattern_reply(id, &pattern, layout.page);
    if let Some(path) = &p.svg_path {
        out.insert("svg_path".into(), json!(path));
    }
    Ok(Value::Object(out))
}

/// Adds the reading guide of `tests` to the project notes, unless the
/// notes hold it already.
fn append_guide(s: &mut Session, tests: &BTreeSet<PatternTest>) -> Result<(), CommandError> {
    let guide = patterns::guide_text(&patterns::guide_tests(tests));
    let notes = &s.doc().document.notes;
    if notes.contains(guide.trim_end()) {
        return Ok(());
    }
    let joined = if notes.trim().is_empty() {
        guide
    } else {
        format!("{}\n\n{guide}", notes.trim_end())
    };
    if joined.chars().count() > super::notes::MAX_NOTES_CHARS {
        // The pattern is there; only the notes have no room for the guide.
        return Ok(());
    }
    s.doc_mut().document.notes = joined;
    Ok(())
}

command!(
    ToolsTestPatterns,
    id: "tools.test_patterns",
    title: "Test patterns",
    mutates: true,
    params: TestPatternsParams,
    run: run_test_patterns,
    description: "Adds a test pattern, to cut on a real machine before the real job: one object named 'Test pattern' that holds numbered tests. Every test has its number cut next to it in small digits (4 mm), and the numbers never change. The tests, by key and number: peel 1 (two 20 mm squares, one with a 10 mm triangle inside, one with a 12 mm circle), offset 2 (a 30 mm square, a 25 mm circle and an 8-point star 40 mm wide), details 3 (slits and bars 0.3 to 1.5 mm, islands of 1 to 5 mm in a 15 mm frame, letters 4 to 10 mm high in IBM Plex Sans), mirror 4 (an asymmetric F, stem on the left, arms pointing right, 20 mm tall), ruler_x 5 (a 100 mm ruler across, 10 mm ticks), ruler_y 5 (a 100 mm ruler along the feed), tips 6 (V tips of 15 to 170 degrees, legs 20 mm), overcut_pair 7 (two 25 mm squares, the left one cut with no overcut whatever the material says; the right one when the material is cut mirrored), circles 8 (radius 0.5 to 25 mm), s_curve 9 (an S curve) and force_ladder 10 (small squares each cut at its own force; it needs Steps, which FlatCraft does not have yet, so it is refused for now). preset picks the tests: quick_check (default: 1, 2, 3, 4, ruler_x and 6, the usual check before a job), everything (every test, for a new machine or blade) or force_only (the peel test); tests (a list of keys) wins over preset. Size: the tests keep their size and are packed onto a page; give width_mm (the height follows: the least height for that width) or height_mm (the width follows: the least width for that height), not both. The default is the width of the cutting area. A width or height below the smallest the tests allow is refused, and the refusal names the smallest (the widest test plus a 4 mm border; the ruler across makes about 113 mm). With add_to_document (default true) the pattern is added with its page's top-left at the top-left of the cutting area, selected, and the guide to reading its tests (what to look at, which setting to change and which way) is added to the project notes. A pattern is always cut with All lines (every line on its own, so the overcut pair keeps its square without overcut), at its true size and the right way round: object.scale, object.rotate, object.mirror, object.circular_copies, object.link and linked copies refuse it, and object.set_cut_options refuses a change of its mode, strokes or threshold (its overcut can change). Change its tests, ladder or size with object.set_test_pattern. A pattern larger than the cutting area cannot be cut; it is never scaled. With svg_path the pattern is also written as an SVG file (agents may not write inside the FlatCraft config directory); the square without overcut does not travel with the file. A file with width_mm or height_mm needs no plotter. Returns {id (when added), width_mm, height_mm, tests: [key], min_width_mm, min_height_mm, svg_path (when written)}.",
);

// ---------------------------------------------------------------- tools.test_shape

fn run_test_shape(s: &mut Session, _: super::NoParams, _: Origin) -> Result<Value, CommandError> {
    use crate::patterns::{TEST_SHAPE_NAME, is_test_shape, test_shape_svg};
    use crate::troubleshoot::TEST_SHAPE_GAP_MM;
    let input = crate::job::JobInput::of(s)?;
    let Some(spot) = crate::troubleshoot::test_shape_spot(&input) else {
        return Err(CommandError::Refused(format!(
            "There is no free spot for the test shape: it needs {} x {} with {} around it inside the cutting area. Move your design closer together, or pick a larger mat.",
            crate::report::mm(crate::patterns::PEEL_WIDTH_MM),
            crate::report::mm(crate::patterns::PEEL_SQUARE_MM),
            crate::report::mm(TEST_SHAPE_GAP_MM)
        )));
    };
    let existing = s
        .doc()
        .document
        .objects
        .iter()
        .find(|o| is_test_shape(&o.name, &o.geometry))
        .map(|o| o.id);
    let (id, added) = match existing {
        Some(id) => (id, false),
        None => (
            add_svg(
                s,
                TEST_SHAPE_NAME.to_string(),
                test_shape_svg().into_bytes().into(),
            )?
            .0,
            true,
        ),
    };
    let mw = super::knife_of(s);
    let o = object_mut(&mut s.doc_mut().document, id)?;
    let b = super::placed_bounds_or_center(o, mw);
    super::translate(o, spot - b.origin());
    let b = super::placed_bounds_or_center(o, mw);
    let st = s.doc_mut();
    st.selection.clear();
    st.selection.insert(id);
    Ok(json!({
        "id": id.0,
        "added": added,
        "bounds_mm": super::rect_json(b),
    }))
}

command!(
    ToolsTestShape,
    id: "tools.test_shape",
    title: "Test shape",
    mutates: true,
    params: super::NoParams,
    run: run_test_shape,
    description: "Puts the test shape on the mat: the peel test of the test sheet (two 20 mm squares side by side, 5 mm apart, one with a 10 mm triangle inside and one with a 12 mm circle inside), 45 x 20 mm, as the object 'Test shape', selected. It goes to the first free spot of the cutting area, reading from the top-left row by row, at least 5 mm away from every other object (hidden and skipped ones too). If the test shape is already there, it moves to that spot instead of adding a second one. Cut it first and peel the squares off: when the knife cuts through, the triangle and the circle stay behind; when it cuts too deep, the backing is cut too. Refused when there is no room. Returns {id, added (false when it moved the one already there), bounds_mm: {x0, y0, x1, y1}}.",
);

// ---------------------------------------------------------------- tools.offset_series

#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OffsetSeriesParams {
    /// The host offsets to test, mm: 2 to 7 of them, each from 0.05 to 1.0, one tile each, left to right.
    pub offsets_mm: Vec<f64>,
    /// Also send the series to the plotter, like job.send (default false).
    #[serde(default)]
    pub send: bool,
}

fn run_offset_series(
    s: &mut Session,
    p: OffsetSeriesParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    use crate::calibrate;
    let input = calibrate::prepare(s, &p.offsets_mm, p.send, origin)?;
    let run = calibrate::compute(input)?;
    calibrate::finish(s, run, p.send, origin)
}

command!(
    ToolsOffsetSeries,
    id: "tools.offset_series",
    title: "Offset test series",
    mutates: false,
    session: true,
    params: OffsetSeriesParams,
    run: run_offset_series,
    description: "Plans a blade offset test series for a plotter preset with Host knife compensation: one 25 x 25 mm tile per offset in offsets_mm (2 to 7 offsets, each 0.05 to 1.0 mm), in a row 30 mm apart, from the top-left of the cutting area (or the first free spot at least 5 mm away from every object; without a mat, inside one 50 mm feed band, so the sheet is never fed back between tiles). Each tile holds a 10 mm square, a 90 and a 30 degree star tip and circles of radius 0.5 and 1 mm, and is cut with FlatCraft steering the blade for its own offset. Cut the row, look at the corners and circles, and put the offset of the best tile into the plotter preset in the Profiles window (agents cannot change presets). The series is not added to the document. Every tile is also simulated on the plotter's device grid for a blade of the preset's real blade_offset_mm, and ranked by max_hausdorff_mm (how far the blade tip strays from the line at worst; rank 1 is the smallest): when the real blade offset is right, the tile with that offset should win. With send (default false) the series goes to the plotter like job.send: File Output writes offset-series.<ext> and its listing; for a USB plotter an agent needs the preference 'Allow agents to start cuts', else a session with a window waits for the person to confirm (the reply then has waiting_for_confirmation true, sent null and a note that says it is waiting; the ranking is there all the same) and a headless session refuses. Refused when the preset has no host compensation or the row does not fit, and with send when the plotter is a simulator (the tiles are simulated in the reply already). Returns {doc_id, document_name, blade_offset_mm, best_offset_mm, tiles: [{offset_mm, bounds_mm: {x0, y0, x1, y1}, max_hausdorff_mm, grade (good, fair or poor), score, rank}], toolpaths, cut_mm, travel_mm, speed, force, passes, warnings: [text], sent (null, or the reply of job.send: {files, bytes_sent, toolpaths, cut_mm, travel_mm, warnings, cut_log_entry or cut_log_error}), waiting_for_confirmation, note (only while it waits)}. A sent series is a calibration cut in the cut log (see job.history): it cannot be rated good or bad.",
);

// ---------------------------------------------------------------- document.preview

fn default_max_px() -> u32 {
    1024
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct PreviewParams {
    /// "canvas": media, cutting area and what is cut of the objects in their colours. "path": toolpaths in cut order (cuts solid, weed paths in blue dashes 6 px long with 4 px gaps), dotted travel moves, start dots and the 0,0 the first travel starts from, labelled H. "simulation": the simulated blade tip of job.simulate.
    pub kind: PreviewKind,
    /// Size in px of the larger image side, 64 to 4096 (default 1024).
    #[serde(default = "default_max_px")]
    pub max_px: u32,
}

fn run_preview(s: &mut Session, p: PreviewParams, _: Origin) -> Result<Value, CommandError> {
    if !(MIN_PX..=MAX_PX).contains(&p.max_px) {
        return Err(CommandError::InvalidParams(format!(
            "max_px must be between {MIN_PX} and {MAX_PX}, not {}",
            p.max_px
        )));
    }
    if p.kind == PreviewKind::Simulation {
        // Simulate (or reuse) and store it, so job.simulate after the
        // picture is free.
        crate::simulate::current(s, None)?;
    }
    let png = render_png(s, p.kind, p.max_px)?;
    let (width, height) = png_size(&png);
    Ok(json!({
        "png_base64": STANDARD.encode(&png),
        "width": width,
        "height": height,
    }))
}

/// Width and height from the IHDR chunk of a PNG we just wrote.
fn png_size(png: &[u8]) -> (u32, u32) {
    let be = |at: usize| u32::from_be_bytes([png[at], png[at + 1], png[at + 2], png[at + 3]]);
    (be(16), be(20))
}

command!(
    DocumentPreview,
    id: "document.preview",
    title: "Preview image",
    mutates: false,
    params: PreviewParams,
    run: run_preview,
    description: "Draws the active document as a PNG. kind 'canvas' shows the media, the cutting area and what is cut of the visible objects in their colours (a stroked line shows the outline the knife cuts); kind 'path' shows the planned toolpaths numbered in cut order (cuts solid, the weed box and weed lines in blue dashes 6 px long with 4 px gaps), travel moves as faint dots, a red dot at every start point and an H at the 0,0 where the first travel move starts (it needs something to cut and plans like job.preview); kind 'simulation' simulates the job like job.simulate and shows the path of the head in grey, the blade tip in green where it stays within the end-to-end limit, amber within twice that and red beyond, blade-down waste moves (swivels, lead-ins) dashed in slate blue and the worst spots that miss the limit (or push the blade, leave a line uncut or cut into kept material) ringed in magenta (in firmware mode, which is not simulated, the commanded path only). max_px is the larger image side, 64 to 4096, default 1024. Returns {png_base64, width, height}.",
);
