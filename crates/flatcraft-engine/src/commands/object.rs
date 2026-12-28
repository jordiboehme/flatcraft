//! Object commands: import, select, show, delete, duplicate, copies,
//! transform and cut options.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use flatcraft_core::auto_arrange::{AutoArrange, AutoCopies};
use flatcraft_core::document::{
    CutMode, CutOptions, Document, KeepMode, Object, ObjectId, Source, SourceLink, StrokeMode,
    TraceSettings,
};
use flatcraft_core::geometry::CutPath;
use flatcraft_core::nodes::{GroupNode, Tree};
use flatcraft_core::test_pattern::{
    LADDER_AVAILABLE, Ladder, PatternSize, PatternTest, Preset, TestPattern,
};
use flatcraft_import::pdf::MAX_LISTED_PAGES;
use flatcraft_import::trace::TraceResult;
use flatcraft_import::{ImportError, ImportWarning};
use kurbo::{Point, Rect, Vec2};
use serde::Deserialize;
use serde_json::{Value, json};

use super::sources::{FileKind, ReadError, absolute, clip, file_kind, new_link, pdf_error};
use super::{
    PieceKind, check_exists, check_node, command, common_box, cutting_area, ids_json, inside,
    knife_of, object_mut, pieces, placed_bounds, rect_json, refuse_auto_pieces, refuse_members,
    resolve_ids, resolve_units, translate, unit_leaves, units_named,
};
use crate::auto_group::{Kind, copies, texts};
use crate::commands::normalize_deg;
use crate::offset::links::{linked, redirect, remap_copies, with_sources};
use crate::patterns::{self, OPEN_HEIGHT_MM};
use crate::placement;
use crate::report::{self, Code, Issue, Report};
use crate::session::{CommandError, Origin, Session};

/// Text for an import warning, for people and agents.
pub(crate) fn warning_text(w: &ImportWarning) -> String {
    match w {
        ImportWarning::ClipOrMaskIgnored { count: 1 } => {
            "1 clip path or mask was ignored; the full shape will be cut".into()
        }
        ImportWarning::ClipOrMaskIgnored { count } => {
            format!("{count} clip paths or masks were ignored; the full shapes will be cut")
        }
        ImportWarning::ImagesSkipped { count: 1 } => {
            "1 embedded image was skipped; only vector paths are cut".into()
        }
        ImportWarning::ImagesSkipped { count } => {
            format!("{count} embedded images were skipped; only vector paths are cut")
        }
        ImportWarning::NoPaths => "the file has no visible paths, so nothing will be cut".into(),
        ImportWarning::DashesUnusable { count: 1 } => "1 dashed line has a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so it is cut as a whole line".into(),
        ImportWarning::DashesUnusable { count } => format!(
            "{count} dashed lines have a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so they are cut as whole lines"
        ),
        ImportWarning::TextSkipped => {
            "text uses a font that isn't installed, so it was skipped".into()
        }
    }
}

/// Import errors are sentences; a parse error carries foreign detail, so
/// it is clipped.
pub(crate) fn import_error(e: ImportError) -> CommandError {
    CommandError::Failed(clip(e.to_string()))
}

/// Where the bytes of an import came from, for its error texts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Bytes {
    /// A file: its errors say "The file ...".
    File,
    /// Data another app copied: its errors never name a file.
    Pasted,
}

impl Bytes {
    /// The import error `e` as a command error, in this wording.
    pub(crate) fn error(self, e: ImportError) -> CommandError {
        match self {
            Bytes::File => import_error(e),
            Bytes::Pasted => CommandError::Failed(clip(e.pasted_text())),
        }
    }
}

/// The offset the size limits of the active document's plotter count from
/// (`PlotterProfile::limit_offset_mm`), mm. 0.25 if the plotter cannot be
/// resolved.
pub fn limit_offset_mm(s: &Session) -> f64 {
    let id = &s.doc().document.job.plotter_id;
    limit_offset_for(s, id)
}

pub(crate) fn limit_offset_for(s: &Session, plotter_id: &str) -> f64 {
    limit_offset_in(&s.profiles, plotter_id)
}

/// The limit offset of the plotter `plotter_id` in `profiles`, mm. 0.25 if
/// the plotter cannot be resolved.
pub(crate) fn limit_offset_in(profiles: &flatcraft_device::ProfileStore, plotter_id: &str) -> f64 {
    profiles
        .plotter(plotter_id)
        .map(|p| p.limit_offset_mm())
        .unwrap_or(0.25)
}

/// Adds an object to the active document and selects it. It keeps its
/// position from the source page if it lies inside the cutting area;
/// otherwise its top-left corner goes to the top-left of the cutting area.
/// An object without geometry (an image that traced to nothing) is placed
/// by its frame instead, so a later retrace lands in the cutting area.
/// `frame` is the source's page frame in local mm.
fn add_object(
    s: &mut Session,
    name: String,
    source: Source,
    paths: std::sync::Arc<Vec<CutPath>>,
    frame: Rect,
) -> Result<ObjectId, CommandError> {
    let area = cutting_area(s).ok();
    let mw = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let id = doc.add_shared(name, source, paths);
    let o = object_mut(doc, id)?;
    o.frame = frame;
    o.transform.center_mm = o.local_bounds.center();
    let placed = super::arrange_bounds(o, mw);
    if let (Some(area), Some(b)) = (area, placed) {
        let inside = b.x0 >= area.x0 && b.y0 >= area.y0 && b.x1 <= area.x1 && b.y1 <= area.y1;
        if !inside {
            translate(o, Point::new(area.x0, area.y0) - Point::new(b.x0, b.y0));
        }
    }
    let st = s.doc_mut();
    st.selection.clear();
    st.selection.insert(id);
    Ok(id)
}

pub(crate) fn bounds_json(s: &Session, id: ObjectId) -> Value {
    let mw = knife_of(s);
    s.doc()
        .document
        .get(id)
        .and_then(|o| placed_bounds(o, mw))
        .map(rect_json)
        .unwrap_or(Value::Null)
}

/// The error of an Illustrator file that holds no PDF.
pub const NO_PDF_INSIDE: &str = "This Illustrator file has no PDF inside. In Illustrator, save it again with \"Create PDF Compatible File\" switched on, or save it as SVG or PDF.";

/// The warning of a PDF with more than one page; `{n}` is the count.
pub const PDF_PAGES: &str = "This PDF has {n} pages. FlatCraft took the first one.";

/// [`PDF_PAGES`] for a PDF of `pages` pages; `None` for one page.
pub(crate) fn pages_warning(pages: usize) -> Option<String> {
    (pages > 1).then(|| PDF_PAGES.replace("{n}", &pages.to_string()))
}

/// Adds an SVG object named `name` to the active document and selects
/// it. Its source is named `source_name`.
pub(crate) fn add_svg(
    s: &mut Session,
    name: String,
    source_name: String,
    bytes: std::sync::Arc<[u8]>,
    from: Bytes,
) -> Result<(ObjectId, Value), CommandError> {
    let import = crate::memo::svg(&bytes, crate::memo::Fonts::System).map_err(|e| from.error(e))?;
    add_vector(
        s,
        name,
        Source::Svg {
            name: source_name,
            bytes,
        },
        import,
        Vec::new(),
    )
}

/// Adds a PDF object named `name` to the active document and selects it:
/// its first page. Its source is named `source_name`. A PDF of more pages
/// says so in `warnings`.
pub(crate) fn add_pdf(
    s: &mut Session,
    name: String,
    source_name: String,
    bytes: std::sync::Arc<[u8]>,
    from: Bytes,
) -> Result<(ObjectId, Value), CommandError> {
    crate::memo::keep_pdf_open(|| {
        let units = crate::memo::pdf_units(&bytes).map_err(|e| from.error(e))?;
        let read = crate::memo::pdf(&bytes, 0, true).map_err(|e| from.error(e))?;
        if read.without_drawing {
            return Err(CommandError::Failed(NO_PDF_INSIDE.into()));
        }
        let extra = pages_warning(units.len()).into_iter().collect();
        let source = pdf_source(source_name, bytes, 0, &read);
        add_vector(s, name, source, read.import.clone(), extra)
    })
}

/// The source of a new object of the page `page` (from 0), read in its real
/// size. It remembers that only when the page has a unit: without one there
/// is no other size, and an older FlatCraft can still open the project.
fn pdf_source(
    name: String,
    bytes: std::sync::Arc<[u8]>,
    page: u32,
    read: &crate::memo::PdfRead,
) -> Source {
    Source::Pdf {
        name,
        bytes,
        page,
        real_size: read.user_unit != 1.0,
    }
}

/// Adds an object made by the SVG import `import` (set with the fonts of
/// this computer) and stored as `source`. `extra_warnings` come after the
/// import's own.
fn add_vector(
    s: &mut Session,
    name: String,
    source: Source,
    import: crate::memo::Svg,
    extra_warnings: Vec<String>,
) -> Result<(ObjectId, Value), CommandError> {
    let (id, warnings, found) = place_vector(s, name, source, import, extra_warnings)?;
    let out = json!({
        "id": id.0,
        "bounds_mm": bounds_json(s, id),
        "warnings": warnings,
        "report": import_report(s, id, found).to_json(),
    });
    Ok((id, out))
}

/// [`add_vector`] without the reply: the object, its warnings, and what the
/// import found, for a report of several objects.
fn place_vector(
    s: &mut Session,
    name: String,
    source: Source,
    (import, paths): crate::memo::Svg,
    extra_warnings: Vec<String>,
) -> Result<(ObjectId, Vec<String>, Vec<Issue>), CommandError> {
    let mut warnings: Vec<String> = import.warnings.iter().map(warning_text).collect();
    warnings.extend(extra_warnings);
    let id = add_object(s, name.clone(), source, paths, import.page_frame_mm)?;
    crate::line_styles::from_file(object_mut(&mut s.doc_mut().document, id)?, &import.dashes);
    warnings.extend(larger_than_area(s, id));
    let found = report::svg_issues(id, &name, &import.warnings);
    Ok((id, warnings, found))
}

/// The report of a new object: what the import found in the file, then
/// the geometry checks of `document.check`.
fn import_report(s: &Session, id: ObjectId, found: Vec<Issue>) -> Report {
    report_of(s, &[id], found)
}

/// The report of objects whose source was read again (import, reload,
/// relink, retrace): `found` (what the files had), then the geometry
/// checks of `ids`.
pub(crate) fn report_of(s: &Session, ids: &[ObjectId], found: Vec<Issue>) -> Report {
    let mut report = crate::job::JobInput::of(s)
        .map(|input| report::check(&input, Some(ids)))
        .unwrap_or_default();
    let mut issues = found;
    issues.append(&mut report.issues);
    report.issues = issues;
    report
}

/// [`report_of`] objects just imported. The pages of one file lie on one
/// spot until they are laid out, so they are not compared with each other:
/// every pair would overlap, and finding that takes minutes for a large
/// file.
fn import_report_of(s: &Session, ids: &[ObjectId], found: Vec<Issue>) -> Report {
    // The page of each object, and its file by the shared bytes.
    let pages: std::collections::BTreeMap<ObjectId, (*const u8, u32)> = ids
        .iter()
        .filter_map(|id| match &s.doc().document.get(*id)?.source {
            Source::Pdf { bytes, page, .. } => Some((*id, (bytes.as_ptr(), *page))),
            _ => None,
        })
        .collect();
    let two_pages = |a: ObjectId, b: ObjectId| match (pages.get(&a), pages.get(&b)) {
        (Some(a), Some(b)) => a.0 == b.0 && a.1 != b.1,
        _ => false,
    };
    let mut report = crate::job::JobInput::of(s)
        .map(|input| report::check_but(&input, ids, &two_pages))
        .unwrap_or_default();
    report.issues.splice(0..0, found);
    report
}

/// What reading a source found, typed, for the report.
#[derive(Debug, Clone)]
pub(crate) enum Found {
    Svg(Vec<ImportWarning>),
    Trace(Vec<(Code, usize, String)>),
}

impl Found {
    /// The issues of object `id` named `name`, naming `members` (it and
    /// its linked copies, which share the source).
    pub(crate) fn issues(&self, id: ObjectId, name: &str, members: &[ObjectId]) -> Vec<Issue> {
        let mut out = match self {
            Found::Svg(w) => report::svg_issues(id, name, w),
            Found::Trace(f) => f
                .iter()
                .map(|(code, n, text)| report::trace_issue(id, *code, *n, text))
                .collect(),
        };
        if members.len() > 1 {
            for i in &mut out {
                i.object_ids = members.iter().map(|m| m.0).collect();
            }
        }
        out
    }
}

/// What a trace found that is worth a warning: the code, how many shapes
/// it is about and the warning text.
pub(crate) fn trace_findings(t: &TraceResult, invert: bool) -> Vec<(Code, usize, String)> {
    let mut out = Vec::new();
    if t.paths.is_empty() {
        let shape = if invert { "light" } else { "dark" };
        out.push((
            Code::NothingTraced,
            0,
            format!(
                "nothing was traced: no {shape} shape is big enough. Try another threshold, invert, or a smaller despeckle area"
            ),
        ));
    }
    if let Some((w, h)) = t.downscaled_from {
        out.push((
            Code::TraceDownscaled,
            0,
            format!(
                "The image was traced at a lower resolution ({w} x {h} px) to keep memory in check."
            ),
        ));
    }
    if let Some(dpi) = t.ignored_dpi {
        out.push((
            Code::DpiIgnored,
            0,
            format!(
                "The file declares {dpi:.1} dpi, which is not plausible. It was ignored and 300 dpi used; set dpi_override to change it."
            ),
        ));
    }
    match t.dropped_small {
        0 => {}
        1 => out.push((
            Code::ShapesDropped,
            1,
            "1 shape was dropped because it is smaller than the minimum feature size".into(),
        )),
        n => out.push((
            Code::ShapesDropped,
            n,
            format!(
                "{n} shapes were dropped because they are smaller than the minimum feature size"
            ),
        )),
    }
    out
}

/// Warnings and numbers that describe a trace, for people and agents.
pub(crate) fn trace_report(t: &TraceResult, invert: bool) -> (Vec<String>, Value) {
    let warnings = trace_findings(t, invert)
        .into_iter()
        .map(|(_, _, text)| text)
        .collect();
    let numbers = json!({
        "dropped_small": t.dropped_small,
        "despeckled": t.despeckled,
        "threshold_used": t.threshold_used,
        "size_mm": [t.size_mm.0, t.size_mm.1],
        "downscaled_from": t.downscaled_from.map(|(w, h)| [w, h]),
    });
    (warnings, numbers)
}

/// Adds a traced raster object named `name` to the active document and
/// selects it. Its source is named `source_name`.
pub(crate) fn add_raster(
    s: &mut Session,
    name: String,
    source_name: String,
    bytes: std::sync::Arc<[u8]>,
    from: Bytes,
) -> Result<(ObjectId, Value), CommandError> {
    let settings = TraceSettings::default();
    let (t, paths) =
        crate::memo::trace(&bytes, &settings, limit_offset_mm(s)).map_err(|e| from.error(e))?;
    let (warnings, numbers) = trace_report(&t, settings.invert);
    let findings = trace_findings(&t, settings.invert);
    let id = add_object(
        s,
        name,
        Source::Raster {
            name: source_name,
            bytes,
            trace: settings,
        },
        paths,
        Rect::new(0.0, 0.0, t.size_mm.0, t.size_mm.1),
    )?;
    let mut warnings = warnings;
    warnings.extend(larger_than_area(s, id));
    let found = findings
        .iter()
        .map(|(code, n, text)| report::trace_issue(id, *code, *n, text))
        .collect();
    let mut out = json!({
        "id": id.0,
        "bounds_mm": bounds_json(s, id),
        "warnings": warnings,
        "report": import_report(s, id, found).to_json(),
    });
    merge(&mut out, numbers);
    Ok((id, out))
}

/// A warning if the shapes of object `id` do not fit the cutting area in
/// width or height, so no move can bring them inside.
fn larger_than_area(s: &Session, id: ObjectId) -> Option<String> {
    let mw = knife_of(s);
    let area = cutting_area(s).ok()?;
    let doc = &s.doc().document;
    let o = doc.get(id)?;
    let b = placed_bounds(o, mw)?;
    let to = s.destination(s.doc().id()).ok()?;
    let step = doc.job.step(o.step);
    let plotter = step.map_or_else(
        || to.plotter.clone(),
        |step| s.plotter_of_step(step, &to.plotter, to.machine_id()),
    );
    let blade = step.is_some_and(|step| step.tool == flatcraft_core::document::Tool::Blade);
    if let Some(largest) = crate::start::largest(&plotter, &doc.job, blade) {
        let t = largest.too_large(b.size())?;
        return Some(format!("{} {}", t.of_object("The design"), t.advice()));
    }
    const EPS: f64 = 1e-6;
    (b.width() > area.width() + EPS || b.height() > area.height() + EPS).then(|| {
        format!(
            "The shapes are {:.0} x {:.0} mm, larger than the cutting area ({:.0} x {:.0} mm). Scale them down or pick a bigger mat before you cut.",
            b.width(),
            b.height(),
            area.width(),
            area.height()
        )
    })
}

fn merge(into: &mut Value, from: Value) {
    if let (Some(a), Value::Object(b)) = (into.as_object_mut(), from) {
        a.extend(b);
    }
}

// ---------------------------------------------------------------- import

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// Path of the file to import. Supported: .svg, .svgz, .pdf, .ai, .png, .jpg, .jpeg, .webp and .gif. Give path, paths or files.
    pub path: Option<PathBuf>,
    /// Several files to import in one undo step. A file that cannot be imported is listed in failed; the others are still imported, and the call never fails because of a file. Give path, paths or files.
    #[serde(default)]
    pub paths: Vec<PathBuf>,
    /// Several files as paths, each with its own pages. Give path, paths or files.
    #[serde(default)]
    pub files: Vec<ImportFile>,
    /// The pages of a PDF or an Illustrator file (its artboards) to import, each as an object: "all", or page numbers from 1, like [1, 3]. Without it the first page. With paths it counts for every file; with files give it in each entry.
    pub pages: Option<Pages>,
    /// Where the new objects go: as_in_file (default, where the file puts them) or beside (moved as one block to the free spot nearest to where they landed, clear of the design).
    #[serde(default)]
    pub place: ImportPlace,
}

/// One file of `object.import`.
#[derive(Debug, Clone, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportFile {
    /// Path of the file.
    pub path: PathBuf,
    /// Its pages: "all", or page numbers from 1. Without it the first page.
    pub pages: Option<Pages>,
}

/// Which pages of a file are imported.
#[derive(Debug, Clone, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(
    untagged,
    expecting = "pages must be \"all\" or a list of page numbers from 1, like [1, 3]"
)]
pub enum Pages {
    /// Every page.
    All(AllPages),
    /// These, counted from 1.
    Numbers(Vec<u32>),
}

/// The word for every page.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AllPages {
    All,
}

impl Pages {
    /// What is wrong with it for any file.
    fn check(&self) -> Result<(), CommandError> {
        let Pages::Numbers(numbers) = self else {
            return Ok(());
        };
        let refuse = |why: String| Err(CommandError::InvalidParams(why));
        if numbers.is_empty() {
            return refuse("pages is empty. Give \"all\" or page numbers from 1.".into());
        }
        if numbers.contains(&0) {
            return refuse("Pages count from 1, so there is no page 0.".into());
        }
        if self.wanted(0).len() > MAX_LISTED_PAGES {
            return refuse(format!(
                "FlatCraft imports up to {MAX_LISTED_PAGES} pages of a file at once."
            ));
        }
        Ok(())
    }

    /// The pages of a file of `count` pages, from 0, each once in the order
    /// they are named. A number past the end is in it too.
    fn wanted(&self, count: usize) -> Vec<u32> {
        match self {
            Pages::All(AllPages::All) => (0..u32::try_from(count).unwrap_or(u32::MAX)).collect(),
            Pages::Numbers(numbers) => {
                let mut seen = BTreeSet::new();
                let pages = numbers.iter().map(|n| n.saturating_sub(1));
                pages.filter(|n| seen.insert(*n)).collect()
            }
        }
    }
}

/// Where `object.import` puts the new objects.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum ImportPlace {
    /// Where the file puts them.
    #[default]
    AsInFile,
    /// Moved as one block to the free spot nearest to where they landed,
    /// as `object.place_beside` moves them.
    Beside,
}

/// A file that is about to be imported.
struct Opened {
    kind: FileKind,
    /// The name of its object.
    name: String,
    bytes: std::sync::Arc<[u8]>,
    link: Option<SourceLink>,
}

fn open_file(s: &Session, path: &Path) -> Result<Opened, CommandError> {
    let kind = file_kind(path)?;
    let name = path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("Imported")
        .to_string();
    let file = crate::memo::read(path).map_err(|e| match e {
        ReadError::NotFound => CommandError::NotFound(format!("file {}", path.display())),
        ReadError::TooLarge | ReadError::NotAFile => {
            CommandError::InvalidParams(format!("cannot import {}: {}", path.display(), e.text()))
        }
        ReadError::Io(io) => CommandError::Failed(format!("cannot read {}: {io}", path.display())),
    })?;
    let link = new_link(&absolute(path), s.doc().path.as_deref(), &file);
    Ok(Opened {
        kind,
        name,
        bytes: file.bytes,
        link,
    })
}

/// Imports one file into the active document and selects it: of a PDF its
/// first page. A failure changes nothing.
fn import_one(s: &mut Session, path: &Path) -> Result<Value, CommandError> {
    let Opened {
        kind,
        name,
        bytes,
        link,
    } = open_file(s, path)?;
    if kind == FileKind::Pdf {
        // Its error depends on the kind of file.
        crate::memo::pdf_units(&bytes).map_err(|e| pdf_failed(path, e))?;
    }
    let (id, out) = match kind {
        FileKind::Raster => add_raster(s, name.clone(), name, bytes, Bytes::File),
        FileKind::Svg => add_svg(s, name.clone(), name, bytes, Bytes::File),
        FileKind::Pdf => add_pdf(s, name.clone(), name, bytes, Bytes::File),
        FileKind::Dxf => Err(Bytes::File.error(ImportError::DxfNotYet)),
    }
    .map_err(|e| with_path(e, path))?;
    object_mut(&mut s.doc_mut().document, id)?.link = link;
    Ok(out)
}

/// The error of the PDF at `path` as a whole.
fn pdf_failed(path: &Path, e: ImportError) -> CommandError {
    with_path(CommandError::Failed(clip(pdf_error(path, e))), path)
}

/// Why the pages of a file were not imported.
enum NoPages {
    /// The call asks for a page that does not exist: it fails as a whole.
    Asked(CommandError),
    /// The file cannot be read.
    File(CommandError),
}

/// What importing one file of several gave.
#[derive(Default)]
struct Imported {
    ids: Vec<ObjectId>,
    failed: Vec<Value>,
    /// Each names the file.
    warnings: Vec<String>,
    report: Report,
}

