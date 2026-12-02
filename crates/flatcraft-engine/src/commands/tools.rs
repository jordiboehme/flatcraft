//! Tools: the test pattern sheet, the test shape, the blade offset test
//! series and document previews.

use std::path::{Path, PathBuf};

use base64::Engine;
use base64::engine::general_purpose::STANDARD;
use flatcraft_core::document::ObjectId;
use flatcraft_core::test_pattern::{Ladder, PatternSize, Preset, TestPattern};
use serde::Deserialize;
use serde_json::{Map, Value, json};

use super::object::add_svg;
use super::project::{CheckedTarget, write_target};
use super::{command, cutting_area, object_mut};
use crate::patterns;
use crate::preview::{MAX_PX, MIN_PX, PreviewKind, render_png};
use crate::session::{CommandError, Origin, Session};

// ---------------------------------------------------------------- tools.test_patterns

fn default_true() -> bool {
    true
}

// Task 6: bridge, replaced by presets, tests and a size.
/// Which test sheet to make. Task 6: a bridge until the command takes
/// presets, tests and a size; it maps the old two sheets onto the test
/// pattern.
#[derive(
    Debug,
    Clone,
    Copy,
    PartialEq,
    Eq,
    Default,
    serde::Deserialize,
    serde::Serialize,
    schemars::JsonSchema,
)]
#[serde(rename_all = "snake_case")]
pub enum SheetLayout {
    /// Every test (Everything without the force ladder), 280 mm wide.
    #[default]
    Square,
    /// The Quick check as wide as the cutting area.
    Strip,
}

impl SheetLayout {
    /// The numbers of the tests on this layout.
    pub fn tests(self) -> &'static [u8] {
        match self {
            SheetLayout::Square => &[1, 2, 3, 4, 5, 6, 7, 8, 9],
            SheetLayout::Strip => &[1, 2, 3, 4, 5, 6],
        }
    }

    /// The name of the object it is added as.
    pub fn name(self) -> &'static str {
        match self {
            SheetLayout::Square => "Test patterns",
            SheetLayout::Strip => "Test strip",
        }
    }

    /// The pattern of this layout on a cutting area `area_width` mm wide.
    fn pattern(self, area_width: Option<f64>) -> TestPattern {
        let (preset, width) = match self {
            SheetLayout::Square => (Preset::Everything, 280.0),
            SheetLayout::Strip => (Preset::QuickCheck, area_width.unwrap_or(280.0)),
        };
        TestPattern {
            tests: preset.tests(false),
            size: PatternSize::Width(width),
            ladder: Ladder {
                start_force: 12,
                step: 2,
                count: 5,
            },
        }
    }
}

// Task 6: bridge, replaced by one object with a per-piece overcut.
/// The page size and the SVG texts of a pattern: whole, without the
/// square cut without overcut, and that square alone. Task 6: a bridge
/// until Task 5 cuts that square without overcut inside one object.
struct Sheet {
    layout: SheetLayout,
    width_mm: f64,
    height_mm: f64,
    svg: String,
    main_svg: String,
    no_overcut_svg: Option<String>,
}

