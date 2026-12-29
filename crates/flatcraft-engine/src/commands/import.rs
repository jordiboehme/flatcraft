//! The import commands (`object.import`, `object.import_svg`): the files and
//! pages of one call, what of them failed, and where the new objects go.

use std::collections::BTreeSet;
use std::path::{Path, PathBuf};

use flatcraft_core::document::{ObjectId, Source, SourceLink};
use flatcraft_core::units::LengthUnit;
use flatcraft_import::pdf::MAX_LISTED_PAGES;
use flatcraft_import::svg::{MAX_IMPORT_SEGMENTS, SvgImport};
use flatcraft_import::{ImportError, ImportWarning};
use kurbo::Vec2;
use serde::Deserialize;
use serde_json::{Value, json};

use super::object::{
    Bytes, NO_PDF_INSIDE, add_dxf, add_pdf, add_raster, add_svg, bounds_json, merge, pdf_source,
    place_vector,
};
use super::sources::{FileKind, ReadError, absolute, clip, file_kind, new_link, pdf_error};
use super::{command, ids_json, object_mut};
use crate::report::{self, Issue, Report};
use crate::session::{CommandError, Origin, Session};

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ImportParams {
    /// Path of the file to import. Supported: .svg, .svgz, .pdf, .ai, .dxf, .png, .jpg, .jpeg, .webp and .gif. Give path, paths or files.
    pub path: Option<PathBuf>,
    /// Several files to import in one undo step. A file that cannot be imported is listed in failed; the others are still imported, and the call never fails because of a file. Give path, paths or files.
    #[serde(default)]
    pub paths: Vec<PathBuf>,
    /// Several files as paths, each with its own pages and unit. Give path, paths or files.
    #[serde(default)]
    pub files: Vec<ImportFile>,
    /// The pages of a PDF or an Illustrator file (its artboards) to import, each as an object: "all", or page numbers from 1, like [1, 3]. Without it the first page. With paths it counts for every file; with files give it in each entry.
    pub pages: Option<Pages>,
    /// What a DXF drawing is made in when its file does not say: "mm" or "in". A file that names its unit is always read in that one, and other kinds of files do not need it. With paths it counts for every file; with files give it in each entry.
    #[schemars(with = "Option<UnitParam>")]
    pub unit: Option<LengthUnit>,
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
    /// What a DXF drawing is made in when its file does not say: "mm" or "in".
    #[schemars(with = "Option<UnitParam>")]
    pub unit: Option<LengthUnit>,
}