/// Imports the pages `pages` of the file at `path`, each as an object. A
/// page that cannot be read is in `failed`, one without lines is left out
/// with a warning; the others come. A file of another kind counts as one
/// page.
fn import_pages(s: &mut Session, path: &Path, pages: &Pages) -> Result<Imported, NoPages> {
    let shown = path.display();
    if file_kind(path).map_err(NoPages::File)? != FileKind::Pdf {
        if let Some(page) = pages.wanted(1).into_iter().find(|p| *p > 0) {
            return Err(NoPages::Asked(CommandError::InvalidParams(format!(
                "{shown}: Only a PDF or an Illustrator file has pages, so there is no page {}.",
                u64::from(page) + 1
            ))));
        }
        return import_whole(s, path).map_err(NoPages::File);
    }
    let file = open_file(s, path).map_err(NoPages::File)?;
    let units =
        crate::memo::pdf_units(&file.bytes).map_err(|e| NoPages::File(pdf_failed(path, e)))?;
    let count = units.len();
    let wanted = pages.wanted(count);
    if wanted.len() > MAX_LISTED_PAGES {
        let e = ImportError::TooManyPages { pages: count };
        return Err(NoPages::File(pdf_failed(path, e)));
    }
    if let Some(page) = wanted.iter().map(|p| *p as usize).find(|p| *p >= count) {
        let e = ImportError::NoSuchPage { page, pages: count };
        return Err(NoPages::Asked(CommandError::InvalidParams(format!(
            "{shown}: {e}"
        ))));
    }
    let mut out = Imported::default();
    let mut found = Vec::new();
    let (mut empty, mut only_pictures) = (Vec::new(), Vec::new());
    for page in wanted {
        let number = page + 1;
        let read = match crate::memo::pdf(&file.bytes, page, true) {
            Ok(read) => read,
            Err(e) => {
                out.failed.push(json!({
                    "path": path,
                    "page": number,
                    "reason": format!("{shown}, page {number}: {}", clip(e.to_string())),
                }));
                continue;
            }
        };
        if read.without_drawing {
            let e = CommandError::Failed(NO_PDF_INSIDE.into());
            return Err(NoPages::File(with_path(e, path)));
        }
        let (import, paths) = &read.import;
        if paths.is_empty() {
            let pictures = import
                .warnings
                .iter()
                .any(|w| matches!(w, ImportWarning::ImagesSkipped { .. }));
            match pictures {
                true => only_pictures.push(number),
                false => empty.push(number),
            }
            continue;
        }
        let name = match count {
            1 => file.name.clone(),
            _ => format!("{} - page {number}", file.name),
        };
        let source = pdf_source(file.name.clone(), file.bytes.clone(), page, &read);
        let (id, warnings, issues) = place_vector(s, name, source, read.import.clone(), Vec::new())
            .map_err(NoPages::File)?;
        object_mut(&mut s.doc_mut().document, id)
            .map_err(NoPages::File)?
            .link = file.link.clone();
        out.ids.push(id);
        found.extend(issues);
        let named = warnings
            .iter()
            .map(|w| format!("{shown}, page {number}: {w}"));
        out.warnings.extend(named);
    }
    let left_out = [
        (empty, "is empty", "are empty"),
        (
            only_pictures,
            "has only pictures and no lines to cut",
            "have only pictures and no lines to cut",
        ),
    ];
    for (pages, is, are) in left_out {
        if let Some(text) = left_out_text(&pages, is, are) {
            out.warnings.push(format!("{shown}: {text}"));
        }
    }
    out.report = import_report_of(s, &out.ids, found);
    Ok(out)
}

/// "Page 2 is empty, so it was left out." or "Pages 2, 4 and 6 are empty,
/// so they were left out."; `None` without pages.
fn left_out_text(pages: &[u32], is: &str, are: &str) -> Option<String> {
    let (last, rest) = pages.split_last()?;
    if rest.is_empty() {
        return Some(format!("Page {last} {is}, so it was left out."));
    }
    let rest: Vec<String> = rest.iter().map(u32::to_string).collect();
    Some(format!(
        "Pages {} and {last} {are}, so they were left out.",
        rest.join(", ")
    ))
}

/// [`import_one`] as one file of several.
fn import_whole(s: &mut Session, path: &Path) -> Result<Imported, CommandError> {
    let out = import_one(s, path)?;
    let name = path.display();
    let warnings = out["warnings"].as_array().into_iter().flatten();
    Ok(Imported {
        ids: out["id"].as_u64().map(ObjectId).into_iter().collect(),
        failed: Vec::new(),
        warnings: warnings
            .filter_map(Value::as_str)
            .map(|w| format!("{name}: {w}"))
            .collect(),
        report: serde_json::from_value(out["report"].clone()).unwrap_or_default(),
    })
}

/// An import error that names the file, unless it does already.
fn with_path(e: CommandError, path: &Path) -> CommandError {
    let shown = path.display().to_string();
    let add = |m: String| {
        if m.contains(&shown) {
            m
        } else {
            format!("{shown}: {m}")
        }
    };
    match e {
        CommandError::InvalidParams(m) => CommandError::InvalidParams(add(m)),
        CommandError::NotFound(m) => CommandError::NotFound(add(m)),
        CommandError::Refused(m) => CommandError::Refused(add(m)),
        CommandError::Failed(m) => CommandError::Failed(add(m)),
        other => other,
    }
}

fn run_import(s: &mut Session, p: ImportParams, origin: Origin) -> Result<Value, CommandError> {
    crate::memo::keep_pdf_open(|| run_import_here(s, p, origin)).map(|v| super::landed(s, v))
}

fn run_import_here(s: &mut Session, p: ImportParams, _: Origin) -> Result<Value, CommandError> {
    let given = [p.path.is_some(), !p.paths.is_empty(), !p.files.is_empty()];
    if given.into_iter().filter(|g| *g).count() != 1 {
        return Err(CommandError::InvalidParams(
            "give exactly one of path, paths and files".into(),
        ));
    }
    if p.pages.is_some() && !p.files.is_empty() {
        return Err(CommandError::InvalidParams(
            "with files, give pages in each entry of files".into(),
        ));
    }
    let single = p.path.is_some();
    let named = p.path.into_iter().chain(p.paths).map(|path| ImportFile {
        path,
        pages: p.pages.clone(),
    });
    let files: Vec<ImportFile> = named.chain(p.files).collect();
    for pages in files.iter().filter_map(|f| f.pages.as_ref()) {
        pages.check()?;
    }
    let mut out = match files.as_slice() {
        [ImportFile { path, pages: None }] if single => import_one(s, path),
        files => import_many(s, files, single),
    }?;
    if p.place == ImportPlace::Beside {
        import_beside(s, &mut out)?;
    }
    add_colours(s, &mut out);
    Ok(out)
}

/// The objects an import's reply `out` names: the one of `id`, or those of
/// `imported`.
fn imported_ids(out: &Value) -> Vec<ObjectId> {
    match out.get("imported") {
        Some(list) => list
            .as_array()
            .into_iter()
            .flatten()
            .filter_map(Value::as_u64)
            .map(ObjectId)
            .collect(),
        None => out["id"].as_u64().map(ObjectId).into_iter().collect(),
    }
}

/// Adds `colours` and `colour_steps` to an import's reply `out` when its
/// new objects could be split by colour ([`super::colours::offer`]). Last,
/// when they are in their step and group.
pub(crate) fn add_colours(s: &Session, out: &mut Value) {
    let ids = imported_ids(out);
    if let Some(offer) = super::colours::offer(&s.doc().document, &ids) {
        merge(out, offer);
    }
}

/// Moves the objects an import just added as one block beside the design
/// (`object.place_beside` with its default spacing), and makes the reply
/// say where they are now: `placed_beside`, `bounds_mm` and the report.
/// Without room they stay where the file put them, and `warnings` says
/// why.
pub(crate) fn import_beside(s: &mut Session, out: &mut Value) -> Result<(), CommandError> {
    let ids = imported_ids(out);
    if ids.is_empty() {
        out["placed_beside"] = false.into();
        return Ok(());
    }
    let spacing = flatcraft_core::auto_arrange::DEFAULT_SPACING_MM;
    use super::arrange::Placed;
    let placed = super::arrange::place_beside(s, &ids, spacing)?;
    out["placed_beside"] = matches!(placed, Placed::Moved(_)).into();
    let why = match placed {
        Placed::NoRoom => Some(super::arrange::NO_ROOM),
        Placed::Nothing => Some(super::arrange::NOTHING_TO_PLACE),
        Placed::Moved(_) => None,
    };
    if let Some(why) = why
        && let Some(w) = out["warnings"].as_array_mut()
    {
        w.push(why.into());
    }
    match placed {
        Placed::Moved(d) if d != Vec2::ZERO => {
            // What the files had stays; the checks of the new place.
            let found = import_only_issues(out);
            out["report"] = import_report_of(s, &ids, found).to_json();
            if out.get("bounds_mm").is_some() {
                out["bounds_mm"] = bounds_json(s, ids[0]);
            }
        }
        _ => {}
    }
    Ok(())
}

/// The issues of `out`'s report that only reading the source finds
/// (`Code::import_only`): they stay when the objects move, and the
/// geometry checks are made again at the new place.
pub(crate) fn import_only_issues(out: &Value) -> Vec<Issue> {
    serde_json::from_value::<Report>(out["report"].clone())
        .map(|r| r.issues)
        .unwrap_or_default()
        .into_iter()
        .filter(|i| i.code.import_only())
        .collect()
}

/// Imports several files, or pages, as one command. It never fails because
/// of a file: a file that cannot be imported is listed in `failed`, and a
/// call that imported nothing changes nothing (no undo step, not dirty).
/// Only when the call names a page that does not exist it fails, and with
/// `single` also when its one file cannot be read.
fn import_many(s: &mut Session, files: &[ImportFile], single: bool) -> Result<Value, CommandError> {
    let mut all = Imported::default();
    for ImportFile { path, pages } in files {
        let one = match pages {
            Some(pages) => import_pages(s, path, pages),
            None => import_whole(s, path).map_err(NoPages::File),
        };
        match one {
            Ok(one) => {
                all.ids.extend(one.ids);
                all.failed.extend(one.failed);
                all.warnings.extend(one.warnings);
                all.report.extend(one.report);
            }
            Err(NoPages::Asked(e)) => return Err(e),
            Err(NoPages::File(e)) if single => return Err(e),
            Err(NoPages::File(e)) => all
                .failed
                .push(json!({ "path": path, "reason": e.to_string() })),
        }
    }
    if !all.ids.is_empty() {
        s.doc_mut().selection = all.ids.iter().copied().collect();
    }
    Ok(json!({
        "imported": ids_json(&all.ids),
        "failed": all.failed,
        "warnings": all.warnings,
        "report": all.report.to_json(),
    }))
}

command!(
    ObjectImport,
    id: "object.import",
    title: "Import file",
    mutates: true,
    params: ImportParams,
    run: run_import,
    description: "Imports a vector file from disk as a new object and selects it. Supported: .svg and .svgz, .pdf, .ai (Illustrator, read through the PDF inside it), and the raster types .png, .jpg, .jpeg, .webp and .gif (by extension). The object name is the file name without extension. The object keeps an embedded copy and remembers the file, so after the file is changed in another app object.reload picks up the changes. SVG sizes come from the SVG in mm. A PDF imports its first page; with more pages warnings has \"This PDF has {n} pages. FlatCraft took the first one.\" Ask the person which pages they want, then give pages: \"all\", or page numbers from 1. Each page becomes an object named \"<file> - page 3\" (just the file's name when it has one page), all in one undo step, and the reply is the one of paths, also for one path. A page that cannot be read is listed in failed as {path, page, reason} and the others are still imported; a page without lines is left out and warnings names it; a page number the file does not have fails the whole call and imports nothing. An .ai file's artboards are its pages; one saved without a PDF inside fails with what to do in Illustrator. A PDF's text arrives as outlines and its page size is kept, so it lands at true size; a locked, broken or empty PDF fails with the reason. A raster image is traced into cut outlines with the default trace settings (automatic threshold, dark pixels are cut) at the dpi stored in the file, or 300 dpi; use object.retrace to change the settings. Images over 16384 x 16384 px are refused. The object keeps its position from the SVG page if that lies inside the cutting area, otherwise its top-left corner moves to the top-left of the cutting area. Coordinates are mm, origin the 0,0 of the grid printed on the mat, y down. place: as_in_file (default) keeps that place; beside then moves the new objects (of all files together) as one block to the free spot of the cutting area nearest to where they landed, as object.place_beside does with its default spacing of 5 mm, in the same undo step: the reply has placed_beside: true, and its bounds_mm and report are of the new place. Without room they stay where the file put them, the reply has placed_beside: false, and warnings has \"There is no free spot big enough on the cutting area. Make room, or pick a bigger mat.\" With paths instead of path, or files: [{path, pages}] when each has its own pages, several files are imported as one undo step and all new objects are selected; the call never fails because of a file: a file that cannot be imported is listed in failed and the others are still imported, and when none could be imported nothing changes (no undo step). Each file lands where it would alone, so files can lie on top of each other, and the pages of one file do; arrange.side_by_side puts them next to each other. The report does not compare the pages of one file with each other. It returns {imported: [id], failed: [{path, page (only for a page), reason}], warnings: [text, each starting with the file path, except the no-room line of place: beside]}. With path it returns {id, bounds_mm: {x0,y0,x1,y1}, warnings: [text], report: {shapes, issues: [issue]}}; with paths, files or pages the report covers every imported object (each issue names its object_ids). The report lists what to know about the new objects (open paths, hairlines, shapes below the minimum feature size, fills the line mode ignores, objects larger than the cutting area, missing fonts and more), each with a code, a severity, a plain message, a hint and fixes that are ready-to-run commands; see document.check for the format and the codes. An empty issues list means nothing to report. Raster imports also return dropped_small (shapes below the minimum feature size that were dropped), despeckled (specks below the despeckle area that were removed), threshold_used (0-255) and size_mm [width, height] of the whole image. With more than one colour the reply also has colours ([{name, colour (#RRGGBB, or null for gradients and patterns), shapes}]) and colour_steps (how many steps object.split_by_colour would use). The result also has doc_id and document_name (null for a document never saved): the document it landed in, which is the one active when the call began, even if another one became active while it ran.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportSvgParams {
    /// The SVG document as text.
    pub svg: String,
    /// Name of the new object.
    pub name: String,
}

fn run_import_svg(
    s: &mut Session,
    p: ImportSvgParams,
    origin: Origin,
) -> Result<Value, CommandError> {
    run_import_svg_here(s, p, origin).map(|v| super::landed(s, v))
}

fn run_import_svg_here(
    s: &mut Session,
    p: ImportSvgParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let (_, mut out) = add_svg(
        s,
        p.name.clone(),
        p.name,
        p.svg.into_bytes().into(),
        Bytes::File,
    )?;
    add_colours(s, &mut out);
    Ok(out)
}

command!(
    ObjectImportSvg,
    id: "object.import_svg",
    title: "Import SVG text",
    mutates: true,
    params: ImportSvgParams,
    run: run_import_svg,
    description: "Imports SVG markup given as text as a new object and selects it. Give the SVG a width and height in mm (for example width=\"50mm\") so the size is exact; plain numbers are CSS pixels (96 per inch). Every visible path, fill or stroke, is cut as set by object.set_cut_options (default: the outline of fills and of strokes at least as wide as the minimum feature size of the plotter's blade, 1.5 mm on a Silhouette); text is cut as outlines. Placement as in object.import. Coordinates are mm, origin the 0,0 of the grid printed on the mat, y down. Returns {id, bounds_mm: {x0,y0,x1,y1}, warnings: [text], report: {shapes, issues: [issue]}}: the import report, with codes, plain messages and fixes as ready-to-run commands (see document.check for the format and the codes). With more than one colour the reply also has colours ([{name, colour (#RRGGBB, or null for gradients and patterns), shapes}]) and colour_steps (how many steps object.split_by_colour would use). The result also has doc_id and document_name (null for a document never saved): the document it landed in, which is the one active when the call began, even if another one became active while it ran.",
);

// ---------------------------------------------------------------- retrace

/// Trace settings as the command takes them. Missing fields use the defaults.
#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields, default)]
pub struct RetraceSettings {
    /// Grey level 0-255; pixels darker than this are cut. Omit or null for automatic (Otsu).
    pub threshold: Option<u8>,
    /// Cut the light pixels instead of the dark ones.
    pub invert: bool,
    /// Shapes with a smaller area in mm2 are specks and are ignored.
    pub despeckle_mm2: f64,
    /// Angles sharper than this many degrees stay corners (0-180).
    pub corner_threshold_deg: f64,
    /// 0 follows the pixels closely, 10 gives the smoothest curves.
    pub smoothing: u8,
    /// Shapes with a bounding box side below this many mm are dropped. Omit for the smallest shape the plotter's blade cuts cleanly (1.5 mm on a Silhouette).
    pub min_feature_mm: Option<f64>,
    /// Pixels per inch to use instead of the one stored in the file (default 300).
    pub dpi_override: Option<f64>,
}

impl Default for RetraceSettings {
    fn default() -> Self {
        TraceSettings::default().into()
    }
}

impl From<TraceSettings> for RetraceSettings {
    fn from(t: TraceSettings) -> Self {
        Self {
            threshold: t.threshold,
            invert: t.invert,
            despeckle_mm2: t.despeckle_mm2,
            corner_threshold_deg: t.corner_threshold_deg,
            smoothing: t.smoothing,
            min_feature_mm: t.min_feature_mm,
            dpi_override: t.dpi_override,
        }
    }
}