fn sheet(layout: SheetLayout, area_width: Option<f64>) -> Sheet {
    let (svg, l) = patterns::pattern_svg(&layout.pattern(area_width));
    // One `<g>` per line: split the lines of the square without overcut.
    let zero_tag = format!(r#"<g id="{}">"#, patterns::NO_OVERCUT_LABEL);
    let is_zero = |line: &str| line.starts_with(&zero_tag);
    let main: String = svg
        .lines()
        .filter(|line| !is_zero(line))
        .map(|line| format!("{line}\n"))
        .collect();
    let zero: Vec<&str> = svg.lines().filter(|line| is_zero(line)).collect();
    let no_overcut_svg = (!zero.is_empty()).then(|| {
        let mut lines = svg.lines();
        let open = lines.next().unwrap_or_default();
        format!("{open}\n{}\n</svg>\n", zero.join("\n"))
    });
    Sheet {
        layout,
        width_mm: l.page.x,
        height_mm: l.page.y,
        svg,
        main_svg: main,
        no_overcut_svg,
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct TestPatternsParams {
    /// "square" (default): the full 280 x 280 mm sheet. "strip": a short strip across the cutting width, the usual check before a job.
    #[serde(default)]
    pub layout: SheetLayout,
    /// Add the sheet to the active document (default true).
    #[serde(default = "default_true")]
    pub add_to_document: bool,
    /// Also write the sheet as an SVG file at this path.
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
    let target = match &p.svg_path {
        Some(path) if path.file_name().is_none() => {
            return Err(CommandError::InvalidParams(
                "svg_path has no file name".into(),
            ));
        }
        Some(path) => Some(write_target(path, &s.config_dir, origin)?),
        None => None,
    };
    // Only the strip and placing on the mat need the cutting area: the
    // square sheet written as a file needs none.
    let area = if p.add_to_document || p.layout == SheetLayout::Strip {
        Some(cutting_area(s)?)
    } else {
        None
    };
    let sheet = sheet(p.layout, area.map(|a| a.width()));
    let mut out = Map::new();
    out.insert("layout".into(), json!(p.layout));
    out.insert("width_mm".into(), json!(sheet.width_mm));
    out.insert("height_mm".into(), json!(sheet.height_mm));
    if let (Some(path), Some(target)) = (&p.svg_path, &target) {
        write_atomic(path, target, &sheet.svg)?;
        out.insert("svg_path".into(), json!(path));
    }
    if let (true, Some(area)) = (p.add_to_document, area) {
        let name = p.layout.name().to_string();
        let (id, _) = add_svg(s, name.clone(), sheet.main_svg.clone().into_bytes().into())?;
        place_sheet(s, id, &sheet, area)?;
        out.insert("id".into(), id.0.into());
        let mut ids = vec![id];
        if let Some(zero) = &sheet.no_overcut_svg {
            let (zid, _) = add_svg(
                s,
                "Test patterns, no overcut".to_string(),
                zero.clone().into_bytes().into(),
            )?;
            place_sheet(s, zid, &sheet, area)?;
            object_mut(&mut s.doc_mut().document, zid)?.cut.overcut_mm = Some(0.0);
            out.insert("no_overcut_id".into(), zid.0.into());
            ids.push(zid);
            let group = s.doc_mut().document.group(&ids, name);
            out.insert("group_id".into(), group.0.into());
        }
        let st = s.doc_mut();
        st.selection = ids.into_iter().collect();
        append_guide(s, p.layout)?;
    }
    Ok(Value::Object(out))
}

/// Adds the reading guide of `layout` to the project notes, unless the
/// notes hold it already.
fn append_guide(s: &mut Session, layout: SheetLayout) -> Result<(), CommandError> {
    let guide = patterns::guide_text(layout.tests());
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
        // The sheet is there; only the notes have no room for the guide.
        return Ok(());
    }
    s.doc_mut().document.notes = joined;
    Ok(())
}

/// Puts the square sheet's page (not its geometry) in the middle of the
/// cutting area, and the strip's page at the top-left of it.
fn place_sheet(
    s: &mut Session,
    id: ObjectId,
    sheet: &Sheet,
    area: kurbo::Rect,
) -> Result<(), CommandError> {
    let o = object_mut(&mut s.doc_mut().document, id)?;
    let page_centre = kurbo::Point::new(sheet.width_mm / 2.0, sheet.height_mm / 2.0);
    let at = match sheet.layout {
        SheetLayout::Square => area.center(),
        SheetLayout::Strip => kurbo::Point::new(
            area.x0 + sheet.width_mm / 2.0,
            area.y0 + sheet.height_mm / 2.0,
        ),
    };
    o.transform.center_mm = at + (o.local_bounds.center() - page_centre);
    Ok(())
}

command!(
    ToolsTestPatterns,
    id: "tools.test_patterns",
    title: "Test patterns",
    mutates: true,
    params: TestPatternsParams,
    run: run_test_patterns,
    description: "Makes the FlatCraft test patterns, to cut on a real machine. Every test has its number cut next to it in small digits (4 mm): 1 peel test (two 20 mm squares, one with a 10 mm triangle inside, one with a 12 mm circle), 2 offset and closure (a 30 mm square, a 25 mm circle and an 8-point star 40 mm wide), 3 small details (slits, bars, islands of 1 to 5 mm in a 15 mm frame, letters 4 to 10 mm high in IBM Plex Sans), 4 an asymmetric F (stem on the left, arms pointing right, 20 mm tall), 5 100 mm rulers with 10 mm ticks, 6 V tips (legs 20 mm), 7 an overcut pair (two 25 mm squares, the left one cut with no overcut; the right one when the material is cut mirrored), 8 circles of radius 0.5 to 25 mm, 9 an S curve. layout 'square' (default) is the full sheet, 280 x 280 mm, every test 10 mm apart, centred in the cutting area: the full check for a new machine or blade. layout 'strip' is the usual check before a job: tests 1 to 6 (tips of 30, 60, 90 and 120 degrees, fewer details, one ruler) on a short strip (under 100 mm) as wide as the cutting area (at least 200 mm), at its top-left; the tests keep their size at every width. The strip needs at least 200 mm of cutting width: on a narrower mat or material it sticks out of the cutting area and the cut is refused. With add_to_document (default true) it is added as the object 'Test patterns' (the square sheet; its square without overcut is the object 'Test patterns, no overcut' with the cut option overcut_mm 0, and the two are grouped) or 'Test strip', and the guide to reading it (what to look at, which setting to change and which way) is added to the project notes. With svg_path the sheet is also written as an SVG file, every test in one file (agents may not write inside the FlatCraft config directory); the per-object overcut does not travel with the file. Returns {layout, width_mm, height_mm, id (when added), no_overcut_id and group_id (square sheet, when added), svg_path (when written)}.",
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