/// The names of [`LengthUnit`], for the schema.
#[derive(schemars::JsonSchema)]
#[serde(rename_all = "lowercase")]
#[allow(dead_code)]
enum UnitParam {
    Mm,
    In,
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
            let pages = numbers.len();
            return refuse(ImportError::TooManyPages { pages }.to_string());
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
/// first page. A DXF that does not name its unit is in `unit`. A failure
/// changes nothing.
fn import_one(
    s: &mut Session,
    path: &Path,
    unit: Option<LengthUnit>,
) -> Result<Value, CommandError> {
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
        FileKind::Dxf => add_dxf(s, name, bytes, unit).map_err(|e| match e {
            CommandError::UnitMissing { text, size } => CommandError::UnitMissing {
                text: format!("{text} Import it again with unit \"mm\" or \"in\"."),
                size,
            },
            e => e,
        }),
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
    /// How many of `ids` are pages asked for by their number.
    pages: usize,
    /// The pages with nothing to cut, `{path, pages, only_pictures}`.
    left_out: Vec<Value>,
}

/// Imports the pages `pages` of the file at `path`, each as an object. A
/// page that cannot be read is in `failed`, one without lines is left out
/// with a warning; the others come. A file of another kind counts as one
/// page.
fn import_pages(
    s: &mut Session,
    path: &Path,
    pages: &Pages,
    unit: Option<LengthUnit>,
) -> Result<Imported, NoPages> {
    let shown = path.display();
    if file_kind(path).map_err(NoPages::File)? != FileKind::Pdf {
        if let Some(page) = pages.wanted(1).into_iter().find(|p| *p > 0) {
            return Err(NoPages::Asked(CommandError::InvalidParams(format!(
                "{shown}: Only a PDF or an Illustrator file has pages, so there is no page {}.",
                u64::from(page) + 1
            ))));
        }
        return import_whole(s, path, unit).map_err(NoPages::File);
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
    // The pages past what one import may draw.
    let mut too_much = Vec::new();
    for page in wanted {
        let number = page + 1;
        let read = match crate::memo::pdf(&file.bytes, page, true) {
            Ok(read) => read,
            Err(ImportError::ImportDrawsTooMuch) => {
                too_much.push(number);
                continue;
            }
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
            match has_pictures(import) {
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
        let placed = place_vector(s, name, source, read.import.clone(), Vec::new());
        let (id, warnings, issues) = match placed {
            Ok(placed) => placed,
            // Nothing of this page was added.
            Err(CommandError::Refused(e)) => {
                out.failed.push(json!({
                    "path": path,
                    "page": number,
                    "reason": format!("{shown}, page {number}: {e}"),
                }));
                continue;
            }
            Err(e) => return Err(NoPages::File(e)),
        };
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
    out.pages = out.ids.len();
    for (pages, only_pictures) in [(&empty, false), (&only_pictures, true)] {
        if !pages.is_empty() {
            out.left_out.push(json!({
                "path": path,
                "pages": pages,
                "only_pictures": only_pictures,
            }));
        }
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
    if !too_much.is_empty() {
        out.failed.push(json!({
            "path": path,
            "pages": too_much,
            "reason": format!(
                "{shown}, {}: {}",
                pages_text(&too_much),
                ImportError::ImportDrawsTooMuch
            ),
        }));
    }
    out.report = import_report_of(s, &out.ids, found);
    Ok(out)
}

/// Whether a page without lines has pictures instead of being empty.
pub(crate) fn has_pictures(import: &SvgImport) -> bool {
    let mut warnings = import.warnings.iter();
    warnings.any(|w| matches!(w, ImportWarning::ImagesSkipped { .. }))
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

/// "page 7" or "pages 1 to 4, 6 and 9", in their order in the file.
pub fn pages_text(pages: &[u32]) -> String {
    let mut runs: Vec<[u32; 2]> = Vec::new();
    for &page in &pages.iter().copied().collect::<BTreeSet<u32>>() {
        match runs.last_mut() {
            Some([_, last]) if *last + 1 == page => *last = page,
            _ => runs.push([page, page]),
        }
    }
    let mut parts = Vec::new();
    for [first, last] in runs {
        match last - first {
            0 => parts.push(first.to_string()),
            1 => parts.extend([first.to_string(), last.to_string()]),
            _ => parts.push(format!("{first} to {last}")),
        }
    }
    let word = if pages.len() == 1 { "page" } else { "pages" };
    match parts.split_last() {
        Some((last, rest)) if !rest.is_empty() => {
            format!("{word} {} and {last}", rest.join(", "))
        }
        _ => format!("{word} {}", parts.concat()),
    }
}

/// [`import_one`] as one file of several.
fn import_whole(
    s: &mut Session,
    path: &Path,
    unit: Option<LengthUnit>,
) -> Result<Imported, CommandError> {
    let out = import_one(s, path, unit)?;
    let name = path.display();
    let warnings = out["warnings"].as_array().into_iter().flatten();
    Ok(Imported {
        pages: 0,
        left_out: Vec::new(),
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
        CommandError::UnitMissing { text, size } => CommandError::UnitMissing {
            text: add(text),
            size,
        },
        other => other,
    }
}

fn run_import(s: &mut Session, p: ImportParams, _: Origin) -> Result<Value, CommandError> {
    crate::memo::keep_pdf_open(|| run_import_within(s, p, MAX_IMPORT_SEGMENTS))
        .map(|v| super::landed(s, v))
}

/// The import, which may keep `max` lines and curves of all its files and
/// pages together ([`crate::memo::within_segments`]).
fn run_import_within(s: &mut Session, p: ImportParams, max: usize) -> Result<Value, CommandError> {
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
    if p.unit.is_some() && !p.files.is_empty() {
        return Err(CommandError::InvalidParams(
            "with files, give unit in each entry of files".into(),
        ));
    }
    let single = p.path.is_some();
    let named = p.path.into_iter().chain(p.paths).map(|path| ImportFile {
        path,
        pages: p.pages.clone(),
        unit: p.unit,
    });
    let files: Vec<ImportFile> = named.chain(p.files).collect();
    for pages in files.iter().filter_map(|f| f.pages.as_ref()) {
        pages.check()?;
    }
    let mut out = match files.as_slice() {
        [
            ImportFile {
                path,
                pages: None,
                unit,
            },
        ] if single => import_one(s, path, *unit),
        files => crate::memo::within_segments(max, || import_many(s, files, single))
            .map(|all| all.reply()),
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
    // An import never fails for this: the files are on the mat already.
    let earlier = crate::earlier::around::Around::of(s, s.doc());
    if earlier.unread {
        out["placed_beside"] = false.into();
        if let Some(w) = out["warnings"].as_array_mut() {
            w.push(crate::earlier::around::UNREAD.into());
        }
        return Ok(());
    }
    let placed = super::arrange::place_beside(s, &ids, spacing, &earlier)?;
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
fn import_many(
    s: &mut Session,
    files: &[ImportFile],
    single: bool,
) -> Result<Imported, CommandError> {
    let mut all = Imported::default();
    for ImportFile { path, pages, unit } in files {
        let one = match pages {
            Some(pages) => import_pages(s, path, pages, *unit),
            None => import_whole(s, path, *unit).map_err(NoPages::File),
        };
        match one {
            Ok(one) => {
                all.ids.extend(one.ids);
                all.failed.extend(one.failed);
                all.warnings.extend(one.warnings);
                all.report.extend(one.report);
                all.pages += one.pages;
                all.left_out.extend(one.left_out);
            }
            Err(NoPages::Asked(e)) => return Err(e),
            Err(NoPages::File(e)) if single => return Err(e),
            Err(NoPages::File(e)) => {
                let mut failed = json!({ "path": path, "reason": e.to_string() });
                if let CommandError::UnitMissing { size, .. } = e {
                    failed["size_in_units"] = json!(size);
                }
                all.failed.push(failed);
            }
        }
    }
    if !all.ids.is_empty() {
        s.doc_mut().selection = all.ids.iter().copied().collect();
    }
    Ok(all)
}

impl Imported {
    /// The reply of `object.import` with several files or pages.
    fn reply(&self) -> Value {
        json!({
            "imported": ids_json(&self.ids),
            "failed": self.failed,
            "warnings": self.warnings,
            "report": self.report.to_json(),
        })
    }
}

/// `object.import` and `arrange.side_by_side` in one undo step, for
/// [`crate::unlocked::import_side_by_side`]. No agent reaches it. Its report
/// has only what reading the files found: the checks of the new objects take
/// long, and this may run under the session lock, so the caller makes them.
pub(crate) struct ImportSideBySide {
    files: Vec<ImportFile>,
    /// The files as they were looked at.
    seen: Vec<SeenFile>,
}

/// A file and its version as it was looked at
/// ([`crate::import_look::Looked::version`]).
pub type SeenFile = (PathBuf, Option<String>);

/// Whether one of `seen` is another file by now, is gone or cannot be read.
fn changed_since(seen: &[SeenFile]) -> bool {
    seen.iter().any(|(path, version)| {
        version.is_none()
            || crate::thumbnails::project_version(path) != *version
            || std::fs::File::open(path).is_err()
    })
}

impl ImportSideBySide {
    /// `files` as `object.import` takes them.
    pub(crate) fn new(files: Value, seen: Vec<SeenFile>) -> Result<Self, CommandError> {
        let files: Vec<ImportFile> = serde_json::from_value(files)
            .map_err(|e| CommandError::InvalidParams(e.to_string()))?;
        for pages in files.iter().filter_map(|f| f.pages.as_ref()) {
            pages.check()?;
        }
        Ok(Self { files, seen })
    }

    fn import(&self, s: &mut Session) -> Result<Value, CommandError> {
        let all = crate::memo::within_segments(MAX_IMPORT_SEGMENTS, || {
            import_many(s, &self.files, false)
        });
        // Asked after they were read, so a change before that is noticed.
        if changed_since(&self.seen) {
            return Err(crate::unlocked::files_changed());
        }
        let all = all?;
        let mut out = all.reply();
        out["pages"] = all.pages.into();
        out["left_out"] = all.left_out.into();
        let mut own_places = Vec::new();
        // As in [`import_beside`]: the files come in all the same.
        let unread = crate::earlier::around::Around::of(s, s.doc()).unread;
        if unread
            && all.ids.len() > 1
            && let Some(w) = out["warnings"].as_array_mut()
        {
            w.push(crate::earlier::around::UNREAD.into());
        }
        if !unread && all.ids.len() > 1 {
            let place = |s: &Session, id: ObjectId| {
                let object = s.doc().document.get(id);
                object.map(|o| o.transform.center_mm)
            };
            let before: Vec<_> = all.ids.iter().map(|id| place(s, *id)).collect();
            super::arrange::side_by_side(s, &all.ids)?;
            for (id, before) in all.ids.iter().zip(before) {
                if let (Some(a), Some(b)) = (before, place(s, *id))
                    && a != b
                {
                    own_places.push(json!([id.0, a.x - b.x, a.y - b.y]));
                }
            }
        }
        out["own_places"] = own_places.into();
        add_colours(s, &mut out);
        Ok(out)
    }
}

impl crate::registry::Command for ImportSideBySide {
    fn id(&self) -> &'static str {
        "object.import"
    }
    fn title(&self) -> &'static str {
        "Import file"
    }
    fn description(&self) -> &'static str {
        "Imports files and pages and puts them next to each other, in one undo step."
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(super::NoParams)
    }
    fn mutates_document(&self) -> bool {
        true
    }
    fn run(&self, s: &mut Session, _: Value, _: Origin) -> Result<Value, CommandError> {
        let import = || report::checks_later(|| self.import(s));
        crate::memo::keep_pdf_open(import).map(|v| super::landed(s, v))
    }
}

/// Moves each object by its own way, for [`crate::unlocked::to_own_places`].
/// No agent reaches it.
pub(crate) struct ToOwnPlaces(pub(crate) Vec<(u64, f64, f64)>);

impl crate::registry::Command for ToOwnPlaces {
    fn id(&self) -> &'static str {
        "arrange.side_by_side"
    }
    fn title(&self) -> &'static str {
        "Use their own places"
    }
    fn description(&self) -> &'static str {
        "Moves imported objects back to the places their files give them, in one undo step."
    }
    fn params_schema(&self) -> schemars::Schema {
        schemars::schema_for!(super::NoParams)
    }
    fn mutates_document(&self) -> bool {
        true
    }
    fn run(&self, s: &mut Session, _: Value, _: Origin) -> Result<Value, CommandError> {
        let doc = &mut s.doc_mut().document;
        for &(id, dx, dy) in &self.0 {
            super::translate(object_mut(doc, ObjectId(id))?, Vec2::new(dx, dy));
        }
        Ok(Value::Null)
    }
}

command!(
    ObjectImport,
    id: "object.import",
    title: "Import file",
    mutates: true,
    params: ImportParams,
    run: run_import,
    description: "Imports a vector file from disk as a new object and selects it. Supported: .svg and .svgz, .pdf, .ai (Illustrator, read through the PDF inside it), .dxf, and the raster types .png, .jpg, .jpeg, .webp and .gif (by extension). The object name is the file name without extension. The object keeps an embedded copy and remembers the file, so after the file is changed in another app object.reload picks up the changes. SVG sizes come from the SVG in mm. A PDF imports its first page; with more pages warnings has \"This PDF has {n} pages. FlatCraft took the first one.\" Ask the person which pages they want, then give pages: \"all\", or page numbers from 1. Each page becomes an object named \"<file> - page 3\" (just the file's name when it has one page), all in one undo step, and the reply is the one of paths, also for one path. A page that cannot be read is listed in failed as {path, page, reason} and the others are still imported; one import takes 10 million lines and curves in all, and the pages past that are one entry {path, pages: [number], reason}, so import those in another call; a page without lines is left out and warnings names it; a page number the file does not have fails the whole call and imports nothing. An .ai file's artboards are its pages; one saved without a PDF inside fails with what to do in Illustrator. A PDF's text arrives as outlines and its page size is kept, so it lands at true size; a locked, broken or empty PDF fails with the reason. A .dxf drawing comes in at its true size as one object: lines, arcs, circles, ellipses, splines, polylines and placed blocks. Most files name the unit they are drawn in, and then that counts. When one does not, the import is refused and the reason has both possible sizes, like \"120 x 80 mm (4.72 x 3.15 in) or 120 x 80 in (3048 x 2032 mm)\": ask the person which one is right, then import it again with unit: \"mm\" or \"in\". Do not guess, the wrong one is 25.4 times too large or too small. A unit given for a file that names another one is not used, and warnings says so. The answer is kept with the object, so object.reload does not need it again. Texts, dimensions, hatching, pictures, 3D parts, points and what the drawing hides (for example on a layer that is switched off) are not cut: warnings and the report name each kind with its number (code parts_left_out). A raster image is traced into cut outlines with the default trace settings (automatic threshold, dark pixels are cut) at the dpi stored in the file, or 300 dpi; use object.retrace to change the settings. Images over 16384 x 16384 px are refused. The object keeps its position from the SVG page if that lies inside the cutting area, otherwise its top-left corner moves to the top-left of the cutting area. Coordinates are mm, origin the 0,0 of the grid printed on the mat, y down. place: as_in_file (default) keeps that place; beside then moves the new objects (of all files together) as one block to the free spot of the cutting area nearest to where they landed, as object.place_beside does with its default spacing of 5 mm, in the same undo step: the reply has placed_beside: true, and its bounds_mm and report are of the new place. Without room they stay where the file put them, the reply has placed_beside: false, and warnings has \"There is no free spot big enough on the cutting area. Make room, or pick a bigger mat.\" With paths instead of path, or files: [{path, pages, unit}] when each has its own pages or unit, several files are imported as one undo step and all new objects are selected; the call never fails because of a file: a file that cannot be imported is listed in failed and the others are still imported, and when none could be imported nothing changes (no undo step). Each file lands where it would alone, so files can lie on top of each other, and the pages of one file do; arrange.side_by_side puts them next to each other. The report does not compare the pages of one file with each other. It returns {imported: [id], failed: [{path, page or pages (only for pages), reason, size_in_units: [width, height] (only for a DXF that needs a unit)}], warnings: [text, each starting with the file path, except the no-room line of place: beside]}. With path it returns {id, bounds_mm: {x0,y0,x1,y1}, warnings: [text], report: {shapes, issues: [issue]}}; with paths, files or pages the report covers every imported object (each issue names its object_ids). The report lists what to know about the new objects (open paths, hairlines, shapes below the minimum feature size, fills the line mode ignores, objects larger than the cutting area, missing fonts, parts of a DXF that were left out and more), each with a code, a severity, a plain message, a hint and fixes that are ready-to-run commands; see document.check for the format and the codes. An empty issues list means nothing to report. Raster imports also return dropped_small (shapes below the minimum feature size that were dropped), despeckled (specks below the despeckle area that were removed), threshold_used (0-255) and size_mm [width, height] of the whole image. With more than one colour the reply also has colours ([{name, colour (#RRGGBB, or null for gradients and patterns), shapes}]) and colour_steps (how many steps object.split_by_colour would use). The result also has doc_id and document_name (null for a document never saved): the document it landed in, which is the one active when the call began, even if another one became active while it ran.",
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
    if report::are_checks_later() {
        return Report {
            shapes: 0,
            issues: found,
        };
    }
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
        .map(|mut input| {
            input.earlier = crate::earlier::around::found(s, s.doc());
            report::check_but(&input, ids, &two_pages)
        })
        .unwrap_or_default();
    report.issues.splice(0..0, found);
    report
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::memo;
    use crate::memo::tests::{CONVERTED, OPENED};

    fn session(dir: &Path) -> Session {
        std::fs::create_dir_all(dir.join("output")).unwrap();
        crate::machines::Machines::seeded(Some(dir.join("output")))
            .save(dir)
            .unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir).unwrap();
        let prefs = crate::prefs::Preferences::default();
        Session::new(profiles, prefs, false, dir.to_path_buf())
    }

    /// A PDF of `pages` pages with a rectangle on each.
    fn pdf(dir: &Path, name: &str, pages: usize) -> PathBuf {
        let page: (&str, &[u8]) = ("/MediaBox [0 0 90 90]", b"20 20 50 30 re S");
        let bytes = flatcraft_import::pdf::testing::pages_pdf(&vec![page; pages], &[]);
        let path = dir.join(name);
        std::fs::write(&path, bytes).unwrap();
        path
    }

    fn params(v: Value) -> ImportParams {
        serde_json::from_value(v).unwrap()
    }

    fn segments(s: &Session) -> usize {
        let objects = s.doc().document.objects.iter();
        objects.map(|o| memo::segments(&o.geometry)).sum()
    }

    /// The lines and curves of all pages and files of one import have one
    /// limit. What is past it is not converted, and named once for a file.
    #[test]
    fn one_import_has_one_limit_for_its_lines() {
        let dir = tempfile::tempdir().unwrap();
        let (p, q) = (pdf(dir.path(), "p.pdf", 5), pdf(dir.path(), "q.pdf", 2));
        let svg = dir.path().join("s.svg");
        std::fs::write(&svg, r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm"><path d="M 1 1H9" stroke="black"/></svg>"#).unwrap();
        let mut s = session(dir.path());
        run_import(&mut s, params(json!({ "path": p })), Origin::User).unwrap();
        let one = segments(&s);
        assert!(one > 0);

        // Room for three pages and a half.
        let max = 3 * one + one / 2;
        let files = json!({ "files": [
            { "path": p, "pages": [1, 5, 2, 3, 4] },
            { "path": q, "pages": "all" },
            { "path": svg },
            { "path": q },
        ] });
        let import = |s: &mut Session| {
            memo::keep_pdf_open(|| run_import_within(s, params(files.clone()), max)).unwrap()
        };
        CONVERTED.with(|n| n.set(0));
        let mut s = session(dir.path());
        let (r, recorded) = memo::record(|| import(&mut s));
        assert_eq!(CONVERTED.with(std::cell::Cell::get), 4, "{r}");
        assert_eq!(r["imported"].as_array().unwrap().len(), 3, "{r}");
        assert_eq!(segments(&s), 3 * one);
        assert!(recorded.segments() <= max, "{}", recorded.segments());
        let failed = r["failed"].as_array().unwrap();
        assert_eq!(failed.len(), 4, "{r}");
        assert_eq!(failed[0]["pages"], json!([3, 4]), "{r}");
        assert_eq!(failed[1]["pages"], json!([1, 2]), "{r}");
        let why = "draws far too many lines and curves at once";
        for (f, path) in failed.iter().zip([&p, &q, &svg, &q]) {
            assert_eq!(f["path"], json!(path));
            let reason = f["reason"].as_str().unwrap();
            assert!(
                reason.contains(why) && reason.contains("fewer pages"),
                "{f}"
            );
            assert!(reason.contains(&path.display().to_string()), "{f}");
        }
        assert!(
            failed[0]["reason"]
                .as_str()
                .unwrap()
                .contains(", pages 3 and 4: "),
            "{r}"
        );
        // The same under the lock, from what was recorded.
        let mut s = session(dir.path());
        let (again, missed) = memo::replay(recorded, || import(&mut s));
        assert!(!missed);
        assert_eq!(again["failed"], r["failed"]);
        assert_eq!(segments(&s), 3 * one);
        // The next import starts from nothing.
        let r = run_import(
            &mut s,
            params(json!({ "path": q, "pages": "all" })),
            Origin::User,
        );
        assert_eq!(r.unwrap()["failed"], json!([]));
    }

    /// One file without `pages` has only the limits of a file.
    #[test]
    fn a_plain_import_has_no_limit_of_its_own() {
        let dir = tempfile::tempdir().unwrap();
        let p = pdf(dir.path(), "p.pdf", 1);
        let mut s = session(dir.path());
        let r = run_import_within(&mut s, params(json!({ "path": p })), 1).unwrap();
        assert!(r["id"].is_number(), "{r}");
    }

    #[test]
    fn a_plain_import_opens_the_pdf_once() {
        let dir = tempfile::tempdir().unwrap();
        let p = pdf(dir.path(), "p.pdf", 2);
        let mut s = session(dir.path());
        OPENED.with(|n| n.set(0));
        run_import(&mut s, params(json!({ "path": p })), Origin::User).unwrap();
        assert_eq!(OPENED.with(std::cell::Cell::get), 1);
    }

    #[test]
    fn page_numbers_are_named_in_short() {
        let text = |pages: &[u32]| pages_text(pages);
        assert_eq!(text(&[7]), "page 7");
        assert_eq!(text(&[7, 8]), "pages 7 and 8");
        assert_eq!(text(&[9, 4, 1, 2, 3]), "pages 1 to 4 and 9");
        assert_eq!(text(&[1, 3, 5, 6, 7]), "pages 1, 3 and 5 to 7");
    }
}