impl RetraceSettings {
    fn into_trace(self) -> Result<TraceSettings, CommandError> {
        let bad = |m: &str| Err(CommandError::InvalidParams(m.to_string()));
        if self.smoothing > 10 {
            return bad("smoothing must be between 0 and 10");
        }
        if !(self.despeckle_mm2.is_finite() && self.despeckle_mm2 >= 0.0) {
            return bad("despeckle_mm2 must be 0 or more");
        }
        if !(0.0..=180.0).contains(&self.corner_threshold_deg) {
            return bad("corner_threshold_deg must be between 0 and 180");
        }
        if let Some(m) = self.min_feature_mm
            && !(m.is_finite() && m >= 0.0)
        {
            return bad("min_feature_mm must be 0 or more");
        }
        if let Some(d) = self.dpi_override
            && !(d.is_finite() && d > 0.0)
        {
            return bad("dpi_override must be a positive number (dpi)");
        }
        Ok(TraceSettings {
            threshold: self.threshold,
            invert: self.invert,
            despeckle_mm2: self.despeckle_mm2,
            corner_threshold_deg: self.corner_threshold_deg,
            smoothing: self.smoothing,
            min_feature_mm: self.min_feature_mm,
            dpi_override: self.dpi_override,
        })
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RetraceParams {
    /// Id of a raster object.
    pub id: u64,
    /// The new trace settings. Fields you leave out go back to their defaults.
    pub settings: RetraceSettings,
}

fn run_retrace(s: &mut Session, p: RetraceParams, origin: Origin) -> Result<Value, CommandError> {
    run_retrace_here(s, p, origin).map(|v| super::landed(s, v))
}

fn run_retrace_here(s: &mut Session, p: RetraceParams, _: Origin) -> Result<Value, CommandError> {
    let id = ObjectId(p.id);
    let settings = p.settings.into_trace()?;
    let blade = limit_offset_mm(s);
    let mw = knife_of(s);
    check_exists(&s.doc().document, id)?;
    let o = s
        .doc()
        .document
        .get(id)
        .ok_or_else(|| CommandError::NotFound(format!("no object with id {}", id.0)))?;
    if o.text.is_some() {
        return Err(CommandError::Refused(crate::text::TEXT_NO_FILE.into()));
    }
    if o.handwriting.is_some() {
        return Err(CommandError::Refused(crate::handwriting::NO_FILE.into()));
    }
    if o.bridge.is_some() {
        return Err(CommandError::Refused(super::bridge::NO_FILE.into()));
    }
    let Source::Raster { bytes, .. } = &o.source else {
        return Err(CommandError::InvalidParams(format!(
            "object {} is not a raster image, only traced images can be retraced",
            id.0
        )));
    };
    let (t, paths) = crate::memo::trace(bytes, &settings, blade).map_err(import_error)?;
    let size_before = placed_bounds(o, mw).map(|b| b.size());
    let invert = settings.invert;
    let (mut warnings, numbers) = trace_report(&t, invert);
    let found = Found::Trace(trace_findings(&t, invert));
    let o = object_mut(&mut s.doc_mut().document, id)?;
    if let Source::Raster { trace, .. } = &mut o.source {
        *trace = settings;
    }
    // Keep the image frame in place, not the geometry centre: the placement
    // is relative to the centre of the local bounds, which the new trace
    // changes.
    let local_bounds = flatcraft_core::geometry::bounds(&paths).unwrap_or(Rect::ZERO);
    o.share_geometry_anchored(
        paths,
        local_bounds,
        Rect::new(0.0, 0.0, t.size_mm.0, t.size_mm.1),
    );
    // Shape edits are found again on the new trace before anything below
    // reads the geometry, so the reply and the warnings see the edits.
    let reset = crate::shapes::rebuild(o);
    // Linked copies share the trace settings, the geometry and the edits.
    s.doc_mut().document.spread_shared(id);
    let resets = reset.map_or_else(Vec::new, |r| {
        crate::shapes::rebuild::for_members(&s.doc().document, id, r)
    });
    let o = object_mut(&mut s.doc_mut().document, id)?;
    // Warn only when the retrace made the shapes grow: a size the user
    // already had was warned about before.
    let grew = match (size_before, placed_bounds(o, mw).map(|b| b.size())) {
        (Some(a), Some(b)) => b.width > a.width + 1e-6 || b.height > a.height + 1e-6,
        (None, Some(_)) => true,
        _ => false,
    };
    if grew {
        warnings.extend(larger_than_area(s, id));
    }
    let members = s.doc().document.members(id);
    let name = s
        .doc()
        .document
        .get(id)
        .map(|o| o.name.clone())
        .unwrap_or_default();
    let report = report_of(s, &members, found.issues(id, &name, &members));
    let mut out = json!({
        "id": id.0,
        "bounds_mm": bounds_json(s, id),
        "warnings": warnings,
        "report": report.to_json(),
    });
    merge(&mut out, numbers);
    crate::shapes::rebuild::add_to_reply(&mut out, &resets);
    Ok(out)
}

command!(
    ObjectRetrace,
    id: "object.retrace",
    title: "Retrace image",
    mutates: true,
    params: RetraceParams,
    run: run_retrace,
    description: "Traces a raster object again with new settings and keeps its position, scale, rotation and mirror. Settings (all optional, omitted ones use the defaults): threshold (0-255, null = automatic), invert (cut the light pixels), despeckle_mm2 (default 0.5), corner_threshold_deg (default 60), smoothing (0-10, default 5), min_feature_mm (null = the smallest shape the plotter's blade cuts cleanly, 1.5 mm on a Silhouette), dpi_override (null = dpi of the file, else 300). Only raster objects can be retraced; a text (see object.text) is refused with \"Text has no file to reload.\", a handwriting (see object.handwriting) with \"Handwriting has no file to reload.\". Linked copies (see object.copies) share the trace settings, so all members of the group are retraced in the same undo step, each keeping its own position, rotation and mirror. Shape edits stay on the shapes the new trace still has, which may be numbered differently now; an edit whose shape is gone or changed too much is reset. Returns {id, bounds_mm, warnings, report: {shapes, issues} (the import report of the object and its linked copies, see document.check), dropped_small (shapes below the minimum feature size), despeckled (specks below the despeckle area), threshold_used, size_mm, shape_edits_reset: [{id, reset (edits reset), kept (edits kept)}] (only when an edit was reset; one entry per object, linked copies included; undo brings the edits back)}; bounds_mm and the report are of the edited shapes. The result also has doc_id and document_name (null for a document never saved): the document it landed in, which is the one active when the call began, even if another one became active while it ran.",
);

// ---------------------------------------------------------------- select / visible / delete

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SelectParams {
    /// Object ids to select. An empty list clears the selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

fn run_select(s: &mut Session, p: SelectParams, _: Origin) -> Result<Value, CommandError> {
    let ids = if p.ids.is_empty() {
        Vec::new()
    } else {
        resolve_ids(s, &p.ids)?
    };
    let st = s.doc_mut();
    st.selection = ids.iter().copied().collect();
    let sel: Vec<ObjectId> = st.selection.iter().copied().collect();
    Ok(json!({ "selection": ids_json(&sel) }))
}

command!(
    ObjectSelect,
    id: "object.select",
    title: "Select",
    mutates: false,
    session: true,
    params: SelectParams,
    run: run_select,
    description: "Replaces the selection with the given object ids. An empty list clears the selection. Other object commands use the selection when their ids list is empty. Returns {selection: [id]}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetVisibleParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// False hides the objects: hidden objects are not cut.
    pub visible: bool,
}

fn run_set_visible(s: &mut Session, p: SetVisibleParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &mut s.doc_mut().document;
    for id in &ids {
        object_mut(doc, *id)?.visible = p.visible;
    }
    Ok(json!({ "ids": ids_json(&ids), "visible": p.visible }))
}

command!(
    ObjectSetVisible,
    id: "object.set_visible",
    title: "Show or hide",
    mutates: true,
    params: SetVisibleParams,
    run: run_set_visible,
    description: "Shows or hides objects. Hidden objects stay in the document but are not cut and are skipped by arrange.auto. An empty ids list means the current selection. Returns {ids, visible}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCutParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// False skips the objects: they stay visible but are not cut.
    pub cut: bool,
}

fn run_set_cut(s: &mut Session, p: SetCutParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &mut s.doc_mut().document;
    for id in &ids {
        object_mut(doc, *id)?.cut_enabled = p.cut;
    }
    Ok(json!({ "ids": ids_json(&ids), "cut": p.cut }))
}

command!(
    ObjectSetCut,
    id: "object.set_cut",
    title: "Skip or cut",
    mutates: true,
    params: SetCutParams,
    run: run_set_cut,
    description: "Skips or restores cutting of objects. A skipped object (cut false) stays visible but is left out of the job, with a warning. Linked copies (see object.copies) each keep their own setting, and copies and duplicates start with the flag of the object they were made from. An empty ids list means the current selection. Returns {ids, cut}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RenameParams {
    /// The object or group to rename.
    pub id: u64,
    /// The new name. Leading and trailing spaces are dropped.
    pub name: String,
}

/// The longest object name `object.rename` takes, in characters.
pub const MAX_NAME_CHARS: usize = 200;

fn run_rename(s: &mut Session, p: RenameParams, _: Origin) -> Result<Value, CommandError> {
    let name = p.name.trim().to_string();
    if name.is_empty() {
        return Err(CommandError::InvalidParams("name must not be empty".into()));
    }
    if name.chars().count() > MAX_NAME_CHARS {
        return Err(CommandError::InvalidParams(format!(
            "name must be at most {MAX_NAME_CHARS} characters"
        )));
    }
    if name.chars().any(char::is_control) {
        return Err(CommandError::InvalidParams(
            "name must be one line of plain text".into(),
        ));
    }
    let id = ObjectId(p.id);
    check_node(&s.doc().document, id)?;
    let doc = &mut s.doc_mut().document;
    match doc.group_node_mut(id) {
        Some(g) => g.name = name.clone(),
        None => object_mut(doc, id)?.name = name.clone(),
    }
    Ok(json!({ "id": p.id, "name": name }))
}

command!(
    ObjectRename,
    id: "object.rename",
    title: "Rename",
    mutates: true,
    params: RenameParams,
    run: run_rename,
    description: "Renames one object or group. The name is one line of text without leading or trailing spaces and must not be empty and at most 200 characters. Renaming to the name the object has changes nothing and records no undo step. Linked copies (see object.copies) each keep their own name. Returns {id, name}.",
);

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct IdsParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DeleteParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Joins this delete to the undo step of the commands just before it that had the same key and the same one object, when nothing else changed the document in between. Only for a single id. The window uses it to remove a new text that ends with nothing to draw.
    pub coalesce_key: Option<String>,
}

fn run_delete(s: &mut Session, p: DeleteParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let st = s.doc_mut();
    for id in &ids {
        st.document.remove(*id);
        st.selection.remove(id);
    }
    if let Some(key) = p.coalesce_key
        && ids.len() == 1
    {
        s.coalesce_with(key, ids.clone());
    }
    Ok(json!({ "deleted": ids_json(&ids) }))
}

command!(
    ObjectDelete,
    id: "object.delete",
    title: "Delete",
    mutates: true,
    params: DeleteParams,
    run: run_delete,
    description: "Deletes objects (one undo step). An empty ids list means the current selection. With coalesce_key and exactly one id, the delete joins the undo step of the commands just before it with the same key and the same object (object.text, object.set_text), when nothing else changed the document in between. A projection of a deleted object (see object.project) becomes a plain object where it is, and the reply lists it in became_plain: [id] (only when there is one); a projection made by shape.move_to_step (its own style none, it cuts only the moved lines) is deleted with its original instead. Returns {deleted: [id]}. In an Auto-copy group (see group.auto_copy), deleting one copy, or one object of a copy, is refused with \"The Auto-copy group makes its copies itself. Set a count or change the frame.\" Delete the whole group, or set its count with group.set_auto_copy.",
);

// ---------------------------------------------------------------- detach

/// Refused: nothing among the given objects follows another one.
const NOTHING_TO_DETACH: &str = "there is no projection or linked outline among the given objects";

fn run_detach(s: &mut Session, p: IdsParams, _: Origin) -> Result<Value, CommandError> {
    let leaves = resolve_ids(s, &p.ids)?;
    let doc = &s.doc().document;
    let tree = doc.tree();
    // Groups given (or holding what is given): projected groups among them
    // and around a detached member become plain groups.
    let given: Vec<ObjectId> = if p.ids.is_empty() {
        s.doc().selection.iter().copied().collect()
    } else {
        p.ids.iter().map(|i| ObjectId(*i)).collect()
    };
    let mut groups: Vec<ObjectId> = doc
        .groups
        .iter()
        .filter(|g| g.projection.is_some())
        .filter(|g| given.iter().any(|id| tree.within(g.id, *id)))
        .map(|g| g.id)
        .collect();
    let projections: Vec<ObjectId> = leaves
        .iter()
        .copied()
        .filter(|id| doc.get(*id).is_some_and(|o| o.projection.is_some()))
        .collect();
    for id in &projections {
        for g in tree.ancestors(*id) {
            if doc.group_node(g).is_some_and(|n| n.projection.is_some()) && !groups.contains(&g) {
                groups.push(g);
            }
        }
    }
    let outlines: Vec<ObjectId> = leaves
        .iter()
        .copied()
        .filter(|id| linked(doc, *id))
        .collect();
    if projections.is_empty() && outlines.is_empty() && groups.is_empty() {
        return Err(CommandError::InvalidParams(NOTHING_TO_DETACH.into()));
    }
    let doc = &mut s.doc_mut().document;
    for g in &groups {
        if let Some(n) = doc.group_node_mut(*g) {
            n.projection = None;
        }
    }
    for id in &projections {
        crate::projection::make_plain(doc, *id);
    }
    let mut skipped = Vec::new();
    for id in &outlines {
        for source in crate::offset::links::detach(doc, *id) {
            if !skipped.contains(&source) {
                skipped.push(source);
            }
        }
    }
    let mut detached = projections;
    detached.extend(outlines);
    detached.extend(groups);
    Ok(json!({
        "detached": ids_json(&detached),
        "skipped_originals": ids_json(&skipped),
    }))
}

command!(
    ObjectDetach,
    id: "object.detach",
    title: "Detach",
    mutates: true,
    params: IdsParams,
    run: run_detach,
    description: "Makes objects that follow another object plain, in one undo step (the window's Detach): a projection (see object.project) stops following its original, and a linked outline (see object.offset) stops following its sources. Each keeps its shape, place, name and own settings. For an outline, what is cut stays the same, as object.detach_offset does: an original it left uncut gets Skip (cut_enabled false), unless another linked outline still leaves it uncut. A projected group given, or one that holds a given projection, becomes a plain group; the projections in it that are not given stay projections. Undo links them again. ids are objects or groups (a group stands for every object in it); an empty list means the current selection. Refused, and nothing changes, when none of them is a projection, a projected group or a linked outline. Returns {detached: [id] (the projections, outlines and projected groups made plain), skipped_originals: [id] (the originals it set to Skip)}.",
);

// ---------------------------------------------------------------- duplicate

/// How far `object.duplicate` moves a copy by default, and how far each
/// paste steps aside from objects it would land on (`object.paste`), mm.
pub(crate) const DUPLICATE_STEP_MM: [f64; 2] = [10.0, 10.0];

fn default_offset() -> [f64; 2] {
    DUPLICATE_STEP_MM
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct DuplicateParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Offset of the copies in mm, [dx, dy]; y points down.
    #[schemars(inner(range(min = -10000, max = 10000)))]
    #[serde(default = "default_offset")]
    pub offset_mm: [f64; 2],
    /// Copies of each object, 1 (default) to 500 in all; copy k is moved by k times offset_mm.
    #[schemars(range(min = 1, max = 500))]
    #[serde(default = "one")]
    pub count: u32,
}

fn one() -> u32 {
    1
}

/// Adds a copy of object `id`, moved by `offset`, with a new id, at the end
/// of the document. The copy shares the original's data (`Arc`s) and
/// keeps its group of linked copies; callers that want an independent copy
/// clear `link_group`. Returns the new id.
fn add_copy(doc: &mut Document, id: ObjectId, offset: Vec2) -> Result<ObjectId, CommandError> {
    let mut copy = object_mut(doc, id)?.clone();
    let new_id = ObjectId(doc.next_id);
    doc.next_id += 1;
    copy.id = new_id;
    // A copy was never cut: it is in the next full send.
    copy.cut_alone = false;
    // A copy of a projection is a plain object where the copy is put,
    // never a second projection of the same original.
    copy.projection = None;
    translate(&mut copy, offset);
    doc.objects.push(copy);
    Ok(new_id)
}

/// Copies `unit` (an object, or a whole group with its nested groups)
/// with new ids at the end of the document; `place` then moves each copied
/// object. The copy sits where the original does in the group tree (in the
/// same group). Objects keep their groups of linked copies, as
/// [`add_copy`]. A copied Auto-arrange group keeps its settings: its frame
/// moves by as much as its first object moved, and its `turned` and
/// `overflow` lists and an Auto-copy group's source name the copies. A
/// copy of a unit an Auto-arrange group turned is listed as turned too, so
/// its own angle stays the original's. Returns the new unit's id.
pub(crate) fn copy_unit(
    doc: &mut Document,
    unit: ObjectId,
    place: &mut dyn FnMut(&mut Object),
) -> Result<ObjectId, CommandError> {
    copy_with(doc, None, unit, place)
}

/// [`copy_unit`] with a tree of `doc` that is right for `unit` (its nested
/// groups and objects): a caller that copies one unit many times builds it
/// once.
pub(crate) fn copy_unit_in(
    doc: &mut Document,
    tree: &Tree,
    unit: ObjectId,
    place: &mut dyn FnMut(&mut Object),
) -> Result<ObjectId, CommandError> {
    copy_with(doc, Some(tree), unit, place)
}

/// [`copy_unit`], with the tree when the caller has one.
fn copy_with(
    doc: &mut Document,
    tree: Option<&Tree>,
    unit: ObjectId,
    place: &mut dyn FnMut(&mut Object),
) -> Result<ObjectId, CommandError> {
    let new_id = copy_nodes(doc, tree, unit, place)?;
    // The copy of a unit the group turned keeps the original's own angle.
    let parent = match doc.get(new_id) {
        Some(o) => o.parent,
        None => doc.group_node(new_id).and_then(|g| g.parent),
    };
    if let Some(a) = parent
        .and_then(|g| doc.group_node_mut(g))
        .and_then(|n| n.auto_arrange.as_mut())
        && a.turned.contains(&unit)
    {
        a.turned.push(new_id);
    }
    Ok(new_id)
}

/// [`copy_unit`] without its note in the parent's `turned` list.
fn copy_nodes(
    doc: &mut Document,
    tree: Option<&Tree>,
    unit: ObjectId,
    place: &mut dyn FnMut(&mut Object),
) -> Result<ObjectId, CommandError> {
    if doc.group_node(unit).is_none() {
        let new_id = add_copy(doc, unit, Vec2::ZERO)?;
        place(object_mut(doc, new_id)?);
        return Ok(new_id);
    }
    let built;
    let tree = match tree {
        Some(t) => t,
        None => {
            built = doc.tree();
            &built
        }
    };
    let groups: Vec<GroupNode> = doc
        .groups
        .iter()
        .filter(|g| tree.within(g.id, unit))
        .cloned()
        .collect();
    let mut map = std::collections::BTreeMap::new();
    for g in &groups {
        map.insert(g.id, doc.take_id());
    }
    for g in &groups {
        doc.groups.push(GroupNode {
            id: map[&g.id],
            name: g.name.clone(),
            parent: if g.id == unit {
                g.parent
            } else {
                g.parent.map(|p| map.get(&p).copied().unwrap_or(p))
            },
            rotation_deg: g.rotation_deg,
            auto_arrange: g.auto_arrange.clone(),
            projection: None,
        });
    }
    // How far each copied object moved from its original.
    let mut moved_by = std::collections::BTreeMap::new();
    for leaf in tree.leaves_of(unit) {
        let new_id = add_copy(doc, leaf, Vec2::ZERO)?;
        let o = object_mut(doc, new_id)?;
        o.parent = o.parent.map(|p| map.get(&p).copied().unwrap_or(p));
        let was = o.transform.center_mm;
        place(o);
        moved_by.insert(leaf, o.transform.center_mm - was);
        map.insert(leaf, new_id);
    }
    // Copied Auto-arrange groups: the frame comes along with the first
    // object (an outline only follows its sources), the stored lists name
    // the copies.
    for g in &groups {
        let Some(a) = &g.auto_arrange else {
            continue;
        };
        let leaves = tree.leaves_of(g.id);
        let first = leaves
            .iter()
            .find(|l| doc.get(**l).is_some_and(|o| o.offset.is_none()))
            .or(leaves.first());
        let d = first
            .and_then(|l| moved_by.get(l))
            .copied()
            .unwrap_or(Vec2::ZERO);
        let remap = |ids: &[ObjectId]| -> Vec<ObjectId> {
            ids.iter().filter_map(|c| map.get(c).copied()).collect()
        };
        let copied = AutoArrange {
            frame: a.frame + d,
            turned: remap(&a.turned),
            overflow: remap(&a.overflow),
            copies: a.copies.map(|c| AutoCopies {
                source: map.get(&c.source).copied().unwrap_or(c.source),
                ..c
            }),
            ..a.clone()
        };
        if let Some(n) = doc.group_node_mut(map[&g.id]) {
            n.auto_arrange = Some(copied);
        }
    }
    Ok(map[&unit])
}

fn run_duplicate(s: &mut Session, p: DuplicateParams, _: Origin) -> Result<Value, CommandError> {
    let (_, units) = resolve_units(s, &p.ids)?;
    if p.count == 0 || u64::from(p.count) * units.len() as u64 > u64::from(MAX_COPIES) {
        return Err(CommandError::InvalidParams(format!(
            "count must be 1 or more, and {MAX_COPIES} copies in all at most"
        )));
    }
    if !p.offset_mm.iter().all(|v| v.is_finite()) {
        return Err(CommandError::InvalidParams(
            "offset_mm must be two numbers".into(),
        ));
    }
    let offset = Vec2::new(p.offset_mm[0], p.offset_mm[1]);
    // The window's ghost preview uses the same function.
    let offsets = placement::step_offsets(offset, p.count);
    // A whole Auto-arrange group lands on the nearest free spot instead.
    let autos: Vec<ObjectId> = {
        let doc = &s.doc().document;
        if crate::auto_group::pass::has_auto(doc) {
            let tree = doc.tree();
            units.iter().copied().filter(|u| tree.is_auto(*u)).collect()
        } else {
            Vec::new()
        }
    };
    let mut free = (!autos.is_empty())
        .then(|| FreeMat::new(&s.doc().document, cutting_area(s).ok(), knife_of(s)));
    let st = s.doc_mut();
    let mut new_ids = Vec::new();
    let mut selection = Vec::new();
    for (k, step) in offsets.iter().enumerate() {
        let mut pairs = Vec::new();
        for unit in &units {
            let shift = match &mut free {
                Some(free) if autos.contains(unit) => {
                    match st
                        .document
                        .group_node(*unit)
                        .and_then(|n| n.auto_arrange.as_ref())
                    {
                        Some(a) => free.shift_for_frame(a.frame, a.spacing_mm, offset),
                        None => offset,
                    }
                }
                _ => *step,
            };
            let mut valid = true;
            let new_id = copy_unit(&mut st.document, *unit, &mut |o| {
                translate(o, shift);
                valid &= o.placement_is_valid();
            })?;
            if let Some(free) = &mut free {
                free.take(&st.document, new_id);
            }
            if !valid {
                return Err(CommandError::Refused(format!(
                    "Copy {} would land more than 1 km from the mat. Make fewer copies or a smaller offset.",
                    k + 1
                )));
            }
            new_ids.push(new_id);
            let copied = unit_leaves(&st.document, new_id);
            pairs.extend(
                unit_leaves(&st.document, *unit)
                    .into_iter()
                    .zip(copied.iter().copied()),
            );
            selection.extend(copied);
        }
        remap_copies(&mut st.document, &pairs);
        crate::bridge::follow::remap_copies(&mut st.document, &pairs);
        // Each copied Auto-copy group gets linked sets of its own.
        copies::new_sets(&mut st.document, &new_ids[new_ids.len() - units.len()..]);
    }
    st.selection = selection.into_iter().collect();
    Ok(json!({ "ids": ids_json(&new_ids) }))
}

/// Where `object.duplicate` and `object.paste` put copies of whole
/// Auto-arrange groups: the free spot of the cutting area nearest to where
/// the offset puts them, keeping the group's spacing from every other
/// visible object.
pub(crate) struct FreeMat {
    area: Option<Rect>,
    /// What a copy keeps clear of: every visible object's box, an
    /// Auto-arrange group by its frame. Copies are added as they come.
    taken: Vec<Rect>,
    /// For each original frame, the frame of its last copy that found no
    /// room: the next one without room goes right of it.
    no_room: Vec<(Rect, Rect)>,
    knife: crate::cutgeom::Knife,
}

impl FreeMat {
    pub(crate) fn new(doc: &Document, area: Option<Rect>, knife: crate::cutgeom::Knife) -> Self {
        let all: Vec<ObjectId> = doc.objects.iter().map(|o| o.id).collect();
        Self {
            area,
            taken: taken_boxes(doc, &all, knife),
            no_room: Vec::new(),
            knife,
        }
    }

    /// How far the copy of an Auto-arrange group with the frame `frame`
    /// and the spacing `spacing_mm` moves: the frame's top-left goes to
    /// the nearest free spot to the frame's top-left moved by `offset`.
    /// Without room, right of the frame (or of the last copy of that
    /// frame without room), `spacing_mm` apart, at the same height.
    pub(crate) fn shift_for_frame(&mut self, frame: Rect, spacing_mm: f64, offset: Vec2) -> Vec2 {
        let f = frame;
        let spot = self.area.and_then(|area| {
            placement::nearest_free_spot(
                area,
                &self.taken,
                f.size().to_vec2(),
                spacing_mm,
                f.origin() + offset,
            )
        });
        let to = spot.unwrap_or_else(|| {
            let last = self
                .no_room
                .iter()
                .find(|(of, _)| *of == f)
                .map_or(f, |(_, last)| *last);
            let at = Point::new(last.x1 + spacing_mm, f.y0);
            let placed = Rect::from_origin_size(at, f.size());
            match self.no_room.iter_mut().find(|(of, _)| *of == f) {
                Some((_, last)) => *last = placed,
                None => self.no_room.push((f, placed)),
            }
            at
        });
        to - f.origin()
    }

    /// Adds the boxes of the new unit `unit` to what later copies keep
    /// clear of.
    fn take(&mut self, doc: &Document, unit: ObjectId) {
        let leaves = unit_leaves(doc, unit);
        let boxes = taken_boxes(doc, &leaves, self.knife);
        self.taken.extend(boxes);
    }
}

/// The boxes of the objects `ids` that a copy keeps clear of: each visible
/// object's box, and for objects in an Auto-arrange group that group's
/// frame, once, instead.
fn taken_boxes(doc: &Document, ids: &[ObjectId], knife: crate::cutgeom::Knife) -> Vec<Rect> {
    let tree = doc.tree();
    let mut frames = BTreeSet::new();
    let mut out = Vec::new();
    for id in ids {
        if let Some(g) = tree.auto_of(*id) {
            // A group whose objects are all hidden takes no place.
            let shown = || {
                tree.leaves_of(g)
                    .iter()
                    .any(|l| doc.get(*l).is_some_and(|o| o.visible))
            };
            if frames.insert(g)
                && shown()
                && let Some(a) = tree.group(g).and_then(|n| n.auto_arrange.as_ref())
            {
                out.push(a.frame);
            }
            continue;
        }
        if let Some(b) = doc
            .get(*id)
            .filter(|o| o.visible)
            .and_then(|o| super::arrange_bounds(o, knife))
        {
            out.push(b);
        }
    }
    out
}

command!(
    ObjectDuplicate,
    id: "object.duplicate",
    title: "Duplicate",
    mutates: true,
    params: DuplicateParams,
    run: run_duplicate,
    description: "Copies objects and moves the copies by offset_mm [dx, dy] (default [10, 10]; mm, origin the 0,0 of the grid printed on the mat, y down), in one undo step. count (default 1) makes that many copies of each object, copy k moved by k times offset_mm, 500 copies in all at most; if a copy would land more than 1 km away, it refuses the whole call and adds nothing. The copies become the selection. A group is copied whole, with its nested groups, as a new group (its id is returned); a copy of an object inside a group joins that group. A copy of a linked copy is a linked copy too: it joins the original's group and shares its source, geometry, trace settings, cut options, scale and file link (object.unlink_copies makes it independent). A linked outline (see object.offset) copied in the same call as all its sources follows their copies; a copy of an outline without all its sources is a plain shape, and a copy of a source alone has no outline. An empty ids list means the current selection. A copy of a whole Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy) keeps its settings, and its frame goes to the free spot of the cutting area nearest to the frame moved by offset_mm, the group's spacing_mm away from every other visible object (another such group counts by its frame); each further copy takes the next nearest spot. With no room the frame goes right of the original frame (or of the last copy without room), the group's spacing_mm apart, at the same height. The group then arranges its objects in the new frame. A copy of an object inside an Auto-arrange group is a member of that group, and the group arranges it. Returns {ids: [new id]}: the first copies of the originals in their order, then the second copies, and so on. Duplicating a copy inside an Auto-copy group (see group.auto_copy) is refused with \"An Auto-copy group only holds copies of its own object.\" Set its count with group.set_auto_copy instead. A copy of a whole Auto-copy group gets linked sets of its own: its copies are linked with each other, not with those of the original group.",
);

// ---------------------------------------------------------------- copies

/// Most copies one `object.copies` call makes.
pub const MAX_COPIES: u32 = 500;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case", deny_unknown_fields)]
pub enum CopiesLayout {
    /// One row to the right of the original.
    #[default]
    Row,
    /// Rows of `columns` cells, filled left to right, then down. The
    /// original is the first cell.
    Grid {
        /// Cells per row, 1 to 501. The window starts with 3.
        #[schemars(range(min = 1, max = 501))]
        columns: u32,
    },
}

fn default_gap() -> f64 {
    5.0
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CopiesParams {
    /// The object or group to copy.
    pub id: u64,
    /// How many copies to add, 1 to 500. The window starts with 5.
    #[schemars(range(min = 1, max = 500))]
    pub count: u32,
    /// "row" (default) or {"grid": {"columns": n}}.
    #[serde(default)]
    pub layout: CopiesLayout,
    /// Gap between neighbouring bounding boxes in mm (default 5), 0 to 1000.
    #[serde(default = "default_gap")]
    #[schemars(range(min = 0, max = 1000))]
    pub gap_mm: f64,
    /// Gap between columns in mm, 0 to 1000; default gap_mm. The window starts with 5.
    #[schemars(range(min = 0, max = 1000))]
    pub gap_x_mm: Option<f64>,
    /// Gap between rows in mm, 0 to 1000; default gap_mm. The window starts with 5.
    #[schemars(range(min = 0, max = 1000))]
    pub gap_y_mm: Option<f64>,
    /// true makes linked copies: they share the source, the geometry, the trace settings, the cut options, the keep mode, the scale and the file link with the original; each keeps its own position, rotation and mirror.
    #[serde(default)]
    pub linked: bool,
}

impl CopiesLayout {
    /// The columns of a grid, `None` for a row.
    pub fn columns(self) -> Option<u32> {
        match self {
            CopiesLayout::Row => None,
            CopiesLayout::Grid { columns } => Some(columns),
        }
    }
}

/// The objects of `leaves` that lie in a whole Auto-copy group within one
/// of `units`. A command that copies units gives their copies the
/// original's sets, linked or not, and then [`copies::new_sets`] on each
/// copy: a copied group gets sets of its own, and the original keeps its
/// sets as they are.
fn in_whole_copy_groups(
    doc: &Document,
    units: &[ObjectId],
    leaves: &[ObjectId],
) -> BTreeSet<ObjectId> {
    if !copies::has_copies(doc) {
        return BTreeSet::new();
    }
    let tree = doc.tree();
    leaves
        .iter()
        .copied()
        .filter(|l| {
            tree.auto_copy_of(*l)
                .is_some_and(|g| units.iter().any(|u| tree.within(g, *u)))
        })
        .collect()
}

fn run_copies(s: &mut Session, p: CopiesParams, _: Origin) -> Result<Value, CommandError> {
    let mw = knife_of(s);
    let gap_x = p.gap_x_mm.unwrap_or(p.gap_mm);
    let gap_y = p.gap_y_mm.unwrap_or(p.gap_mm);
    // The ranges of count, the gaps and the columns are the schema's
    // (checked by the registry before the command runs). JSON has no NaN
    // or infinity; this guards a caller that builds the params in code.
    for (name, v) in [("gap_x_mm", gap_x), ("gap_y_mm", gap_y)] {
        if !v.is_finite() {
            return Err(CommandError::InvalidParams(format!(
                "{name} must be a number"
            )));
        }
    }
    let unit = ObjectId(p.id);
    check_node(&s.doc().document, unit)?;
    // A linked outline is copied with its sources, so each copy has
    // sources to follow. `unit` comes first.
    let units: Vec<ObjectId> = with_sources(&s.doc().document, &[unit]).concat();
    // Linked copies share one source and one size; a pattern's size is
    // its own.
    if p.linked {
        let doc = &s.doc().document;
        let leaves: Vec<ObjectId> = units.iter().flat_map(|u| unit_leaves(doc, *u)).collect();
        refuse_patterns(doc, &leaves).map_err(|e| {
            if leaves.len() > 1 {
                CommandError::Refused(PATTERN_NO_LINKED_COPIES.into())
            } else {
                e
            }
        })?;
    }
    let area = super::area_to_stay_in(s);
    let st = s.doc_mut();
    let leaves: Vec<ObjectId> = units
        .iter()
        .flat_map(|u| unit_leaves(&st.document, *u))
        .collect();
    let in_copy_group = in_whole_copy_groups(&st.document, &units, &leaves);
    // Linked copies: each object links to its own original. An outline
    // never joins a link group: each copy of it follows its own sources.
    let mut link_of = std::collections::BTreeMap::new();
    for leaf in &leaves {
        if in_copy_group.contains(leaf) {
            link_of.insert(*leaf, st.document.get(*leaf).and_then(|o| o.link_group));
            continue;
        }
        let group = (p.linked && !linked(&st.document, *leaf)).then(|| {
            st.document
                .get(*leaf)
                .and_then(|o| o.link_group)
                .unwrap_or_else(|| st.document.new_group_id())
        });
        if group.is_some() {
            object_mut(&mut st.document, *leaf)?.link_group = group;
        }
        link_of.insert(*leaf, group);
    }
    // Measured once: a copy's bounds are the original's, moved. Only what
    // is shown and cut counts for the warning.
    let doc = &st.document;
    let b = common_box(doc, &units, mw).unwrap_or(Rect::ZERO);
    let left = crate::offset::links::left_out(doc);
    // A whole Auto-arrange group counts by its frame: its objects stay
    // inside it, and the ones that do not fit are not cut.
    let tree = doc.tree();
    let mut frames = BTreeSet::new();
    let mut measured: Vec<Rect> = Vec::new();
    for o in leaves.iter().filter_map(|id| doc.get(*id)) {
        let whole = tree
            .auto_of(o.id)
            .filter(|g| units.iter().any(|u| tree.within(*g, *u)));
        if let Some(g) = whole {
            if frames.insert(g)
                && let Some(a) = tree.group(g).and_then(|n| n.auto_arrange.as_ref())
            {
                measured.push(a.frame);
            }
            continue;
        }
        if crate::offset::links::is_cut(o, &left)
            && let Some(b) = placed_bounds(o, mw)
        {
            measured.push(b);
        }
    }
    // The window's ghost preview uses the same function.
    let offsets = placement::grid_offsets(b, p.layout.columns(), p.count, gap_x, gap_y);
    let mut new_ids = Vec::with_capacity(p.count as usize);
    let mut selection = Vec::new();
    let mut outside = Vec::new();
    for (k, offset) in (1..).zip(offsets) {
        let mut copied = Vec::new();
        let mut row = Vec::with_capacity(units.len());
        for u in &units {
            let mut valid = true;
            let id = copy_unit(&mut st.document, *u, &mut |copy| {
                // Without linked, a copy is independent, even of a linked copy.
                copy.link_group = None;
                translate(copy, offset);
                valid &= copy.placement_is_valid();
            })?;
            if !valid {
                return Err(CommandError::Refused(format!(
                    "Copy {k} would land more than 1 km from the mat. Make fewer copies or a smaller gap."
                )));
            }
            row.push(id);
            copied.extend(unit_leaves(&st.document, id));
        }
        let new_id = row[0];
        // The copies of the objects come in the order of `leaves`.
        let pairs: Vec<(ObjectId, ObjectId)> =
            leaves.iter().copied().zip(copied.iter().copied()).collect();
        for (leaf, copy) in &pairs {
            object_mut(&mut st.document, *copy)?.link_group = link_of[leaf];
        }
        remap_copies(&mut st.document, &pairs);
        crate::bridge::follow::remap_copies(&mut st.document, &pairs);
        // Each copied Auto-copy group gets linked sets of its own.
        if !in_copy_group.is_empty() {
            copies::new_sets(&mut st.document, &row);
        }
        if let Some(area) = area
            && measured.iter().any(|m| !inside(*m + offset, area))
        {
            outside.push(new_id);
        }
        new_ids.push(new_id);
        selection.extend(copied);
    }
    st.selection = selection.into_iter().collect();
    Ok(json!({
        "ids": ids_json(&new_ids),
        "outside_area": ids_json(&outside),
        "warnings": outside_warnings(outside.len()),
    }))
}

/// The warning about `n` copies outside the cutting area.
fn outside_warnings(n: usize) -> Vec<String> {
    match n {
        0 => Vec::new(),
        1 => vec![
            "1 copy is outside the cutting area. Move it, or pick a bigger mat, before you cut."
                .into(),
        ],
        n => vec![format!(
            "{n} copies are outside the cutting area. Move them, or pick a bigger mat, before you cut."
        )],
    }
}

command!(
    ObjectCopies,
    id: "object.copies",
    title: "Copies",
    mutates: true,
    params: CopiesParams,
    run: run_copies,
    description: "Adds count copies (1 to 500) of one object or group in one undo step (a group is copied whole, with its nested groups, and laid out by its common box), laid out next to it by its bounding box plus gap_mm (default 5); gap_x_mm and gap_y_mm set the gap between columns and between rows on their own (each defaults to gap_mm). layout \"row\" (default) puts them in a row to the right of the original. layout {\"grid\": {\"columns\": n}} fills rows of n cells left to right, then goes down; the original is the first cell, so copy k sits in column k mod n and row k div n. Units mm, origin the 0,0 of the grid printed on the mat, x right, y down. Copies that land outside the cutting area are still added; they are listed in outside_area and get a warning (none on a roll with Start at the origin on, where the place does not matter). If a copy would land more than 1 km away, it refuses the whole call and adds nothing. Copies keep the original's file link, so a reload of that file updates all of them. linked: true (default false) makes linked copies: they and the original share the source, the geometry, the trace settings, the cut options, the keep mode, the scale and the file link, stored once in the project, so a change of one of these on any of them (object.scale, object.set_cut_options, object.set_keep, object.retrace, object.reload, object.relink, object.unlink) changes all of them in the same undo step; each keeps its own position, rotation, mirror, name and visibility. Copies of a linked copy join its group. object.unlink_copies makes copies independent again. A linked outline (see object.offset) as id is copied together with its sources, laid out by their common box, and each copy of it follows its own copies of the sources; with linked the sources become linked copies and the outline copies never join a link group. ids then lists the outline copies. With linked, a test pattern is refused: linked copies share one size, and a pattern's size is its own; without linked a copy of a pattern is a pattern of its own. A whole Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy) is laid out by its frame, and each copy keeps its settings with its frame moved along. A copy of an object inside an Auto-arrange group is a member of that group, and the group arranges it. Each copy of a whole Auto-copy group (see group.auto_copy) gets linked sets of its own, with linked true or false: its copies are linked with each other, not with those of the original group. The copies become the selection. Returns {ids: [new id], outside_area: [id], warnings}.",
);

// ---------------------------------------------------------------- circular copies

fn default_total_deg() -> f64 {
    360.0
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CircularCopiesParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Instances around the circle, the original included: 2 or more (so count - 1 copies of each object, 500 copies in all at most). The window starts with 6.
    #[schemars(range(min = 2, max = 501))]
    pub count: u32,
    /// The angle the instances spread over in degrees, clockwise on screen (default 360). Not 0, at most 360 either way.
    #[serde(default = "default_total_deg")]
    #[schemars(range(min = -360, max = 360))]
    pub total_deg: f64,
    /// The centre of the circle [x, y] in mm. Default: the centre of the objects' common bounding box.
    #[schemars(inner(range(min = -1e6, max = 1e6)))]
    pub center_mm: Option<[f64; 2]>,
    /// true (default): each copy also turns by its angle, like spokes. false: copies keep the original's rotation.
    #[serde(default = "default_true")]
    pub rotate_copies: bool,
    /// true makes linked copies, as in object.copies: they share the source, the geometry, the trace settings, the cut options, the keep mode, the scale and the file link with their original.
    #[serde(default)]
    pub linked: bool,
}

fn run_circular_copies(
    s: &mut Session,
    p: CircularCopiesParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let mw = knife_of(s);
    let (ids, units) = resolve_units(s, &p.ids)?;
    refuse_patterns(&s.doc().document, &ids)?;
    refuse_auto_pieces(&s.doc().document, &units, |t| t.no_turn)?;
    if p.count < 2 || u64::from(p.count - 1) * units.len() as u64 > u64::from(MAX_COPIES) {
        return Err(CommandError::InvalidParams(format!(
            "count must be 2 or more, and {MAX_COPIES} copies in all at most"
        )));
    }
    // Its range is the schema's; 0 is in it but stacks every copy.
    if p.total_deg == 0.0 {
        return Err(CommandError::InvalidParams(
            "total_deg must not be 0".into(),
        ));
    }
    let pivot = match p.center_mm {
        Some([x, y]) if x.is_finite() && y.is_finite() => Point::new(x, y),
        Some(_) => {
            return Err(CommandError::InvalidParams(
                "center_mm must be two numbers".into(),
            ));
        }
        None => {
            let doc = &s.doc().document;
            let boxes: Vec<Rect> = common_box(doc, &units, mw).into_iter().collect();
            placement::pattern_centre(&boxes).unwrap_or_default()
        }
    };
    let area = super::area_to_stay_in(s);
    let st = s.doc_mut();
    let mut new_ids = Vec::new();
    let mut selection = Vec::new();
    let mut outside = Vec::new();
    // A linked outline is copied with its sources as one piece, so each
    // copy has sources to follow.
    let entries = with_sources(&st.document, &units);
    for entry in &entries {
        let leaves: Vec<ObjectId> = entry
            .iter()
            .flat_map(|u| unit_leaves(&st.document, *u))
            .collect();
        let mut link_of = std::collections::BTreeMap::new();
        for leaf in &leaves {
            // An outline never joins a link group.
            let group = (p.linked && !linked(&st.document, *leaf)).then(|| {
                st.document
                    .get(*leaf)
                    .and_then(|o| o.link_group)
                    .unwrap_or_else(|| st.document.new_group_id())
            });
            if group.is_some() {
                object_mut(&mut st.document, *leaf)?.link_group = group;
            }
            link_of.insert(*leaf, group);
        }
        let doc = &st.document;
        let centre = match entry.as_slice() {
            [unit] => unit_centre(doc, *unit, mw),
            _ => common_box(doc, &leaves, mw)
                .map(|b| b.center())
                .unwrap_or_default(),
        };
        // Measured once; a copy that does not turn is the original, moved.
        let measured: Option<Vec<Rect>> = (!p.rotate_copies).then(|| {
            let left = crate::offset::links::left_out(doc);
            leaves
                .iter()
                .filter_map(|id| doc.get(*id))
                .filter(|o| crate::offset::links::is_cut(o, &left))
                .filter_map(|o| placed_bounds(o, mw))
                .collect()
        });
        // The window's ghost preview uses the same functions.
        let turned =
            placement::circular_copies(centre, pivot, p.count, p.total_deg, p.rotate_copies);
        for (k, t) in (1..).zip(turned) {
            let mut copied = Vec::new();
            // The copies of the units given in ids; added sources are not
            // listed.
            let mut given = Vec::new();
            for unit in entry {
                let mut valid = true;
                let new_id = copy_unit(&mut st.document, *unit, &mut |copy| {
                    copy.link_group = None;
                    let c = copy.transform.center_mm;
                    copy.transform.center_mm = placement::carried(c, centre, t);
                    copy.transform.rotation_deg =
                        normalize_deg(copy.transform.rotation_deg + t.rotate_deg);
                    valid &= copy.placement_is_valid();
                })?;
                if !valid {
                    return Err(CommandError::Refused(format!(
                        "Copy {k} would land more than 1 km from the mat. Make fewer copies or pick a centre closer to the objects."
                    )));
                }
                turn_groups(&mut st.document, new_id, t.rotate_deg);
                copied.extend(unit_leaves(&st.document, new_id));
                if units.contains(unit) {
                    given.push(new_id);
                }
            }
            let pairs: Vec<(ObjectId, ObjectId)> =
                leaves.iter().copied().zip(copied.iter().copied()).collect();
            for (leaf, copy) in &pairs {
                object_mut(&mut st.document, *copy)?.link_group = link_of[leaf];
            }
            remap_copies(&mut st.document, &pairs);
            crate::bridge::follow::remap_copies(&mut st.document, &pairs);
            if let Some(area) = area {
                let offset = t.center - centre;
                let doc = &st.document;
                let off = match &measured {
                    Some(m) => m.iter().any(|b| !inside(*b + offset, area)),
                    None => {
                        let left = crate::offset::links::left_out(doc);
                        copied
                            .iter()
                            .filter_map(|id| doc.get(*id))
                            .filter(|o| crate::offset::links::is_cut(o, &left))
                            .filter_map(|o| placed_bounds(o, mw))
                            .any(|b| !inside(b, area))
                    }
                };
                if off {
                    outside.extend(&given);
                }
            }
            new_ids.extend(&given);
            selection.extend(copied);
        }
    }
    st.selection = selection.into_iter().collect();
    Ok(json!({
        "ids": ids_json(&new_ids),
        "center_mm": [pivot.x, pivot.y],
        "outside_area": ids_json(&outside),
        "warnings": outside_warnings(outside.len()),
    }))
}

/// The point a unit turns about on its own: an object's centre, a
/// group's box centre (of what is cut).
pub(crate) fn unit_centre(doc: &Document, unit: ObjectId, mw: crate::cutgeom::Knife) -> Point {
    match doc.get(unit) {
        Some(o) => o.transform.center_mm,
        None => common_box(doc, &unit_leaves(doc, unit), mw)
            .map(|b| b.center())
            .unwrap_or_default(),
    }
}

/// Adds `degrees` to the own angle of group `unit` and of every group in
/// it (see [`GroupNode::rotation_deg`]). Nothing for an object.
pub(crate) fn turn_groups(doc: &mut Document, unit: ObjectId, degrees: f64) {
    if doc.group_node(unit).is_none() {
        return;
    }
    let tree = doc.tree();
    for g in &mut doc.groups {
        if tree.within(g.id, unit) {
            g.rotation_deg = normalize_deg(g.rotation_deg + degrees);
        }
    }
}

command!(
    ObjectCircularCopies,
    id: "object.circular_copies",
    title: "Circular pattern",
    mutates: true,
    params: CircularCopiesParams,
    run: run_circular_copies,
    description: "Copies objects around a circle in one undo step, like the numbers on a clock. count is the number of instances with the original (2 or more; 500 copies in all at most). total_deg (default 360, not 0, at most 360 either way) is the angle they spread over, clockwise on screen with y down: a full turn divides by count, so 4 over 360 puts copies at 90, 180 and 270; a smaller arc divides by count - 1, so the last copy sits at its end (3 over 180 puts copies at 90 and 180). center_mm [x, y] is the centre of the circle; the default is the centre of the objects' common bounding box. Units mm, origin the 0,0 of the grid printed on the mat, x right, y down. Each object's centre turns about the centre of the circle; a whole group is copied as a new group and turns as one piece about the centre of its box. rotate_copies (default true) also turns each copy by its angle; false keeps the original's rotation. linked (default false) makes linked copies with the same rules as object.copies: a copy shares the source, the geometry, the trace settings, the cut options, the keep mode, the scale and the file link with its original, and keeps its own position, rotation, mirror, name and visibility; copies of a linked copy join its group. Without linked the copies are independent. A linked outline (see object.offset) in ids is copied together with its sources as one piece about the centre of their common box, and each copy of it follows its own copies of the sources; with linked the sources become linked copies and the outline copies never join a link group. ids lists the copies of the objects and groups given in ids, not of sources added this way. Copies outside the cutting area are still added; they are listed in outside_area and get a warning (none on a roll with Start at the origin on, where the place does not matter). If a copy would land more than 1 km away, it refuses the whole call and adds nothing. An empty ids list means the current selection. The copies become the selection. Refused when ids hold a test pattern (see tools.test_patterns): it is always cut at its true size and the right way round. An Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy), or a group that holds one, is refused with \"An Auto-arrange group places its objects itself. Mirror or turn the objects inside it.\" (an Auto-copy group: \"An Auto-copy group places its copies itself. Turn or mirror one object inside it, and every copy follows.\") Returns {ids: [new id], center_mm: [x, y], outside_area: [id], warnings}; ids lists the copies unit by unit (all copies of the first given unit, in turn order, then those of the next), and for a linked outline only the outline copies, not the sources copied with it.",
);

// ---------------------------------------------------------------- link copies

/// Which design a source is: whether it is a picture, the page of a PDF
/// and the embedded file, whatever its settings.
fn design_of(source: &Source) -> (bool, u32, &[u8]) {
    match source {
        Source::Svg { bytes, .. } | Source::Dxf { bytes, .. } => (false, 0, bytes),
        Source::Pdf { bytes, page, .. } => (false, *page, bytes),
        Source::Raster { bytes, .. } => (true, 0, bytes),
    }
}

fn run_link(s: &mut Session, p: IdsParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    refuse_patterns(&s.doc().document, &ids)?;
    let doc = &mut s.doc_mut().document;
    let lead_id = ids[0];
    // Members of a group that one of the ids is in come along.
    let mut all: Vec<ObjectId> = Vec::new();
    for id in &ids {
        for m in doc.members(*id) {
            if !all.contains(&m) {
                all.push(m);
            }
        }
    }
    if all.iter().any(|id| linked(doc, *id)) {
        return Err(CommandError::Refused(OUTLINE_NO_LINK.into()));
    }
    let bridges = all
        .iter()
        .filter(|id| doc.get(**id).is_some_and(|o| o.bridge.is_some()))
        .count();
    if bridges > 0 && bridges < all.len() {
        return Err(CommandError::Refused(super::bridge::NO_LINK.into()));
    }
    if all.len() < 2 {
        return Err(CommandError::InvalidParams(
            "linking needs at least 2 objects".into(),
        ));
    }
    let lead = doc.get(lead_id).cloned().expect("resolved above");
    for id in &all {
        let o = doc.get(*id).expect("resolved above");
        // By value: two imports of one file hold equal bytes in two Arcs.
        if design_of(&o.source) != design_of(&lead.source) {
            return Err(CommandError::InvalidParams(format!(
                "object {} does not have the same source as object {}; only copies of the same SVG or image, or of the same page of a PDF, can be linked",
                id.0, lead_id.0
            )));
        }
    }
    let group = lead.link_group.unwrap_or_else(|| doc.new_group_id());
    for id in &all {
        let o = object_mut(doc, *id)?;
        o.link_group = Some(group);
        if *id != lead_id {
            o.take_shared(&lead);
        }
    }
    let members = doc.group_members(group);
    Ok(json!({ "group": group.0, "ids": ids_json(&members) }))
}

command!(
    ObjectLink,
    id: "object.link",
    title: "Link copies",
    mutates: true,
    params: IdsParams,
    run: run_link,
    description: "Makes objects linked copies of the first one in ids, in one undo step. They must have the same source (the same SVG or image content or the same page of a PDF, for example copies or two imports of one file); otherwise it refuses and changes nothing. Every object takes the first one's shared fields: the source with its trace settings, the geometry, the cut options, the keep mode, the scale and the file link. Each keeps its own position, rotation, mirror, name and visibility; new geometry stays anchored to the object's page frame and a new scale keeps the object's own centre (mm, origin the 0,0 of the grid printed on the mat, y down). Objects that are linked copies already bring their whole group along. From then on a change of a shared field on one member (object.scale, object.set_cut_options, object.set_keep, object.retrace, object.reload, object.relink, object.unlink) changes all of them. Needs 2 or more objects. An empty ids list means the current selection. Refused when ids hold a test pattern (see tools.test_patterns): it is always cut at its true size and the right way round. Refused when ids hold a linked outline (see object.offset): it follows its original and never joins linked copies. Returns {group, ids: [every member]}. With an object of an Auto-copy group (see group.auto_copy) first in ids, the other objects join its set: they become its linked copies (the same shapes, scale and cut options) and stay where they are, outside the group. With an object of an Auto-copy group later in ids it would leave its own set, and that is refused with \"The copies of an Auto-copy group stay linked. Turn it into a normal group or ungroup it first to unlink them.\"",
);

fn run_unlink_copies(s: &mut Session, p: IdsParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let doc = &mut s.doc_mut().document;
    let mut out = Vec::new();
    for id in &ids {
        let o = object_mut(doc, *id)?;
        if o.link_group.take().is_some() {
            out.push(*id);
        }
    }
    Ok(json!({ "ids": ids_json(&out) }))
}

command!(
    ObjectUnlinkCopies,
    id: "object.unlink_copies",
    title: "Unlink copy",
    mutates: true,
    params: IdsParams,
    run: run_unlink_copies,
    description: "Makes linked copies independent again, in one undo step. Each object keeps everything it had (source, trace settings, geometry, cut options, scale, file link, position, rotation and mirror; mm, origin the 0,0 of the grid printed on the mat), but from then on a change to it no longer changes the others, and theirs no longer change it. The other members stay linked to each other; a group left with one member is no group. This does not forget the file: object.unlink does that. Objects that are not linked copies are skipped. An empty ids list means the current selection. Returns {ids: [ids that were unlinked]}. Copies in an Auto-copy group (see group.auto_copy) are refused with \"The copies of an Auto-copy group stay linked. Turn it into a normal group or ungroup it first to unlink them.\"",
);

// ---------------------------------------------------------------- move

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MoveParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Relative move along x in mm (right is positive), at most 10000 either way.
    #[schemars(range(min = -10000, max = 10000))]
    pub dx_mm: Option<f64>,
    /// Relative move along y in mm (down is positive), at most 10000 either way.
    #[schemars(range(min = -10000, max = 10000))]
    pub dy_mm: Option<f64>,
    /// Absolute target [x, y] in mm for the centre of the objects' common bounding box. Do not combine with dx_mm/dy_mm or x_mm/y_mm. At most 1 km (1000000 mm) either way.
    #[schemars(inner(range(min = -1e6, max = 1e6)))]
    pub center_mm: Option<[f64; 2]>,
    /// Absolute target in mm for the left edge of the objects' common bounding box (of the placed, rotated shapes). A missing y_mm keeps the box's top where it is. Do not combine with dx_mm/dy_mm or center_mm. At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub x_mm: Option<f64>,
    /// Absolute target in mm for the top edge of the objects' common bounding box. A missing x_mm keeps the box's left edge where it is. At most 1 km (1000000 mm) either way.
    #[schemars(range(min = -1e6, max = 1e6))]
    pub y_mm: Option<f64>,
    /// Merges this move into the undo step of the move just before it when that one had the same key and the same ids and nothing else changed the document in between. For a burst of small moves (arrow-key nudges) that the person undoes as one.
    pub coalesce_key: Option<String>,
}

fn run_move(s: &mut Session, p: MoveParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    // A member of an Auto-arrange group stays where its group puts it.
    let doc = &s.doc().document;
    let units = units_named(doc, &p.ids, &ids);
    refuse_members(doc, &units)?;
    let relative = p.dx_mm.is_some() || p.dy_mm.is_some();
    let corner = p.x_mm.is_some() || p.y_mm.is_some();
    // The box the window shows: hidden objects do not count.
    let common =
        |s: &Session| common_box(&s.doc().document, &units, knife_of(s)).unwrap_or(Rect::ZERO);
    let delta = match (relative, p.center_mm, corner) {
        (false, None, false) => {
            return Err(CommandError::InvalidParams(
                "give dx_mm/dy_mm for a relative move, or center_mm or x_mm/y_mm for an absolute one"
                    .into(),
            ));
        }
        (true, None, false) => Vec2::new(p.dx_mm.unwrap_or(0.0), p.dy_mm.unwrap_or(0.0)),
        (false, Some([x, y]), false) => Point::new(x, y) - common(s).center(),
        (false, None, true) => {
            let b = common(s);
            Vec2::new(
                p.x_mm.map_or(0.0, |x| x - b.x0),
                p.y_mm.map_or(0.0, |y| y - b.y0),
            )
        }
        _ => {
            return Err(CommandError::InvalidParams(
                "give only one of dx_mm/dy_mm, center_mm and x_mm/y_mm".into(),
            ));
        }
    };
    if !(delta.x.is_finite() && delta.y.is_finite()) {
        return Err(CommandError::InvalidParams(
            "the target must be a finite number".into(),
        ));
    }
    // The delta is the shown box's; an outline moves through its sources.
    let doc = &mut s.doc_mut().document;
    for id in redirect(doc, &ids) {
        translate(object_mut(doc, id)?, delta);
    }
    if let Some(key) = p.coalesce_key {
        s.coalesce_with(key, ids.clone());
    }
    Ok(json!({ "ids": ids_json(&ids), "moved_by_mm": [delta.x, delta.y] }))
}

command!(
    ObjectMove,
    id: "object.move",
    title: "Move",
    mutates: true,
    params: MoveParams,
    run: run_move,
    description: "Moves objects. Either relative with dx_mm and dy_mm (a missing one is 0), or absolute: center_mm [x, y] puts the centre of the objects' common bounding box there, and x_mm and/or y_mm put its top-left corner there (the box of the placed, rotated shapes, as the window's X and Y fields show it; a missing one keeps that edge). For a test pattern on its own the window shows its page instead; use dx_mm and dy_mm to move it by the shown amount. Several objects move as one, so their layout stays. Units mm, origin the 0,0 of the grid printed on the mat, x right, y down. Each move is one undo step, except with coalesce_key: a move with the same key and the same ids as the move just before it, with no other change of the document in between, joins that move's undo step (the window's arrow-key nudges do this). A burst that ends where it started leaves no undo step. A linked outline (see object.offset) moves through its sources: the move is worked out from the box of the given objects, the outline's as shown, and then moves its sources; the outline follows them. An empty ids list means the current selection. A whole Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy) counts by its frame, and its frame moves with its objects. An object inside an Auto-arrange group or an Auto-copy group (see group.auto_copy) cannot be moved on its own: refused with \"The Auto-arrange group places this object. Move the group, or take the object out of it.\" (in an Auto-copy group: \"The Auto-copy group places its copies. Move the whole group, or take a copy other than the original out of it.\") Returns {ids, moved_by_mm: [dx, dy]}. A copy in an Auto-copy group (see group.auto_copy), or an object inside one, is placed by the group and refused too: move the whole group, or take a copy other than the original out with object.move_to_group.",
);

// ---------------------------------------------------------------- scale

#[derive(Debug, Clone, Copy, Default, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum Anchor {
    #[default]
    Center,
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
    /// The middle of the top edge.
    Top,
    /// The middle of the bottom edge.
    Bottom,
    /// The middle of the left edge.
    Left,
    /// The middle of the right edge.
    Right,
}

impl Anchor {
    pub(crate) fn point(self, r: Rect) -> Point {
        match self {
            Anchor::Center => r.center(),
            Anchor::TopLeft => Point::new(r.x0, r.y0),
            Anchor::TopRight => Point::new(r.x1, r.y0),
            Anchor::BottomLeft => Point::new(r.x0, r.y1),
            Anchor::BottomRight => Point::new(r.x1, r.y1),
            Anchor::Top => Point::new(r.center().x, r.y0),
            Anchor::Bottom => Point::new(r.center().x, r.y1),
            Anchor::Left => Point::new(r.x0, r.center().y),
            Anchor::Right => Point::new(r.x1, r.center().y),
        }
    }
}

fn default_true() -> bool {
    true
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ScaleParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Uniform scale factor, for example 2 doubles the size. Do not combine with width_mm/height_mm.
    pub factor: Option<f64>,
    /// Target width of the placed bounding box in mm.
    pub width_mm: Option<f64>,
    /// Target height of the placed bounding box in mm.
    pub height_mm: Option<f64>,
    /// Keep the proportions (default true). With only one of width_mm/height_mm the object scales uniformly; with both it fits inside them.
    #[serde(default = "default_true")]
    pub keep_aspect: bool,
    /// Point of the bounding box that stays fixed (default center).
    #[serde(default)]
    pub anchor: Anchor,
    /// Scale the objects as one group (default false): the common bounding box of all of them scales about its anchor point, so their layout stays. width_mm and height_mm then set the size of that common box; with keep_aspect false they change apart, which needs every object turned by a multiple of 90 degrees.
    #[serde(default)]
    pub group: bool,
}

fn positive(name: &str, v: Option<f64>) -> Result<Option<f64>, CommandError> {
    match v {
        Some(x) if !(x.is_finite() && x > 0.0) => Err(CommandError::InvalidParams(format!(
            "{name} must be greater than 0"
        ))),
        other => Ok(other),
    }
}

fn run_scale(s: &mut Session, p: ScaleParams, _: Origin) -> Result<Value, CommandError> {
    let mw = knife_of(s);
    let ids = resolve_ids(s, &p.ids)?;
    refuse_patterns(&s.doc().document, &ids)?;
    let factor = positive("factor", p.factor)?;
    let width = positive("width_mm", p.width_mm)?;
    let height = positive("height_mm", p.height_mm)?;
    let sized = width.is_some() || height.is_some();
    if factor.is_some() == sized {
        return Err(CommandError::InvalidParams(
            "give either factor, or width_mm and/or height_mm".into(),
        ));
    }
    // A whole Auto-arrange group scales its frame; its objects keep their
    // size and the group arranges them again. Anything else that holds
    // one cannot scale.
    {
        let doc = &s.doc().document;
        if crate::auto_group::pass::has_auto(doc) {
            let units = units_named(doc, &p.ids, &ids);
            let tree = doc.tree();
            if let [g] = units.as_slice()
                && tree.is_auto(*g)
            {
                let g = *g;
                scale_frame(&mut s.doc_mut().document, g, factor, width, height, &p)?;
                return Ok(json!({ "ids": ids_json(&ids) }));
            }
            if let Some(kind) = units.iter().find_map(|u| Kind::held_by(&tree, *u)) {
                return Err(CommandError::Refused(texts(kind).holds_scale.into()));
            }
        }
    }
    // Objects whose shared scale is set already in this command, through
    // a linked copy scaled earlier: one list for the whole command, so a
    // set of linked copies scales once, whether its members sit in groups
    // or not.
    let mut scaled: Vec<ObjectId> = Vec::new();
    let lib = s.fonts();
    if p.group {
        let moved = redirect(&s.doc().document, &ids);
        let m = measure(&s.doc().document, &ids, &moved, mw)?;
        scale_group(s, &moved, factor, width, height, &p, &mut scaled, m)?;
        return Ok(json!({ "ids": ids_json(&ids) }));
    }
    // Each piece on its own: a whole group, or an outline's sources,
    // scale as one piece about their own box, an object about its own.
    let units = units_named(&s.doc().document, &p.ids, &ids);
    let (groups, objects): (Vec<_>, Vec<_>) = pieces(&s.doc().document, &units)
        .into_iter()
        .partition(|piece| !matches!(piece.kind, PieceKind::Object(_)));
    let objects: Vec<ObjectId> = objects.into_iter().flat_map(|piece| piece.leaves).collect();
    // A bridge scaled on its own may refuse a size it has no room for; in
    // a selection it is passed by.
    let alone = groups.is_empty() && objects.len() == 1;
    // Measured first: a linked copy may scale before its turn comes (in a
    // group, or as an object earlier in `ids`).
    let mut olds = Vec::with_capacity(objects.len());
    for id in &objects {
        let doc = &mut s.doc_mut().document;
        olds.push(placed_bounds(object_mut(doc, *id)?, mw).ok_or_else(|| {
            CommandError::InvalidParams(format!("object {} has no geometry to scale", id.0))
        })?);
    }
    // Every group's box too, before anything scales: a linked member
    // scaled with an earlier group must not move a later group's anchor.
    let mut group_olds = Vec::with_capacity(groups.len());
    for piece in groups {
        let m = measure(&s.doc().document, &piece.objects, &piece.leaves, mw)?;
        group_olds.push((piece.leaves, m));
    }
    for (leaves, old) in group_olds {
        scale_group(s, &leaves, factor, width, height, &p, &mut scaled, old)?;
    }
    let doc = &mut s.doc_mut().document;
    for (id, &old) in objects.iter().zip(&olds) {
        if !scaled.contains(id) {
            scale_one(
                doc,
                *id,
                old,
                (factor, width, height),
                p.keep_aspect,
                alone,
                &lib,
            )?;
            // Linked copies share the scale; the others keep their centre.
            super::bridge::spread(doc, *id);
            scaled.extend(doc.members(*id));
        }
        let o = object_mut(doc, *id)?;
        if let Some(new) = placed_bounds(o, mw) {
            translate(o, p.anchor.point(old) - p.anchor.point(new));
        }
    }
    Ok(json!({ "ids": ids_json(&ids) }))
}

/// `object.scale` of the whole Auto-arrange group `g`: its frame gets the
/// factor or the size about `p.anchor`, as an object's box would; its
/// objects keep their size (the arrange pass places them in the new
/// frame).
fn scale_frame(
    doc: &mut Document,
    g: ObjectId,
    factor: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    p: &ScaleParams,
) -> Result<(), CommandError> {
    let Some(a) = doc.group_node(g).and_then(|n| n.auto_arrange.as_ref()) else {
        return Err(CommandError::NotFound(format!(
            "no Auto-arrange or Auto-copy group with id {}",
            g.0
        )));
    };
    let f = a.frame;
    let (w, h) = match factor {
        Some(k) => (f.width() * k, f.height() * k),
        None if p.keep_aspect => {
            let rw = width.map(|w| w / f.width());
            let rh = height.map(|h| h / f.height());
            match (rw, rh) {
                (Some(x), Some(y)) if x <= y => (width.unwrap_or_default(), f.height() * x),
                (Some(_), Some(y)) => (f.width() * y, height.unwrap_or_default()),
                (Some(x), None) => (width.unwrap_or_default(), f.height() * x),
                (None, Some(y)) => (f.width() * y, height.unwrap_or_default()),
                (None, None) => (f.width(), f.height()),
            }
        }
        None => (width.unwrap_or(f.width()), height.unwrap_or(f.height())),
    };
    let at = p.anchor.point(f);
    let probe = p.anchor.point(Rect::new(0.0, 0.0, w, h));
    let (x0, y0) = (at.x - probe.x, at.y - probe.y);
    let frame = Rect::new(x0, y0, x0 + w, y0 + h);
    let changed = AutoArrange { frame, ..a.clone() };
    if !changed.is_valid() {
        return Err(CommandError::InvalidParams(format!(
            "the frame must stay at least {} mm wide and high, with its top-left within {} mm of the mat grid's 0,0",
            flatcraft_core::auto_arrange::MIN_FRAME_MM,
            flatcraft_core::auto_arrange::MAX_FRAME_POS_MM
        )));
    }
    if let Some(a) = doc.group_node_mut(g).and_then(|n| n.auto_arrange.as_mut()) {
        a.frame = frame;
    }
    Ok(())
}

/// Changes the Size of the text `id` by `f` (see [`crate::text::rescale`])
/// and of its linked copies with it. The text keeps its alignment point;
/// each copy changes about its own centre, as a scale would change it.
fn rescale_text(
    doc: &mut Document,
    id: ObjectId,
    f: f64,
    lib: &flatcraft_import::text::library::FontLibrary,
) -> Result<(), CommandError> {
    let group = doc.get(id).and_then(|o| o.link_group);
    let copies: Vec<(ObjectId, Point, Point)> = doc
        .objects
        .iter()
        .filter(|m| m.id != id && group.is_some() && m.link_group == group)
        .map(|m| (m.id, m.transform.center_mm, crate::text::anchor_on_mat(m)))
        .collect();
    crate::text::rescale(object_mut(doc, id)?, f, lib).map_err(crate::text::rescale_error)?;
    doc.spread_shared(id);
    for (mid, centre, at) in copies {
        let m = object_mut(doc, mid)?;
        let want = centre + (at - centre) * f;
        m.transform.center_mm += want - crate::text::anchor_on_mat(m);
    }
    Ok(())
}

/// Scales one object so its placed bounds `old` get the factor or the size
/// (`(factor, width, height)`). A text scaled the same both ways changes
/// its Size instead (its scale stays), with its linked copies. A bridge
/// scales its points; a scale that moves none of them is refused when the
/// bridge is scaled `alone`, and passes it by in a selection.
fn scale_one(
    doc: &mut Document,
    id: ObjectId,
    old: Rect,
    (factor, width, height): (Option<f64>, Option<f64>, Option<f64>),
    keep_aspect: bool,
    alone: bool,
    lib: &flatcraft_import::text::library::FontLibrary,
) -> Result<(), CommandError> {
    let o = object_mut(doc, id)?;
    if o.bridge.is_some() {
        return scale_bridge(o, (factor, width, height), keep_aspect, alone);
    }
    let is_text = o.text.is_some();
    // A line's box has no extent across it: a size asked there is its
    // missing height, whichever way it is turned.
    let is_line = matches!(
        o.basic_shape,
        Some(flatcraft_core::basic_shape::BasicShape::Line { .. })
    );
    {
        let ratio =
            |target: Option<f64>, have: f64, what: &str| -> Result<Option<f64>, CommandError> {
                match target {
                    None => Ok(None),
                    Some(_) if have <= 1e-12 && is_line => Err(CommandError::Refused(
                        crate::basic_shape::LINE_NO_HEIGHT.into(),
                    )),
                    Some(_) if have <= 1e-12 => Err(CommandError::InvalidParams(format!(
                        "object {} has no {what}, so its {what} cannot be set",
                        id.0
                    ))),
                    Some(t) => Ok(Some(t / have)),
                }
            };
        let (fx, fy) = if let Some(f) = factor {
            (f, f)
        } else {
            let rw = ratio(width, old.width(), "width")?;
            let rh = ratio(height, old.height(), "height")?;
            if keep_aspect {
                let f = match (rw, rh) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => 1.0,
                };
                (f, f)
            } else {
                (rw.unwrap_or(1.0), rh.unwrap_or(1.0))
            }
        };
        if o.basic_shape.is_some() {
            return scale_basic_shape(o, fx, fy);
        }
        if fx == fy && is_text {
            return rescale_text(doc, id, fx, lib);
        } else if fx == fy {
            o.transform.scale_x *= fx;
            o.transform.scale_y *= fy;
        } else {
            // Screen axes map to local axes only at multiples of 90 degrees.
            let Some(odd) = odd_quarter(o.transform.rotation_deg) else {
                return Err(CommandError::InvalidParams(format!(
                    "object {} is rotated by {} degrees; width and height can only be set separately at multiples of 90 degrees. Use keep_aspect or a factor",
                    id.0, o.transform.rotation_deg
                )));
            };
            if odd {
                o.transform.scale_x *= fy;
                o.transform.scale_y *= fx;
            } else {
                o.transform.scale_x *= fx;
                o.transform.scale_y *= fy;
            }
        }
    }
    Ok(())
}

