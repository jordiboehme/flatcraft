//! The import commands (`object.import`, `object.import_svg`): the files and
//! pages of one call, what of them failed, and where the new objects go.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use flatcraft_core::document::{ObjectId, Source, SourceLink};
use flatcraft_import::pdf::MAX_LISTED_PAGES;
use flatcraft_import::{ImportError, ImportWarning};
use kurbo::Vec2;
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::{
    Bytes, NO_PDF_INSIDE, add_pdf, add_raster, add_svg, bounds_json, merge, pdf_source,
    place_vector,
};
use super::sources::{FileKind, ReadError, absolute, clip, file_kind, new_link, pdf_error};
use super::{command, ids_json, object_mut};
use crate::report::{self, Issue, Report};
use crate::session::{CommandError, Origin, Session};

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

/// [`super::object::report_of`] objects just imported. The pages of one file lie on one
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