/// Scales the basic shape `o` by `fx` across and `fy` down the mat: its
/// settings change (see [`crate::basic_shape::rescale`]) and its scale
/// stays 1. Width and height apart need a turn by a multiple of 90
/// degrees, as for any object.
fn scale_basic_shape(o: &mut Object, fx: f64, fy: f64) -> Result<(), CommandError> {
    let (lx, ly) = if fx == fy {
        (fx, fy)
    } else {
        match odd_quarter(o.transform.rotation_deg) {
            Some(true) => (fy, fx),
            Some(false) => (fx, fy),
            None => {
                return Err(CommandError::InvalidParams(format!(
                    "object {} is rotated by {} degrees; width and height can only be set separately at multiples of 90 degrees. Use keep_aspect or a factor",
                    o.id.0, o.transform.rotation_deg
                )));
            }
        }
    };
    crate::basic_shape::rescale(o, lx, ly).map_err(CommandError::Refused)
}

/// Scales the points of the bridge `o` (its scale stays 1, so its width
/// stays true mm), by `factor`, or so that its placed box gets the width
/// and height asked. The band reaches past the points by the same margin
/// whatever their size, so only the points' part of the box scales. A
/// scale that moves no point is refused with [`super::bridge::NO_HEIGHT`]
/// when the bridge is scaled `alone`, and changes nothing in a selection.
fn scale_bridge(
    o: &mut Object,
    (factor, width, height): (Option<f64>, Option<f64>, Option<f64>),
    keep_aspect: bool,
    alone: bool,
) -> Result<(), CommandError> {
    // Screen factors to the bridge's own axes.
    let local = |o: &Object, fx: f64, fy: f64| -> Result<(f64, f64), CommandError> {
        if fx == fy {
            return Ok((fx, fy));
        }
        match odd_quarter(o.transform.rotation_deg) {
            Some(true) => Ok((fy, fx)),
            Some(false) => Ok((fx, fy)),
            None => Err(CommandError::InvalidParams(format!(
                "object {} is rotated by {} degrees; width and height can only be set separately at multiples of 90 degrees. Use keep_aspect or a factor",
                o.id.0, o.transform.rotation_deg
            ))),
        }
    };
    let (fx, fy) = match factor {
        Some(f) => (f, f),
        None => super::bridge::size_factors(o, width, height, keep_aspect)?,
    };
    let (lx, ly) = local(o, fx, fy)?;
    if !super::bridge::scale_moves(o, lx, ly) {
        // A size asked that differs from the one it has, on an axis the
        // points do not span (the height of a horizontal bridge).
        let band = super::bridge::placed_boxes(o).map(|(b, _)| b);
        let differs = |t: Option<f64>, have: Option<f64>| {
            t.zip(have).is_some_and(|(t, h)| (t - h).abs() > 1e-9)
        };
        let asked = factor.is_some_and(|f| f != 1.0)
            || differs(width, band.map(|b| b.width()))
            || differs(height, band.map(|b| b.height()));
        if alone && asked {
            return Err(CommandError::Refused(super::bridge::NO_HEIGHT.into()));
        }
        return Ok(());
    }
    crate::bridge::object::rescale(o, lx, ly);
    if factor.is_some() {
        return Ok(());
    }
    // Width and height apart turn a slanted segment, which changes how far
    // the band reaches past the points: a few more steps land on the size.
    for _ in 0..8 {
        let (fx, fy) = super::bridge::size_factors(o, width, height, keep_aspect)?;
        if (fx - 1.0).abs() <= 1e-12 && (fy - 1.0).abs() <= 1e-12 {
            break;
        }
        let (lx, ly) = local(o, fx, fy)?;
        crate::bridge::object::rescale(o, lx, ly);
    }
    Ok(())
}

/// Whether a rotation is an odd multiple of 90 degrees (the local axes
/// swap on screen), or `None` when it is no multiple of 90 degrees.
fn odd_quarter(deg: f64) -> Option<bool> {
    let quarter = deg / 90.0;
    let k = quarter.round();
    ((quarter - k).abs() <= 1e-9).then_some((k as i64).rem_euclid(2) == 1)
}

/// The box `object.scale` scales a set of objects by: what is cut of the
/// shown ones (see `box_members`). Every id must exist and have geometry.
fn scale_box(
    doc: &Document,
    ids: &[ObjectId],
    mw: crate::cutgeom::Knife,
) -> Result<Rect, CommandError> {
    for id in ids {
        check_exists(doc, *id)?;
    }
    let mut out: Option<Rect> = None;
    // Hidden objects are not part of the box (see `box_members`).
    for o in super::box_members(doc, ids) {
        let id = o.id;
        let b = placed_bounds(o, mw).ok_or_else(|| {
            CommandError::InvalidParams(format!("object {} has no geometry to scale", id.0))
        })?;
        out = Some(out.map_or(b, |r| r.union(b)));
    }
    out.ok_or_else(|| CommandError::InvalidParams("no objects to scale".into()))
}

/// The box a scale measures by: `shown`, what the person sees (the
/// objects as given, outlines included), and `objects`, the box of what
/// scales (their sources and the other objects).
#[derive(Debug, Clone, Copy)]
struct Measured {
    shown: Rect,
    objects: Rect,
}

/// The [`Measured`] boxes of the objects `given` that scale as
/// `moving` ([`redirect`] of them).
fn measure(
    doc: &Document,
    given: &[ObjectId],
    moving: &[ObjectId],
    mw: crate::cutgeom::Knife,
) -> Result<Measured, CommandError> {
    let mut all = given.to_vec();
    all.extend(moving.iter().filter(|id| !given.contains(id)));
    Ok(Measured {
        shown: scale_box(doc, &all, mw)?,
        objects: scale_box(doc, moving, mw)?,
    })
}

/// `object.scale` with `group`: the common bounding box of all objects
/// scales about its anchor, by one factor, or by a factor along x and one
/// along y when every object is straight. `measured` are the boxes
/// measured before the command changed anything (several groups scale in
/// one command). The shown box hits the factor or the size: a linked
/// outline in it keeps its distance whatever the scale, so the objects
/// scale by what is left once its margin is taken off, and the shown
/// box's anchor stays where it was.
#[allow(clippy::too_many_arguments)]
fn scale_group(
    s: &mut Session,
    ids: &[ObjectId],
    factor: Option<f64>,
    width: Option<f64>,
    height: Option<f64>,
    p: &ScaleParams,
    scaled: &mut Vec<ObjectId>,
    measured: Measured,
) -> Result<(), CommandError> {
    let mw = knife_of(s);
    let lib = s.fonts();
    let doc = &mut s.doc_mut().document;
    let group_box = |doc: &Document| scale_box(doc, ids, mw);
    let (old, shown) = (measured.objects, measured.shown);
    // What an outline adds around the objects, on each side.
    let (left, top) = (old.x0 - shown.x0, old.y0 - shown.y0);
    let (right, bottom) = (shown.x1 - old.x1, shown.y1 - old.y1);
    let ratio = |target: Option<f64>, have: f64, margin: f64, what: &str| match target {
        None => Ok(None),
        Some(_) if have <= 1e-12 => Err(CommandError::InvalidParams(format!(
            "the group has no {what}, so its {what} cannot be set"
        ))),
        Some(t) if t - margin <= 1e-9 => Err(CommandError::InvalidParams(format!(
            "the {what} must be more than {margin:.2} mm: the outline alone takes that much"
        ))),
        Some(t) => Ok(Some((t - margin) / have)),
    };
    let (mx, my) = (left + right, top + bottom);
    let (fx, fy) = match factor {
        // Uniform, the shown box fits inside the factor times its size.
        Some(f) if mx.abs() <= 1e-12 && my.abs() <= 1e-12 => (f, f),
        Some(f) => {
            // A side with no size (a straight line) has nothing to fit:
            // the factor alone sizes it.
            let by = |have: f64, size: f64, margin: f64, what: &str| {
                if have <= 1e-12 {
                    Ok(Some(f))
                } else {
                    ratio(Some(f * size), have, margin, what)
                }
            };
            let rw = by(old.width(), shown.width(), mx, "width")?;
            let rh = by(old.height(), shown.height(), my, "height")?;
            let f = match (rw, rh) {
                (Some(a), Some(b)) => a.min(b),
                (Some(a), None) | (None, Some(a)) => a,
                (None, None) => f,
            };
            (f, f)
        }
        None => {
            let rw = ratio(width, old.width(), mx, "width")?;
            let rh = ratio(height, old.height(), my, "height")?;
            if p.keep_aspect {
                let f = match (rw, rh) {
                    (Some(a), Some(b)) => a.min(b),
                    (Some(a), None) | (None, Some(a)) => a,
                    (None, None) => 1.0,
                };
                (f, f)
            } else {
                (rw.unwrap_or(1.0), rh.unwrap_or(1.0))
            }
        }
    };
    // Width and height apart: every object must be straight, and linked
    // copies in `ids` (which share one scale) turned the same way.
    let mut odd = Vec::with_capacity(ids.len());
    for id in ids {
        let o = object_mut(doc, *id)?;
        let q = odd_quarter(o.transform.rotation_deg);
        // A line follows the group by its ends, whatever its turn.
        let line = super::basic_shape::line_ends(o).is_some();
        if fx != fy && !line {
            let Some(q) = q else {
                return Err(CommandError::InvalidParams(format!(
                    "object {} is turned by {} degrees; a group can change width and height apart only when every object is turned by a multiple of 90 degrees. Use keep_aspect or a factor",
                    id.0, o.transform.rotation_deg
                )));
            };
            let group = o.link_group;
            if group.is_some()
                && ids.iter().zip(&odd).any(|(other, oq)| {
                    *oq != Some(q) && doc.get(*other).is_some_and(|m| m.link_group == group)
                })
            {
                return Err(CommandError::InvalidParams(format!(
                    "object {} is a linked copy turned another way than a copy of it in ids; they share one scale, so width and height cannot change apart. Use keep_aspect or a factor",
                    id.0
                )));
            }
        }
        odd.push(q);
    }
    let anchor = p.anchor.point(old);
    // Texts whose Size changed in this loop, with their linked copies: a
    // copy in `ids` too changed with them, about its own centre.
    let mut resized: Vec<ObjectId> = Vec::new();
    for (id, q) in ids.iter().zip(&odd) {
        let already = scaled.contains(id);
        let o = object_mut(doc, *id)?;
        // A line takes the group's scale at both ends: a segment stays a
        // segment, so it runs between them exactly, its length, turn and
        // centre changing together.
        if !already
            && !resized.contains(id)
            && let Some(ends) = super::basic_shape::line_ends(o)
        {
            let to = |e: Point| {
                let c = e - anchor;
                anchor + Vec2::new(c.x * fx, c.y * fy)
            };
            super::basic_shape::line_between(o, to(ends[0]), to(ends[1]))?;
            continue;
        }
        // A text the same both ways changes its Size, its alignment point
        // moving with the group.
        if !already && fx == fy && o.text.is_some() && !resized.contains(id) {
            let at = crate::text::anchor_on_mat(o);
            rescale_text(doc, *id, fx, &lib)?;
            resized.extend(doc.members(*id));
            let o = object_mut(doc, *id)?;
            o.transform.center_mm += anchor + (at - anchor) * fx - crate::text::anchor_on_mat(o);
            continue;
        }
        // A linked copy scaled earlier in this command keeps that scale
        // and only moves with the group.
        if !already && !resized.contains(id) {
            let (sx, sy) = if *q == Some(true) { (fy, fx) } else { (fx, fy) };
            if o.bridge.is_some() {
                // Its points scale about their centre; its scale stays 1.
                crate::bridge::object::rescale(o, sx, sy);
            } else if o.basic_shape.is_some() {
                // Its settings scale; its scale stays 1.
                crate::basic_shape::rescale(o, sx, sy).map_err(CommandError::Refused)?;
            } else {
                o.transform.scale_x *= sx;
                o.transform.scale_y *= sy;
            }
        }
        let c = o.transform.center_mm - anchor;
        o.transform.center_mm = anchor + Vec2::new(c.x * fx, c.y * fy);
    }
    // Linked copies outside `ids` take the scale and keep their centre.
    // Members inside scaled once each from the same scale, so they agree.
    for id in ids {
        if !scaled.contains(id) {
            super::bridge::spread(doc, *id);
        }
    }
    for id in ids {
        for m in doc.members(*id) {
            if !scaled.contains(&m) {
                scaled.push(m);
            }
        }
    }
    // Cut outlines may not scale exactly (a stroke crossing the auto
    // threshold): put the anchor back where it was. With an outline the
    // shown box keeps its anchor: the objects' box goes where the new
    // shown box, the same margins in, puts it.
    let want = if shown == old {
        anchor
    } else {
        let (w, h) = (old.width() * fx + mx, old.height() * fy + my);
        let at = p.anchor.point(shown);
        let probe = p.anchor.point(Rect::new(0.0, 0.0, w, h));
        let x0 = at.x - probe.x;
        let y0 = at.y - probe.y;
        p.anchor.point(Rect::new(
            x0 + left,
            y0 + top,
            x0 + w - right,
            y0 + h - bottom,
        ))
    };
    let d = want - p.anchor.point(group_box(doc)?);
    for id in ids {
        translate(object_mut(doc, *id)?, d);
    }
    Ok(())
}

command!(
    ObjectScale,
    id: "object.scale",
    title: "Scale",
    mutates: true,
    params: ScaleParams,
    run: run_scale,
    description: "Scales each object on its own (one undo step for all; a whole group counts as one object and scales as one piece about its own box), or with group true all of them as one group about one anchor of their common bounding box, so their layout stays (the canvas does this for a multi-selection). Either a uniform factor, or width_mm and/or height_mm for the placed bounding box in mm. keep_aspect (default true) scales uniformly: with one size given it follows that size, with both it fits inside them. With keep_aspect false only the given sides change; this needs a rotation that is a multiple of 90 degrees (with group, for every object, and linked copies in ids turned the same way). anchor (center, top_left, top_right, bottom_left, bottom_right, or the middle of one edge: top, bottom, left, right; default center) is the point of each bounding box that stays fixed. Origin the 0,0 of the grid printed on the mat, y down. With strokes on auto (see object.set_cut_options), scaling can move a stroke across the auto threshold (by default the blade's minimum feature size, 1.5 mm on a Silhouette) and change how it is cut. Linked copies (see object.copies) share the scale: scaling one scales all members of its group in the same undo step, and each other member keeps its own centre, rotation and mirror; a group with several members in ids scales once, by its first member there. A linked outline (see object.offset) scales through its sources: they scale as one piece, as a group does, and the outline is made again around them at its distance. factor, width_mm, height_mm and anchor apply to the box shown with the outline, so that box gets the size asked for (with a factor, it fits inside the factor times its size). An empty ids list means the current selection. Refused when ids hold a test pattern (see tools.test_patterns): it is always cut at its true size and the right way round. A whole Auto-arrange group (see group.auto_arrange) given alone resizes its frame by factor, width_mm or height_mm (keep_aspect and anchor as for a box); its objects keep their size and the group arranges them again. A group that holds an Auto-arrange or Auto-copy group, or ids with one and other things, is refused with \"An Auto-arrange group can only be scaled on its own. Select just the group, or the objects inside it.\" (an Auto-copy group: \"An Auto-copy group can only be scaled on its own. Select just the group, or one copy inside it.\") An object inside an Auto-arrange group scales on its own, and the group arranges again. Returns {ids}. A text (see object.text) scaled the same both ways (a factor, or keep_aspect) changes its size_mm instead of its scale: its letter spacing scales with it, its scale stays, and it is set again at the new size so its curves stay smooth (with its font missing, its saved outlines are scaled); a size outside 1 to 500 mm is refused with \"A text's size must stay between 1 and 500 mm.\", and a text whose font FlatCraft is still looking for with \"FlatCraft is still looking for the fonts on this computer. Try again in a moment.\" (try again). Width and height changed apart stretch a text as any object. A basic shape (see object.add_basic_shape) changes its settings instead of its scale, which stays 100 %: its width and height (a line its length) scale, and a corner radius scales by the smaller of the two factors, so it always still fits; a size outside 0.5 to 3000 mm is refused with \"A shape's width and height stay between 0.5 and 3000 mm.\" (a line: \"A line stays between 0.5 and 3000 mm long.\"), and a scale that changes only the height of a line on its own with \"A line has no height. Change its length, or turn it.\" With group true a line follows the group by its two ends instead, whatever its turn: a flat line in a height-only scale only moves, a turned one changes length and angle as the box stretches (a length outside 0.5 to 3000 mm is refused as above). In an Auto-copy group (see group.auto_copy), scaling one object scales its linked copies in every copy too, and the group makes or removes copies to fit. Scaling a whole copy that is a group is refused, and so is a scale of one object of a group copy that moves its centre against the other objects (an anchor other than center, or a cut box not centred on the object), with \"The objects inside a copy keep their places. Change one object about its own centre, and every copy follows. To change a whole copy, turn the group into a normal group first.\" Scaling the whole Auto-copy group resizes its frame.",
);

// ---------------------------------------------------------------- rotate

/// What a rotate or mirror of several objects turns about.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum About {
    /// The objects as one group, about the mean of their centres (default).
    #[default]
    Group,
    /// Each object about its own centre.
    Each,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct RotateParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Angle in degrees, clockwise on screen, added to the current rotation, at most 360 either way. Give this or angle_deg. The window starts with 90.
    #[serde(default)]
    #[schemars(range(min = -360, max = 360))]
    pub degrees: Option<f64>,
    /// Absolute angle in degrees, clockwise on screen: every object gets this rotation, each about its own centre. Full turns are removed, so 735 is 15 and -90 is 270. At most 1e9 either way (larger numbers are not exact). Give this or degrees.
    #[serde(default)]
    #[schemars(range(min = -1e9, max = 1e9))]
    pub angle_deg: Option<f64>,
    /// group (default): turn the objects as one group about their common centre, the mean of their centres. each: turn each about its own centre. One object turns about its own centre either way. With angle_deg only each is allowed. The window starts with the Each object switch of the ribbon.
    #[serde(default)]
    pub about: Option<About>,
}

/// The centres of the objects `ids` that exist, in order.
fn centres(doc: &Document, ids: &[ObjectId]) -> Vec<Point> {
    ids.iter()
        .filter_map(|id| doc.get(*id))
        .map(|o| o.transform.center_mm)
        .collect()
}

/// Refuses an angle that is not a number. Its range is the schema's
/// (checked by the registry before the command runs); any angle in it is
/// reduced by full turns into [0, 360).
pub fn check_angle(deg: f64) -> Result<(), CommandError> {
    if !deg.is_finite() {
        return Err(CommandError::InvalidParams(
            "the angle must be a number of degrees".into(),
        ));
    }
    Ok(())
}

fn run_rotate(s: &mut Session, p: RotateParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    refuse_patterns(&s.doc().document, &ids)?;
    let doc = &s.doc().document;
    let units = units_named(doc, &p.ids, &ids);
    refuse_auto_pieces(doc, &units, |t| t.no_turn)?;
    let about = p.about.unwrap_or_default();
    // A relative turn, or an absolute angle that each object gets about
    // its own centre.
    let (degrees, absolute) = match (p.degrees, p.angle_deg) {
        (Some(d), None) => (d, false),
        (None, Some(a)) if about == About::Each || p.about.is_none() => (a, true),
        (None, Some(_)) => {
            return Err(CommandError::InvalidParams(
                "angle_deg turns each object about its own centre; leave out about or use about: each"
                    .into(),
            ));
        }
        _ => {
            return Err(CommandError::InvalidParams(
                "give degrees for a relative turn or angle_deg for an absolute angle, not both"
                    .into(),
            ));
        }
    };
    check_angle(degrees)?;
    let mw = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let pieces = super::pieces(doc, &units);
    // The turn of each piece: relative as given; for an absolute angle an
    // object gets it about its own centre, and a group turns as one piece
    // until its own angle is the given one. An outline's sources turn by
    // what the outline's own angle lacks, so the outline shows the angle.
    let turns: Vec<f64> = pieces
        .iter()
        .map(|piece| match (absolute, piece.kind) {
            (false, _) => degrees,
            (true, PieceKind::Group(g)) => {
                normalize_deg(degrees) - doc.group_node(g).map_or(0.0, |g| g.rotation_deg)
            }
            (true, PieceKind::Outline(o)) => {
                normalize_deg(degrees) - doc.get(o).map_or(0.0, |o| o.transform.rotation_deg)
            }
            (true, PieceKind::Object(_)) => 0.0,
        })
        .collect();
    // The window's ghost preview uses the same function.
    let turn_units: Vec<placement::TurnUnit> = pieces
        .iter()
        .map(|piece| placement::TurnUnit {
            centre: match piece.kind {
                PieceKind::Object(u) | PieceKind::Group(u) => unit_centre(doc, u, mw),
                PieceKind::Outline(_) => {
                    let mut shown = piece.objects.clone();
                    shown.extend(piece.leaves.iter().filter(|id| !piece.objects.contains(id)));
                    common_box(doc, &shown, mw)
                        .map(|b| b.center())
                        .unwrap_or_default()
                }
            },
            members: centres(doc, &piece.leaves),
        })
        .collect();
    let mut out = Vec::new();
    for (k, piece) in pieces.iter().enumerate() {
        let deg = turns[k];
        let moved = if absolute {
            // Each piece on its own, by its own turn.
            placement::rotated_units(&turn_units[k..=k], deg, true).remove(0)
        } else {
            placement::rotated_units(&turn_units, deg, about == About::Each).remove(k)
        };
        for (id, centre) in piece.leaves.iter().zip(moved) {
            let t = &mut object_mut(doc, *id)?.transform;
            t.center_mm = centre;
            t.rotation_deg = if absolute && piece.kind == PieceKind::Object(*id) {
                normalize_deg(degrees)
            } else {
                normalize_deg(t.rotation_deg + deg)
            };
            out.push(json!({
                "id": id.0,
                "rotation_deg": t.rotation_deg,
                "center_mm": [t.center_mm.x, t.center_mm.y],
            }));
        }
        for g in &piece.groups {
            if let Some(g) = doc.group_node_mut(*g) {
                g.rotation_deg = normalize_deg(g.rotation_deg + deg);
            }
        }
    }
    Ok(json!({ "objects": out }))
}

command!(
    ObjectRotate,
    id: "object.rotate",
    title: "Rotate",
    mutates: true,
    params: RotateParams,
    run: run_rotate,
    description: "Rotates objects in one undo step: by degrees, relative to their current rotation, or to angle_deg, an absolute angle every object gets about its own centre (the window's Angle field does this; give one of the two). Positive is clockwise on screen (y points down). degrees is at most 360 either way, angle_deg at most 1e9 either way; full turns are removed, so the stored rotation is in [0, 360) (735 is 15, -90 is 270). about (only with degrees): group | each, default group. With group, several objects turn as one group about their common centre, the mean of the selected objects' centres: each centre turns about that point and each object's own rotation grows by the angle, so the layout turns with them (the window does this for a multi-selection). With each, every object turns about its own centre and the centres stay. One object turns about its own centre either way. A whole group counts as one object: it turns as one piece about the centre of its box, and with angle_deg it turns until its own angle (0 when it was made, see document.state groups) is angle_deg. Objects picked inside a group turn on their own. Positions in mm, origin the 0,0 of the grid printed on the mat. Linked copies (see object.copies) keep their own rotation: only the objects in ids turn. The stored rotation is kept in [0, 360). A linked outline (see object.offset) turns through its sources: they turn as one piece about the centre of their combined box, as a group does, also with about each, and the outline follows them. With angle_deg they turn by angle_deg minus the outline's own angle, so the outline ends at angle_deg. An empty ids list means the current selection. Refused when ids hold a test pattern (see tools.test_patterns): it is always cut at its true size and the right way round. An Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy), or a group that holds one, is refused with \"An Auto-arrange group places its objects itself. Mirror or turn the objects inside it.\" (an Auto-copy group: \"An Auto-copy group places its copies itself. Turn or mirror one object inside it, and every copy follows.\") An object inside an Auto-arrange group may turn on its own; the group then arranges again. Returns {objects: [{id, rotation_deg, center_mm: [x, y]}]}. In an Auto-copy group (see group.auto_copy), turning one object turns its linked copies in every copy too; turning a whole copy that is a group is refused with \"The objects inside a copy keep their places. Change one object about its own centre, and every copy follows. To change a whole copy, turn the group into a normal group first.\"",
);

// ---------------------------------------------------------------- mirror

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MirrorAxis {
    /// Flip left and right (across the vertical line through the centre).
    Horizontal,
    /// Flip top and bottom (across the horizontal line through the centre).
    Vertical,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MirrorParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// horizontal flips left and right, vertical flips top and bottom.
    pub axis: MirrorAxis,
    /// group (default): mirror the objects as one group across the middle of their combined box, which stays in place. each: mirror each across its own centre.
    #[serde(default)]
    pub about: About,
    /// Leave out to flip. true or false sets the result instead: only the objects whose mirror state differs flip, so running it again changes nothing.
    pub mirrored: Option<bool>,
}

fn run_mirror(s: &mut Session, p: MirrorParams, _: Origin) -> Result<Value, CommandError> {
    let mut ids = resolve_ids(s, &p.ids)?;
    refuse_patterns(&s.doc().document, &ids)?;
    let doc = &s.doc().document;
    refuse_auto_pieces(doc, &units_named(doc, &p.ids, &ids), |t| t.no_turn)?;
    if let Some(want) = p.mirrored {
        let doc = &s.doc().document;
        // A whole group flips as one when any member needs to, so its
        // layout stays; loose objects and members picked inside a group
        // flip on their own. An outline's sources flip as one piece when
        // the outline's own mirror state differs: what it shows changes.
        let flips = |id: &ObjectId| doc.get(*id).is_some_and(|o| o.transform.mirror != want);
        let mut keep = Vec::new();
        for piece in pieces(doc, &units_named(doc, &p.ids, &ids)) {
            let needs = match piece.kind {
                PieceKind::Object(u) | PieceKind::Outline(u) => flips(&u),
                PieceKind::Group(_) => piece.objects.iter().any(flips),
            };
            if needs {
                keep.extend(piece.objects);
            }
        }
        ids = keep;
    }
    let units = units_named(&s.doc().document, &p.ids, &ids);
    let mw = knife_of(s);
    let doc = &mut s.doc_mut().document;
    let pieces = pieces(doc, &units);
    // About group: everything as one piece. About each: each piece on its
    // own; a whole group, or an outline's sources, flip across their own
    // box, which stays where it was.
    let sets: Vec<(Vec<ObjectId>, Vec<ObjectId>, bool)> = if p.about == About::Group {
        vec![(redirect(doc, &ids), ids.clone(), true)]
    } else {
        pieces
            .iter()
            .map(|piece| {
                (
                    piece.leaves.clone(),
                    piece.objects.clone(),
                    !matches!(piece.kind, PieceKind::Object(_)),
                )
            })
            .collect()
    };
    for (set, shown, keep_box) in &sets {
        mirror_set(doc, set, shown, p.axis, *keep_box, mw)?;
    }
    // A flipped group's own angle flips as an object's does.
    let flipped: BTreeSet<ObjectId> = pieces
        .iter()
        .flat_map(|piece| piece.groups.clone())
        .collect();
    for g in &mut doc.groups {
        if flipped.contains(&g.id) {
            g.rotation_deg = flipped_deg(g.rotation_deg, p.axis);
        }
    }
    Ok(json!({ "ids": ids_json(&redirect(doc, &ids)) }))
}

/// The angle of a shape turned by `deg` after a mirror along `axis`.
fn flipped_deg(deg: f64, axis: MirrorAxis) -> f64 {
    normalize_deg(match axis {
        MirrorAxis::Horizontal => -deg,
        MirrorAxis::Vertical => 180.0 - deg,
    })
}

/// Mirrors the objects `ids` along `axis`. Several mirror as one piece
/// across the middle of their combined box (of what is cut); one mirrors
/// across its own centre. With `keep_box` the combined box then stays
/// where it was: the design keeps its place on the mat. `shown` are the
/// objects as given, outlines included: when they show more than `ids`
/// (a linked outline is carried by the follow pass), `ids` mirror across
/// the middle of the shown box and land where that box, flipped in place,
/// puts them.
fn mirror_set(
    doc: &mut Document,
    ids: &[ObjectId],
    shown: &[ObjectId],
    axis: MirrorAxis,
    keep_box: bool,
    mw: crate::cutgeom::Knife,
) -> Result<(), CommandError> {
    let group_box = |doc: &Document| common_box(doc, ids, mw);
    let mut all = shown.to_vec();
    all.extend(ids.iter().filter(|id| !shown.contains(id)));
    let wider = all.len() > ids.len();
    let before = keep_box.then(|| group_box(doc)).flatten();
    let shown_box = keep_box.then(|| common_box(doc, &all, mw)).flatten();
    let centre = if wider {
        shown_box.map(|b| b.center())
    } else {
        before.filter(|_| ids.len() >= 2).map(|b| b.center())
    };
    for id in ids {
        let t = &mut object_mut(doc, *id)?.transform;
        if let Some(c) = centre {
            match axis {
                MirrorAxis::Horizontal => t.center_mm.x = 2.0 * c.x - t.center_mm.x,
                MirrorAxis::Vertical => t.center_mm.y = 2.0 * c.y - t.center_mm.y,
            }
        }
        t.mirror = !t.mirror;
        t.rotation_deg = flipped_deg(t.rotation_deg, axis);
    }
    // An object's cut box need not be centred on its centre: move the
    // flipped group so its box is where the flip puts it (where it was,
    // or across the middle of the shown box).
    if let (Some(b), Some(a)) = (before, group_box(doc)) {
        let mut want = b.center();
        if let (true, Some(c)) = (wider, centre) {
            want = Point::new(2.0 * c.x - want.x, 2.0 * c.y - want.y);
        }
        let d = match axis {
            MirrorAxis::Horizontal => kurbo::Vec2::new(want.x - a.center().x, 0.0),
            MirrorAxis::Vertical => kurbo::Vec2::new(0.0, want.y - a.center().y),
        };
        for id in ids {
            translate(object_mut(doc, *id)?, d);
        }
    }
    Ok(())
}

command!(
    ObjectMirror,
    id: "object.mirror",
    title: "Mirror",
    mutates: true,
    params: MirrorParams,
    run: run_mirror,
    description: "Mirrors objects along a screen axis, in one undo step. horizontal flips left and right, vertical flips top and bottom. about: group | each, default group. With group, the objects mirror as one group across the middle of their combined box (of what is cut), and that box stays where it was: the layout flips with them and the design keeps its place on the mat (the window does this for a selection). With each, every object mirrors across its own centre and the centres stay; a whole group counts as one object and mirrors across the middle of its own box, which stays where it was. Positions in mm, origin the 0,0 of the grid printed on the mat, y down. Linked copies (see object.copies) keep their own mirror: only the objects in ids flip. It is a design tool: for material cut from the back, like iron-on vinyl, use job.set_mirror instead, which flips only the cut; an object mirrored here as well comes out mirrored twice. mirrored: true or false makes it absolute: only objects whose mirror state differs flip (a whole group flips as one piece when any of its members differs) (as one group with about group), so a second run changes nothing; leave it out to flip every object. A linked outline (see object.offset) flips through its sources: they flip as one piece across the middle of their combined box, as a group does, also with about each, and the outline follows them. With mirrored they flip only when the outline's own mirror state differs from it. An empty ids list means the current selection. Refused when ids hold a test pattern (see tools.test_patterns): it is always cut at its true size and the right way round. An Auto-arrange group (see group.auto_arrange) or Auto-copy group (see group.auto_copy), or a group that holds one, is refused with \"An Auto-arrange group places its objects itself. Mirror or turn the objects inside it.\" (an Auto-copy group: \"An Auto-copy group places its copies itself. Turn or mirror one object inside it, and every copy follows.\") An object inside an Auto-arrange group may flip on its own; the group then arranges again. Returns {ids} (the objects that flipped). In an Auto-copy group (see group.auto_copy), mirroring one object mirrors its linked copies in every copy too; mirroring a whole copy that is a group is refused with \"The objects inside a copy keep their places. Change one object about its own centre, and every copy follows. To change a whole copy, turn the group into a normal group first.\"",
);

// ---------------------------------------------------------------- cut options

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum CutModeParam {
    /// Every path as drawn (centre lines), whatever its fill or stroke.
    AllLines,
    /// The outline of every visible shape: fills, plus strokes as set by strokes.
    ObjectOutlines,
    /// One outline around overlapping objects that are all in merged_outline (and share their keep mode): the lines where they overlap are not cut.
    MergedOutline,
    /// Only the parts of the outlines that objects in front do not cover.
    VisibleOutline,
}

impl From<CutModeParam> for CutMode {
    fn from(m: CutModeParam) -> Self {
        match m {
            CutModeParam::AllLines => CutMode::AllLines,
            CutModeParam::ObjectOutlines => CutMode::ObjectOutlines,
            CutModeParam::MergedOutline => CutMode::MergedOutline,
            CutModeParam::VisibleOutline => CutMode::VisibleOutline,
        }
    }
}

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum StrokeModeParam {
    /// Outline for strokes at least auto_threshold_mm wide (after scaling; by default the blade's minimum feature size), centre line for thinner ones.
    Auto,
    /// Cut the path itself.
    CentreLine,
    /// Cut around the visible stroke shape, with its corner and end style.
    Outline,
}

impl From<StrokeModeParam> for StrokeMode {
    fn from(m: StrokeModeParam) -> Self {
        match m {
            StrokeModeParam::Auto => StrokeMode::Auto,
            StrokeModeParam::CentreLine => StrokeMode::CentreLine,
            StrokeModeParam::Outline => StrokeMode::Outline,
        }
    }
}

/// Cut options as `document.state` and `object.set_cut_options` report them.
pub(crate) fn cut_json(c: &CutOptions) -> Value {
    let mode = c.mode.key();
    let strokes = match c.strokes {
        StrokeMode::Auto => "auto",
        StrokeMode::CentreLine => "centre_line",
        StrokeMode::Outline => "outline",
    };
    let threshold = match c.auto_threshold_mm {
        Some(t) => json!(t),
        None => json!("blade"),
    };
    let overcut = match c.overcut_mm {
        Some(o) => json!(o),
        None => json!("material"),
    };
    json!({ "mode": mode, "strokes": strokes, "auto_threshold_mm": threshold, "overcut_mm": overcut })
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetCutOptionsParams {
    /// Object ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// What is cut: all_lines, object_outlines, merged_outline or visible_outline. Omit to keep the current value.
    pub mode: Option<CutModeParam>,
    /// How strokes are cut in every mode but all_lines: auto, centre_line or outline. Omit to keep the current value.
    pub strokes: Option<StrokeModeParam>,
    /// Strokes at least this wide in mm (after scaling) are cut as outline in auto, 0.05 to 10, or "blade" to follow the minimum feature size of the plotter's blade (the default). Omit to keep the current value.
    pub auto_threshold_mm: Option<ThresholdParam>,
    /// How far the blade cuts past the start of each closed ring of the object, mm, 0 to 5, or "material" to take the material's overcut (the default). Omit to keep the current value.
    pub overcut_mm: Option<OvercutParam>,
}

/// An overcut: millimetres, or "material".
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum OvercutParam {
    /// The overcut in mm, 0 to 5.
    Mm(#[schemars(range(min = 0.0, max = 5.0))] f64),
    /// Take the material's overcut.
    Material(MaterialWord),
}

/// The word "material".
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MaterialWord {
    Material,
}

/// An Auto threshold: millimetres, or "blade".
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(untagged)]
pub enum ThresholdParam {
    /// The width in mm, 0.05 to 10.
    Mm(#[schemars(range(min = 0.05, max = 10.0))] f64),
    /// Follow the blade of the job's plotter.
    Blade(BladeWord),
}

/// The word "blade".
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum BladeWord {
    Blade,
}

fn run_set_cut_options(
    s: &mut Session,
    p: SetCutOptionsParams,
    _: Origin,
) -> Result<Value, CommandError> {
    if p.mode.is_none()
        && p.strokes.is_none()
        && p.auto_threshold_mm.is_none()
        && p.overcut_mm.is_none()
    {
        return Err(CommandError::InvalidParams(
            "give at least one of mode, strokes, auto_threshold_mm and overcut_mm".into(),
        ));
    }
    if let Some(OvercutParam::Mm(o)) = p.overcut_mm
        && !(0.0..=flatcraft_core::limits::MAX_OVERCUT_MM).contains(&o)
    {
        return Err(CommandError::InvalidParams(format!(
            "overcut_mm must be between 0 and {}, or \"material\"",
            flatcraft_core::limits::MAX_OVERCUT_MM
        )));
    }
    if let Some(ThresholdParam::Mm(t)) = p.auto_threshold_mm
        && !CutOptions::AUTO_THRESHOLD_MM.contains(&t)
    {
        return Err(CommandError::InvalidParams(
            "auto_threshold_mm must be between 0.05 and 10, or \"blade\"".into(),
        ));
    }
    let ids = resolve_ids(s, &p.ids)?;
    let ids = super::bridge::without_bridges(&s.doc().document, &ids, super::bridge::NO_CUT)?;
    // An outline's rebuild sets its own cut options, a threshold too.
    if (p.mode.is_some() || p.strokes.is_some() || p.auto_threshold_mm.is_some())
        && ids.iter().any(|id| linked(&s.doc().document, *id))
    {
        return Err(CommandError::Refused(OUTLINE_CUT_FIXED.into()));
    }
    // A test pattern keeps All lines with no override of strokes or
    // threshold; a value it has already is no change.
    let threshold = p.auto_threshold_mm.map(|t| match t {
        ThresholdParam::Mm(v) => Some(v),
        ThresholdParam::Blade(_) => None,
    });
    for id in &ids {
        let Some(o) = s.doc().document.get(*id) else {
            continue;
        };
        // A text's paths only carry its letters: each edge is cut once,
        // never as the two sides of a stroke.
        if o.text.is_some()
            && (p
                .strokes
                .is_some_and(|m| StrokeMode::from(m) != StrokeMode::CentreLine)
                || threshold.is_some_and(|t| t.is_some()))
        {
            return Err(CommandError::Refused(crate::text::TEXT_CUT_FIXED.into()));
        }
        // Handwriting is drawn once along its strokes.
        if o.handwriting.is_some()
            && (p
                .mode
                .is_some_and(|m| CutMode::from(m) != CutMode::AllLines)
                || p.strokes
                    .is_some_and(|m| StrokeMode::from(m) != StrokeMode::CentreLine)
                || threshold.is_some_and(|t| t.is_some()))
        {
            return Err(CommandError::Refused(crate::handwriting::CUT_FIXED.into()));
        }
        // A Centre line text is cut along its lines.
        if o.text
            .as_ref()
            .is_some_and(|t| t.draw == flatcraft_core::text::Draw::CentreLine)
            && p.mode
                .is_some_and(|m| CutMode::from(m) != CutMode::AllLines)
        {
            return Err(CommandError::Refused(crate::text::CENTRE_CUT_FIXED.into()));
        }
        if o.test_pattern.is_none() {
            continue;
        }
        if p.mode
            .is_some_and(|m| CutMode::from(m) != CutMode::AllLines)
            || p.strokes
                .is_some_and(|m| StrokeMode::from(m) != StrokeMode::Auto)
            || threshold.is_some_and(|t| t.is_some())
        {
            return Err(CommandError::Refused(PATTERN_CUT_FIXED.into()));
        }
    }
    let doc = &mut s.doc_mut().document;
    let mut out = Vec::new();
    let mut done = Vec::new();
    for id in &ids {
        if done.contains(id) {
            continue;
        }
        let o = object_mut(doc, *id)?;
        // A line has no inside, it is cut along itself: its mode and strokes are
        // passed by (`LINE_CUT_FIXED`), the rest still applies.
        let line = matches!(
            o.basic_shape,
            Some(flatcraft_core::basic_shape::BasicShape::Line { .. })
        );
        let c = &mut o.cut;
        if let Some(m) = p.mode.filter(|_| !line) {
            c.mode = m.into();
        }
        if let Some(m) = p.strokes.filter(|_| !line) {
            c.strokes = m.into();
        }
        match p.auto_threshold_mm {
            Some(ThresholdParam::Mm(t)) => c.auto_threshold_mm = Some(t),
            Some(ThresholdParam::Blade(_)) => c.auto_threshold_mm = None,
            None => {}
        }
        match p.overcut_mm {
            Some(OvercutParam::Mm(o)) => c.overcut_mm = Some(o),
            Some(OvercutParam::Material(_)) => c.overcut_mm = None,
            None => {}
        }
        let c = *c;
        // Linked copies share the cut options.
        doc.spread_shared(*id);
        for m in doc.members(*id) {
            out.push(json!({ "id": m.0, "cut": cut_json(&c) }));
            done.push(m);
        }
    }
    Ok(json!({ "objects": out }))
}

command!(
    ObjectSetCutOptions,
    id: "object.set_cut_options",
    title: "Cut options",
    mutates: true,
    params: SetCutOptionsParams,
    run: run_set_cut_options,
    description: "Sets what is cut of each object (one undo step). mode: all_lines cuts every path as drawn (its centre line), whatever its fill or stroke; object_outlines (default) cuts the outline of every visible shape: fills, plus strokes as set by strokes; merged_outline welds: shown, cut objects in merged_outline whose painted shapes overlap (also through a chain of others) and that have the same keep mode are cut as one outline around all of them, so the lines where they overlap are not cut and holes stay holes, and lines without area (centre-line strokes) are cut only where they leave the merged shape; all its pieces belong to the backmost object of the weld (the first in document order), so that object's keep mode counts, and objects with another keep mode do not weld; use it for overlapping letters or shapes that should come out as one piece; visible_outline cuts only what is seen: objects later in the document lie in front (and later paths of one object in front of its earlier ones; object.reorder changes the order of objects), every shown object with painted area (fill, or a stroke cut as outline) covers what lies behind it whatever its own mode, also when it is skipped, and only objects in visible_outline leave the covered parts out, so an edge two shapes share is cut once, by the one in front; a ring nothing covers stays closed, clipped rings become open paths; use it for layered designs like a sticker with a front layer. Merging and covering work across any objects, grouped or not, linked copies too; hidden objects never weld or cover. strokes: auto (default) cuts strokes at least auto_threshold_mm wide (default \"blade\": the minimum feature size of the plotter's blade, 1.5 mm on a Silhouette, so a stroke outlined by default is never a hairline in document.check, and it follows a change of plotter; or a number from 0.05 to 10; measured after scaling) around their outline and thinner ones as centre line; centre_line cuts the path itself; outline cuts around the visible stroke shape with its corner and end style (sharp miter corners stay sharp). A path with a fill and an outline stroke is cut along the edge of fill and stroke together; holes stay holes. In all_lines and object_outlines, different paths that overlap are each cut completely. overcut_mm: how far the blade cuts past the start of each closed ring of the object so the cut closes for sure, 0 to 5 mm, or \"material\" (the default) to take the material's overcut. A test pattern (see tools.test_patterns) is always cut in all_lines with strokes auto and the blade threshold: a change of mode, strokes or auto_threshold_mm on it is refused (the whole call), its overcut_mm can change. Fields you omit keep their value; give at least one. Traced images are fills; the line mode only normalises their outlines (direction and start point), what is cut stays the same. A filled path with a centre-line stroke is cut along the edge of its fill. Linked copies (see object.copies) share their cut options, so setting them on one sets them on all members of its group, in the same undo step. A linked outline (see object.offset) is cut along its line and its rebuild sets its cut options: mode, strokes or auto_threshold_mm on one is refused (the whole call) and nothing changes; a group counts with every object in it, so a group that holds its own outline is refused for these too. An outline's overcut_mm can be set. Each path of a text (see object.text) is cut once, around the letters or along their centre lines: its strokes stay centre_line and its threshold stays blade, and a change of either is refused with \"Each path of a text is cut once, around the letters or along their centre lines, so its strokes and stroke threshold stay as they are. Its overcut_mm works, and its line mode too while it is drawn as an outline.\" A text drawn as centre_line is cut in all_lines: another mode for it is refused with \"Centre line text is cut along its lines. Switch the text to Outline to cut around the letters (a single-line font is cut along its strokes either way).\" A handwriting (see object.handwriting) is drawn once along its strokes (all_lines, strokes centre_line, threshold blade): a change of mode, strokes or auto_threshold_mm on it is refused with \"Handwriting is drawn once along its strokes, so its line mode and strokes stay as they are. Convert it to paths to change them.\", its overcut_mm works. A line made with object.add_basic_shape has no inside and is cut along itself (all_lines, strokes centre_line; its line style sets how): mode and strokes are passed by for it (the window shows \"A line has no inside, so its line mode and strokes stay as they are. It starts as a fold line; Line style sets how it is cut.\"), while its auto_threshold_mm and overcut_mm still change, and the other objects named take all the values. An empty ids list means the current selection. Returns {objects: [{id, cut: {mode, strokes, auto_threshold_mm, overcut_mm}}]}, with every changed object, linked copies included.",
);

// ---------------------------------------------------------------- keep

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum KeepParam {
    /// Keep the cut shapes (a sticker): the outside and the holes are waste.
    Pieces,
    /// Keep the sheet (a stencil): the cut shapes fall out and are waste.
    Stencil,
    /// Keep both sides: the shapes and the sheet around them.
    Both,
}

impl From<KeepParam> for KeepMode {
    fn from(k: KeepParam) -> Self {
        match k {
            KeepParam::Pieces => KeepMode::Pieces,
            KeepParam::Stencil => KeepMode::Stencil,
            KeepParam::Both => KeepMode::Both,
        }
    }
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetKeepParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// What is kept after cutting: pieces, stencil or both.
    pub keep: KeepParam,
}

fn run_set_keep(s: &mut Session, p: SetKeepParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let ids = super::bridge::without_bridges(&s.doc().document, &ids, super::bridge::NO_CUT)?;
    set_keep(s, &ids, p.keep.into())
}

/// Sets `keep` on the objects `ids` and their linked copies, for
/// `object.set_keep` and `object.keep_at`.
fn set_keep(s: &mut Session, ids: &[ObjectId], keep: KeepMode) -> Result<Value, CommandError> {
    let doc = &mut s.doc_mut().document;
    let mut out = Vec::new();
    for id in ids {
        if out.contains(&id.0) {
            continue;
        }
        object_mut(doc, *id)?.keep = keep;
        // Linked copies share the keep mode.
        doc.spread_shared(*id);
        out.extend(doc.members(*id).into_iter().map(|m| m.0));
    }
    // What the new mode means for these objects: the stencil hints.
    let changed: Vec<ObjectId> = out.iter().map(|i| ObjectId(*i)).collect();
    let mut report = report_of(s, &changed, Vec::new());
    report
        .issues
        .retain(|i| i.code == report::Code::FloatingIslands);
    Ok(json!({ "ids": out, "keep": keep.key(), "report": report.to_json() }))
}

command!(
    ObjectSetKeep,
    id: "object.set_keep",
    title: "Keep",
    mutates: true,
    params: SetKeepParams,
    run: run_set_keep,
    description: "Sets what is kept after cutting each object, in one undo step. The plan keeps the blade's lead-ins and corner overshoots in the waste and never in what is kept, and weed lines and the weed box cut only waste. keep: pieces (default) keeps the cut shapes, like a sticker: the outside and the holes are waste. stencil keeps the sheet, like a stencil: the cut shapes fall out and are waste, the rest of the cutting area is kept, so weeding cuts nothing outside them. both keeps both sides of its cuts: its shapes, the middle of a letter like O and the sheet around it all stay, so its own cuts only turn the blade in place and no lead-in, overshoot or weed line lands on that sheet. A stencil with a cut outer frame is pieces (the framed sheet is the piece). Across objects: a piece of a pieces or both object is kept; all stencil and both objects share one kept sheet, which each stencil's shapes cut out of, and a hole of a pieces object is cut free of that sheet, so it stays waste. A pieces object on that sheet keeps both sides of its outline, as a sticker on a stencil does. In stencil mode the middle of an O stays on the sheet: on a backing sheet the transfer tape lifts it with the stencil; on a material without backing (paper, cardstock) it falls out, and the report says so (floating_islands, warning). A group id sets every object in the group. Linked copies (see object.copies) share their keep mode, so setting it on one sets it on all members of its group. An empty ids list means the current selection. Returns {ids: [every changed object, linked copies included], keep, report: {shapes, issues}} where issues holds only the floating_islands hints of these objects (see document.check).",
);

// ---------------------------------------------------------------- keep at

#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MatPoint {
    pub x_mm: f64,
    pub y_mm: f64,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct KeepAtParams {
    /// Object or group ids; empty means the current selection.
    #[serde(default)]
    pub ids: Vec<u64>,
    /// Points on the mat that must stay after cutting, in mm (origin the 0,0 of the grid printed on the mat, y down): inside the objects' shape, or on the sheet around them.
    pub points: Vec<MatPoint>,
}

/// The name of a region in `object.keep_at`'s answer.
fn region_key(r: flatcraft_path::Region) -> &'static str {
    match r {
        flatcraft_path::Region::Shape => "shape",
        flatcraft_path::Region::Sheet => "sheet",
    }
}

fn run_keep_at(s: &mut Session, p: KeepAtParams, _: Origin) -> Result<Value, CommandError> {
    let ids = resolve_ids(s, &p.ids)?;
    let ids = super::bridge::without_bridges(&s.doc().document, &ids, super::bridge::NO_CUT)?;
    if p.points.is_empty() {
        return Err(CommandError::InvalidParams(
            "give at least one point that must stay".into(),
        ));
    }
    let doc = &s.doc().document;
    let left = crate::offset::links::left_out(doc);
    let cut = |id: &ObjectId| {
        doc.get(*id)
            .is_some_and(|o| crate::offset::links::is_cut(o, &left))
    };
    if !ids.iter().any(cut) {
        let by_outline = ids.iter().any(|id| left.greyed.contains_key(id));
        let only_overflow = ids.iter().all(|id| left.overflow.contains_key(id));
        let overflow = ids.iter().any(|id| left.overflow.contains_key(id));
        return Err(CommandError::Failed(if only_overflow {
            let tree = doc.tree();
            crate::auto_group::overflow_only(
                ids.iter()
                    .filter_map(|id| Kind::of_group(&tree, *left.overflow.get(id)?)),
            )
            .into()
        } else if by_outline && overflow {
            "these objects are hidden, skipped, cut by their outline instead or do not fit their group's frame, so nothing of them is cut: show them or cut them again, switch on \"Cut the original too\" for the outline, detach the outline, or make the group's frame bigger first".into()
        } else if by_outline {
            "these objects are hidden, skipped or cut by their outline instead, so nothing of them is cut: show them or cut them again, switch on \"Cut the original too\" for the outline, or detach the outline first".into()
        } else if overflow {
            "these objects are hidden, skipped or do not fit their group's frame, so nothing of them is cut: show them or cut them again, or make the group's frame bigger first".into()
        } else {
            "these objects are hidden or skipped, so nothing of them is cut: show them or cut them again first".into()
        }));
    }
    // The window's picker reads the same plan: its rings and its sheet. A
    // design beside the roll is planned where it starts at the origin.
    let mut by = kurbo::Vec2::ZERO;
    let job = crate::job::build(s).or_else(|e| {
        let input = crate::job::JobInput::of(s)?;
        let gap = s.prefs.roll_start_gap();
        let doc = &s.doc().document;
        match crate::start::place(doc, &s.placing_plotter()?, input.knife(), gap, None) {
            Ok(start) => {
                by = start.by;
                crate::job::build_input(&input.moved(&start))
            }
            Err(_) => Err(e),
        }
    });
    let job = job.map_err(|e| {
        CommandError::Failed(format!(
            "the job cannot be planned, so the shape and the sheet cannot be told apart: {e}"
        ))
    })?;
    let kept = &job.plan.kept;
    // The shape is that of every object the mode reaches: the ids and
    // their linked copies, as set_keep changes them.
    let reach: std::collections::BTreeSet<ObjectId> = {
        let doc = &s.doc().document;
        ids.iter().flat_map(|id| doc.members(*id)).collect()
    };
    if reach.iter().all(|id| kept.mode_of(*id).is_none()) {
        return Err(CommandError::Failed(
            "these objects have no closed cut to keep a side of, only open lines".into(),
        ));
    }
    let (mut shape, mut sheet) = (false, false);
    let mut regions = Vec::new();
    for (k, q) in p.points.iter().enumerate() {
        let at = Point::new(q.x_mm, q.y_mm);
        let Some(hit) = kept.region_at(at + by, |o| reach.contains(&o)) else {
            return Err(CommandError::InvalidParams(format!(
                "point {k} ({}, {}) lies on a cut line or outside the cutting area; give a point clearly inside the shape or on the sheet around it",
                q.x_mm, q.y_mm
            )));
        };
        match hit.region {
            flatcraft_path::Region::Shape => shape = true,
            flatcraft_path::Region::Sheet => sheet = true,
        }
        regions.push(region_key(hit.region));
    }
    let keep = flatcraft_path::keep_for(shape, sheet).expect("every point marks a region");
    let mut out = set_keep(s, &ids, keep)?;
    out["regions"] = json!(regions);
    Ok(out)
}

command!(
    ObjectKeepAt,
    id: "object.keep_at",
    title: "Keep at points",
    mutates: true,
    params: KeepAtParams,
    run: run_keep_at,
    description: "Sets the keep mode of objects by the points on the mat that must stay, as the window's \"Pick on the mat\" helper does (\"keep the letters\" is a point inside a letter). Each point lies in the objects' shape (inside the cut outline of an object or of one of its linked copies, by the even-odd rule of the plan: the middle of an O is not in the shape) or on the sheet around them. Shape only gives pieces, sheet only stencil, shape and sheet both; see object.set_keep for what each keeps. Points are mm, origin the 0,0 of the grid printed on the mat, x right, y down. A point on a cut line or outside the cutting area is refused, and so are objects that are all hidden, skipped or open lines only. It needs a job that can be planned (see job.preview). One undo step; nothing changes when the mode is already set. A group id sets every object in the group, and linked copies (see object.copies) share the keep mode. An empty ids list means the current selection. Returns {ids: [every changed object, linked copies included], keep, regions: [shape|sheet, one per point], report: {shapes, issues}} where issues holds only the floating_islands hints of these objects.",
);

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn copies_measure_the_original_once() {
        use crate::cutgeom::tests::CUT_BOUNDS_CALLS;
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        // A send never makes the folder: it is there.
        std::fs::create_dir_all(dir.path().join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.path().join("output")))
            .save(dir.path())
            .unwrap();
        let prefs = crate::prefs::Preferences::default();
        let mut s = Session::new(profiles, prefs, false, dir.path().to_path_buf());
        let svg = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><rect x="2" y="2" width="5" height="5"/></svg>"#;
        let id = s
            .execute(
                "object.import_svg",
                json!({ "svg": svg, "name": "sq" }),
                Origin::User,
            )
            .unwrap()["id"]
            .as_u64()
            .unwrap();
        let mut calls_for = |count: u32| {
            let before = CUT_BOUNDS_CALLS.with(std::cell::Cell::get);
            s.execute(
                "object.copies",
                json!({ "id": id, "count": count, "layout": { "grid": { "columns": 7 } } }),
                Origin::User,
            )
            .unwrap();
            CUT_BOUNDS_CALLS.with(std::cell::Cell::get) - before
        };
        let one = calls_for(1);
        let many = calls_for(40);
        assert_eq!(one, many, "cut_bounds runs per copy");
    }

    #[test]
    fn import_errors_are_clipped() {
        let e = import_error(ImportError::Parse("x".repeat(500)));
        let text = e.to_string();
        assert!(text.len() < 260, "{text}");
        assert!(text.ends_with("..."), "{text}");
    }

    #[test]
    fn default_retrace_settings_are_the_trace_defaults() {
        let s = RetraceSettings::default().into_trace().unwrap();
        assert_eq!(s, TraceSettings::default());
        let from_empty: RetraceSettings = serde_json::from_value(json!({})).unwrap();
        assert_eq!(from_empty.into_trace().unwrap(), TraceSettings::default());
    }

    #[test]
    fn counts_of_one_are_singular() {
        let one = |w| warning_text(&w);
        assert_eq!(
            one(ImportWarning::ClipOrMaskIgnored { count: 1 }),
            "1 clip path or mask was ignored; the full shape will be cut"
        );
        assert_eq!(
            one(ImportWarning::ImagesSkipped { count: 1 }),
            "1 embedded image was skipped; only vector paths are cut"
        );
        assert_eq!(
            one(ImportWarning::DashesUnusable { count: 1 }),
            "1 dashed line has a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so it is cut as a whole line"
        );
        assert_eq!(
            one(ImportWarning::DashesUnusable { count: 2 }),
            "2 dashed lines have a dash pattern FlatCraft cannot cut (a length of zero, under 0.1 mm or over 100 mm, or more than 16 lengths), so they are cut as whole lines"
        );
        assert_eq!(
            one(ImportWarning::TextSkipped),
            "text uses a font that isn't installed, so it was skipped"
        );
        let t = TraceResult {
            paths: Vec::new(),
            dropped_small: 1,
            despeckled: 0,
            size_mm: (10.0, 10.0),
            threshold_used: 128,
            downscaled_from: None,
            ignored_dpi: None,
        };
        let (warnings, _) = trace_report(&t, false);
        assert!(
            warnings.contains(
                &"1 shape was dropped because it is smaller than the minimum feature size".into()
            ),
            "{warnings:?}"
        );
    }
}

// ---------------------------------------------------------------- test patterns

/// Why a test pattern alone cannot be scaled, turned, mirrored or linked.
/// The window shows the same words on what it dims.
pub const PATTERN_LOCKED: &str = "A test pattern is always cut at its true size and the right way round, so it cannot be scaled, turned or mirrored. Change its width or height: its tests rearrange.";

/// Why several objects with a test pattern among them cannot be scaled,
/// turned or mirrored together.
pub const PATTERN_IN_MIXED: &str = "One of these objects is a test pattern, which is always cut at its true size and the right way round. Select it alone to change its width or height.";

/// Why a group that holds a test pattern gets no linked copies.
pub const PATTERN_NO_LINKED_COPIES: &str = "One of these objects is a test pattern, and a test pattern cannot have linked copies: linked copies share one size, and a pattern's size is its own. Make copies without Linked.";

/// Why a linked outline cannot join linked copies.
pub const OUTLINE_NO_LINK: &str = "An outline follows its original and never joins linked copies. Detach it first (object.detach_offset).";

/// Why the cut mode, strokes and stroke threshold of a linked outline
/// stay as they are.
pub const OUTLINE_CUT_FIXED: &str = "An outline is cut along its line, so its line mode, strokes and stroke threshold stay as they are. overcut_mm works.";

/// Why a linked outline is never linked to a file or reloaded from one.
pub const OUTLINE_NO_FILE: &str =
    "An outline is made from its original, not from a file. Detach it first.";

/// Why a test pattern cannot be linked to a file or reloaded from one.
pub const PATTERN_NO_FILE: &str = "A test pattern is made from its tests, not from a file, so it cannot be linked to a file or reloaded. Change its tests or its size instead.";

/// Why the last test cannot be switched off.
pub const NO_TESTS_LEFT: &str =
    "A test pattern needs at least one test. Delete the object if you want none.";

/// Why the cut mode of a test pattern stays as it is.
pub const PATTERN_CUT_FIXED: &str = "A test pattern is always cut with All lines, so every test keeps its own lines. Only its overcut can change.";

/// Refuses when the objects `ids` hold a test pattern: one object alone
/// gets [`PATTERN_LOCKED`], several get [`PATTERN_IN_MIXED`].
pub(crate) fn refuse_patterns(doc: &Document, ids: &[ObjectId]) -> Result<(), CommandError> {
    let any = ids
        .iter()
        .any(|id| doc.get(*id).is_some_and(|o| o.test_pattern.is_some()));
    if !any {
        return Ok(());
    }
    let reason = if ids.len() == 1 {
        PATTERN_LOCKED
    } else {
        PATTERN_IN_MIXED
    };
    Err(CommandError::Refused(reason.into()))
}

/// The tests named by `keys` (see [`PatternTest::key`]). An unknown key is
/// refused with the list of keys.
pub(crate) fn pattern_tests(keys: &[String]) -> Result<BTreeSet<PatternTest>, CommandError> {
    keys.iter()
        .map(|k| {
            PatternTest::from_key(k).ok_or_else(|| {
                let all: Vec<&str> = PatternTest::ALL.iter().map(|t| t.key()).collect();
                CommandError::InvalidParams(format!(
                    "'{k}' is no test; the tests are {}",
                    all.join(", ")
                ))
            })
        })
        .collect()
}

/// The side set on purpose: `width_mm` or `height_mm`, not both, each a
/// length above 0 and at most [`OPEN_HEIGHT_MM`].
pub(crate) fn size_param(
    width: Option<f64>,
    height: Option<f64>,
) -> Result<Option<PatternSize>, CommandError> {
    let check = |name: &str, v: f64| {
        if v.is_finite() && v > 0.0 && v <= OPEN_HEIGHT_MM {
            Ok(v)
        } else {
            Err(CommandError::InvalidParams(format!(
                "{name} must be more than 0 and at most {OPEN_HEIGHT_MM} mm"
            )))
        }
    };
    match (width, height) {
        (Some(_), Some(_)) => Err(CommandError::InvalidParams(
            "give width_mm or height_mm, not both: the other side follows".into(),
        )),
        (Some(w), None) => Ok(Some(PatternSize::Width(check("width_mm", w)?))),
        (None, Some(h)) => Ok(Some(PatternSize::Height(check("height_mm", h)?))),
        (None, None) => Ok(None),
    }
}

/// `v` mm rounded up to 0.1 mm, as a refusal names the smallest size: a
/// person who types it gets it.
fn smallest_mm(v: f64) -> String {
    let up = (v * 10.0 - 1e-6).ceil() / 10.0;
    format!("{up:.1} mm")
}

/// Refuses a size set on purpose below the smallest the tests allow, and
/// names the smallest.
pub(crate) fn check_pattern_size(p: &TestPattern, size: PatternSize) -> Result<(), CommandError> {
    let f = patterns::frontier(&p.tests, &p.ladder);
    // The smallest as the refusal names it (rounded up) passes too.
    let eps = 1e-6;
    match size {
        PatternSize::Width(w) if w < f.min_width() - eps => Err(CommandError::Refused(format!(
            "The narrowest this test pattern can be is {}: its widest test, plus the border. Switch that test off for a narrower piece.",
            smallest_mm(f.min_width())
        ))),
        PatternSize::Height(h) if h < f.min_height() - eps => Err(CommandError::Refused(format!(
            "The lowest this test pattern can be is {}: all its tests in one row, plus the border. Switch tests off for a lower piece.",
            smallest_mm(f.min_height())
        ))),
        _ => Ok(()),
    }
}

/// The force range of the active document's plotter.
fn force_range(s: &Session) -> Result<[u8; 2], CommandError> {
    Ok(s.plan_plotter()?.force_range)
}

/// The ladder a new pattern starts with: from the force the active step's
/// material resolves to on the active plotter ([`Session::resolve_material`],
/// [`Ladder::default_for`]); Cameo 2 values when the plotter or the
/// material is gone (a file needs no plotter).
pub(crate) fn default_ladder(s: &Session) -> Ladder {
    let doc = &s.doc().document;
    let job = &doc.job;
    let Ok(to) = s.destination(s.doc().id()) else {
        return Ladder::default_for(16, [1, 33]);
    };
    let step = job.step(doc.active_step()).unwrap_or_else(|| job.primary());
    let force = s
        .resolve_material(step, &to.plotter, to.machine_id())
        .map(|m| m.force)
        .unwrap_or(16);
    Ladder::default_for(force, to.plotter.force_range)
}

/// What both pattern commands return: `{id?, width_mm, height_mm, tests,
/// min_width_mm, min_height_mm}`, the page being `page`.
pub(crate) fn pattern_reply(
    id: Option<ObjectId>,
    p: &TestPattern,
    page: Vec2,
) -> serde_json::Map<String, Value> {
    let f = patterns::frontier(&p.tests, &p.ladder);
    let mut out = serde_json::Map::new();
    if let Some(id) = id {
        out.insert("id".into(), id.0.into());
    }
    out.insert("width_mm".into(), json!(page.x));
    out.insert("height_mm".into(), json!(page.y));
    out.insert("tests".into(), json!(p.tests));
    out.insert("min_width_mm".into(), json!(f.min_width()));
    out.insert("min_height_mm".into(), json!(f.min_height()));
    out
}

/// A preset of switches, as commands name it.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PresetParam {
    /// Only the peel test, on its lowest page (53 x 28 mm): the smallest test.
    PeelTest,
    /// Peel test, offset and closure, small details, the F, the ruler across and the sharp tips: the usual check before a job.
    QuickCheck,
    /// Every test, both rulers and the force ladder.
    Everything,
    /// The peel test and the force ladder: what tells you the force.
    ForceOnly,
}

/// The force ladder's values.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct LadderParams {
    /// The force of the first square, inside the plotter's force range (1 to 33 on the Cameo 2).
    pub start_force: u8,
    /// How much the force grows from one square to the next, 1 to 10.
    pub step: u8,
    /// How many squares, 2 to 7. The highest force, start_force + step * (count - 1), must be inside the plotter's force range.
    pub count: u8,
}

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct SetTestPatternParams {
    /// The test pattern object.
    pub id: u64,
    /// Sets the switches to a preset first: peel_test, quick_check, everything or force_only.
    #[schemars(with = "Option<PresetParam>")]
    pub preset: Option<Preset>,
    /// Tests to switch on, after the preset.
    #[serde(default)]
    pub enable: Vec<String>,
    /// Tests to switch off, after enable.
    #[serde(default)]
    pub disable: Vec<String>,
    /// The page's width in mm; the height follows. Not with height_mm.
    pub width_mm: Option<f64>,
    /// The page's height in mm; the width follows. Not with width_mm.
    pub height_mm: Option<f64>,
    /// The force ladder's start force, step and number of squares.
    pub ladder: Option<LadderParams>,
    /// The corner of the page that stays where it is on the mat when the size changes: top_left (the default), top_right, bottom_left or bottom_right. Needs width_mm or height_mm.
    pub anchor: Option<PageAnchor>,
}

/// A corner of a test pattern's page.
#[derive(Debug, Clone, Copy, Deserialize, schemars::JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum PageAnchor {
    TopLeft,
    TopRight,
    BottomLeft,
    BottomRight,
}

impl PageAnchor {
    fn point(self, r: Rect) -> Point {
        match self {
            PageAnchor::TopLeft => Anchor::TopLeft.point(r),
            PageAnchor::TopRight => Anchor::TopRight.point(r),
            PageAnchor::BottomLeft => Anchor::BottomLeft.point(r),
            PageAnchor::BottomRight => Anchor::BottomRight.point(r),
        }
    }
}

fn run_set_test_pattern(
    s: &mut Session,
    p: SetTestPatternParams,
    _: Origin,
) -> Result<Value, CommandError> {
    let id = ObjectId(p.id);
    check_exists(&s.doc().document, id)?;
    let Some(mut tp) = s
        .doc()
        .document
        .get(id)
        .and_then(|o| o.test_pattern.clone())
    else {
        return Err(CommandError::InvalidParams(format!(
            "object {} is not a test pattern; tools.test_patterns adds one",
            p.id
        )));
    };
    if p.preset.is_none()
        && p.enable.is_empty()
        && p.disable.is_empty()
        && p.width_mm.is_none()
        && p.height_mm.is_none()
        && p.ladder.is_none()
    {
        return Err(CommandError::InvalidParams(
            "give at least one of preset, enable, disable, ladder, width_mm and height_mm".into(),
        ));
    }
    let size = size_param(p.width_mm, p.height_mm)?;
    if p.anchor.is_some() && size.is_none() {
        return Err(CommandError::InvalidParams(
            "anchor needs width_mm or height_mm".into(),
        ));
    }
    let enable = pattern_tests(&p.enable)?;
    let disable = pattern_tests(&p.disable)?;
    // A single test sits on its lowest page, one row. That size means
    // nothing for more tests (one long row, wider than the mat), so tests
    // switched on from there start at the size of a fresh pattern.
    let was_single = tp.tests.len() == 1;
    // In this order: preset, enable, disable, ladder, size.
    if let Some(preset) = p.preset {
        tp.tests = preset.tests(LADDER_AVAILABLE);
    }
    tp.tests.extend(enable);
    for t in &disable {
        tp.tests.remove(t);
    }
    if tp.tests.is_empty() {
        return Err(CommandError::Refused(NO_TESTS_LEFT.into()));
    }
    if let Some(l) = p.ladder {
        let ladder = Ladder {
            start_force: l.start_force,
            step: l.step,
            count: l.count,
        };
        ladder
            .check(force_range(s)?)
            .map_err(CommandError::Refused)?;
        tp.ladder = ladder;
    }
    if let Some(size) = size {
        check_pattern_size(&tp, size)?;
        tp.size = size;
    } else if p.preset == Some(Preset::PeelTest) && tp.tests.len() == 1 {
        // The smallest test on its lowest page, one row: not a peel test
        // on a page as wide as the mat. With more tests switched on, one
        // row could be wider than the mat, so the size stays.
        tp.size = PatternSize::Height(patterns::frontier(&tp.tests, &tp.ladder).min_height());
    } else if was_single
        && tp.tests.len() > 1
        && let Ok(area) = cutting_area(s)
    {
        // As tools.test_patterns sizes a new one: the cutting area's width.
        tp.size = PatternSize::Width(area.width());
    }
    if s.doc()
        .document
        .get(id)
        .and_then(|o| o.test_pattern.as_ref())
        == Some(&tp)
    {
        // Nothing changes: no undo step.
        s.mark_no_user_change();
        let page = s.doc().document.get(id).map(|o| o.frame.size().to_vec2());
        return Ok(Value::Object(pattern_reply(
            Some(id),
            &tp,
            page.unwrap_or_default(),
        )));
    }
    let o = object_mut(&mut s.doc_mut().document, id)?;
    let before = super::placed_frame(o);
    let layout = patterns::object::build(o, tp.clone());
    // `build` keeps the top-left; another corner moves the page back.
    if let (Some(anchor), Some(before), Some(after)) = (p.anchor, before, super::placed_frame(o)) {
        super::translate(o, anchor.point(before) - anchor.point(after));
    }
    Ok(Value::Object(pattern_reply(Some(id), &tp, layout.page)))
}

command!(
    ObjectSetTestPattern,
    id: "object.set_test_pattern",
    title: "Test pattern",
    mutates: true,
    params: SetTestPatternParams,
    run: run_set_test_pattern,
    description: "Changes a test pattern object (see tools.test_patterns) in one undo step: which tests it holds, its force ladder and its size. Give at least one field; they apply in this order: preset (peel_test, quick_check, everything or force_only: sets the switches; peel_test without width_mm or height_mm also sets the page to its lowest, one row, 53 x 28 mm, when the peel test is the only test left after enable and disable; when a pattern with a single test gets more tests without width_mm or height_mm, the page takes the cutting area's width, as a new pattern does), enable (test keys to switch on), disable (test keys to switch off), ladder ({start_force, step, count}), then width_mm or height_mm (not both), with anchor (top_left, the default, top_right, bottom_left or bottom_right: the corner of the page that stays put). The keys are peel, offset, details, mirror, ruler_x, ruler_y, tips, overcut_pair, circles, s_curve and force_ladder. The tests keep their size and their numbers, which are shown on screen and never cut (a pattern with a single test has none): a width packs them for the least height, a height for the least width, and the other side follows. The page keeps its top-left corner on the mat, or the corner anchor names (mm, origin the 0,0 of the grid printed on the mat, y down). Refused: an object that is no test pattern; an unknown key; switching off the last test; ladder values outside their ranges (start_force inside the plotter's force range, step 1 to 10, count 2 to 7, and the highest force start_force + step * (count - 1) inside the plotter's force range); a width or height below the smallest the tests allow (the refusal names it; document.state lists min_width_mm and min_height_mm). A smaller stored size after tests are switched on is held at the smallest, not refused. Returns {id, width_mm, height_mm, tests: [key], min_width_mm, min_height_mm}.",
);
