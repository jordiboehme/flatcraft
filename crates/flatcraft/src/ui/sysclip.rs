//! The system clipboard: what FlatCraft's Copy and Cut give other apps,
//! and (Task 9) what Paste reads from them.
//!
//! Every call to the OS runs on one worker thread (`flatcraft-clipboard`),
//! in the order it was asked, so a Paste right after a Copy sees the
//! marker, and a slow clipboard or a big picture never holds up a frame.
//! The window keeps the last look at the clipboard ([`ClipWorker::offer`])
//! for its dims; the worker refreshes it after each write and when asked
//! ([`ClipWorker::look`]).
//!
//! The window starts with [`NoClipboard`]. Only `main` installs
//! [`NativeClipboard`] (`FlatCraftApp::with_system_clipboard`), so no test
//! ever reaches the real clipboard.

use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_engine::paste::offer::{self, Clues, Found, Kind, MARKER, Unusable};
use flatcraft_engine::paste::out::{CopySnapshot, Outgoing};
use flatcraft_engine::paste::rich;

use super::canvas::CanvasView;

/// The calls to the OS clipboard, one per method. Errors are plain text.
pub trait SystemClipboard: Send {
    /// What the clipboard holds, without reading the big formats.
    fn found(&mut self) -> Result<Found, String>;
    /// The bytes of `format`.
    fn buffer(&mut self, format: &str) -> Result<Vec<u8>, String>;
    /// The plain text.
    fn text(&mut self) -> Result<String, String>;
    /// The picture, as PNG.
    fn image_png(&mut self) -> Result<Vec<u8>, String>;
    /// Replaces the clipboard with `items` (format name, bytes) and the
    /// plain `text`, in one write.
    fn write(&mut self, items: Vec<(String, Vec<u8>)>, text: Option<String>) -> Result<(), String>;
}

/// No clipboard: every call fails. The window's default until `main`
/// installs the real one.
pub struct NoClipboard;

const NO_CLIPBOARD: &str = "no clipboard";

impl SystemClipboard for NoClipboard {
    fn found(&mut self) -> Result<Found, String> {
        Err(NO_CLIPBOARD.into())
    }

    fn buffer(&mut self, _format: &str) -> Result<Vec<u8>, String> {
        Err(NO_CLIPBOARD.into())
    }

    fn text(&mut self) -> Result<String, String> {
        Err(NO_CLIPBOARD.into())
    }

    fn image_png(&mut self) -> Result<Vec<u8>, String> {
        Err(NO_CLIPBOARD.into())
    }

    fn write(
        &mut self,
        _items: Vec<(String, Vec<u8>)>,
        _text: Option<String>,
    ) -> Result<(), String> {
        Err(NO_CLIPBOARD.into())
    }
}

/// How many OS clipboard contexts this process tried to make.
static CONTEXTS_MADE: AtomicUsize = AtomicUsize::new(0);

/// How many OS clipboard contexts this process tried to make: zero in
/// every test.
pub fn native_contexts_made() -> usize {
    CONTEXTS_MADE.load(Ordering::SeqCst)
}

/// The OS clipboard, through `clipboard-rs`. It makes its one context on
/// first use and keeps it for the process (on X11 the owner must stay
/// alive to serve pastes); a context that cannot be made is tried again
/// on the next call.
#[derive(Default)]
pub struct NativeClipboard {
    ctx: Option<clipboard_rs::ClipboardContext>,
}

impl NativeClipboard {
    fn ctx(&mut self) -> Result<&clipboard_rs::ClipboardContext, String> {
        if self.ctx.is_none() {
            CONTEXTS_MADE.fetch_add(1, Ordering::SeqCst);
            self.ctx = Some(clipboard_rs::ClipboardContext::new().map_err(|e| e.to_string())?);
        }
        self.ctx.as_ref().ok_or_else(|| NO_CLIPBOARD.to_string())
    }
}

/// How long a read waits for a slow clipboard owner in all.
pub const PATIENCE: std::time::Duration = std::time::Duration::from_secs(2);

/// What clipboard-rs says when an X11 clipboard owner did not answer in
/// time (500 ms). Its setting for that time (`ClipboardContextX11Options`)
/// cannot reach the Linux context in 0.3.5, which only has `new()`.
pub const X11_TIMEOUT: &str = "Timeout while waiting for clipboard data";

/// `call`, asked again while it fails with [`X11_TIMEOUT`] and `patience`
/// has not run out: a slow owner (LibreOffice and Java apps answer late)
/// gets more tries before the clipboard counts as unreadable. clipboard-rs
/// skips an answer to an earlier request, so a late one does no harm. This
/// runs on the worker, so no frame waits.
pub fn patient<T>(
    patience: std::time::Duration,
    mut call: impl FnMut() -> Result<T, String>,
) -> Result<T, String> {
    let start = std::time::Instant::now();
    loop {
        match call() {
            Err(e) if e.contains(X11_TIMEOUT) && start.elapsed() < patience => {}
            other => return other,
        }
    }
}

impl SystemClipboard for NativeClipboard {
    fn found(&mut self) -> Result<Found, String> {
        use clipboard_rs::{Clipboard as _, ContentFormat};
        let c = self.ctx()?;
        let formats = patient(PATIENCE, || {
            c.available_formats().map_err(|e| e.to_string())
        })?;
        let marker = formats
            .iter()
            .any(|f| f == MARKER)
            .then(|| patient(PATIENCE, || c.get_buffer(MARKER).map_err(|e| e.to_string())).ok())
            .flatten();
        let files = c.has(ContentFormat::Files);
        let paths = if files {
            c.get_files().unwrap_or_default()
        } else {
            Vec::new()
        };
        Ok(Found {
            text: c.has(ContentFormat::Text),
            image: c.has(ContentFormat::Image),
            files,
            paths: paths.into_iter().map(local_path).collect(),
            formats,
            marker,
        })
    }

    fn buffer(&mut self, format: &str) -> Result<Vec<u8>, String> {
        use clipboard_rs::Clipboard as _;
        let c = self.ctx()?;
        patient(PATIENCE, || c.get_buffer(format).map_err(|e| e.to_string()))
    }

    fn text(&mut self) -> Result<String, String> {
        use clipboard_rs::Clipboard as _;
        let c = self.ctx()?;
        patient(PATIENCE, || c.get_text().map_err(|e| e.to_string()))
    }

    fn image_png(&mut self) -> Result<Vec<u8>, String> {
        use clipboard_rs::{Clipboard as _, common::RustImage as _};
        let c = self.ctx()?;
        let image = patient(PATIENCE, || c.get_image().map_err(|e| e.to_string()))?;
        let png = image.to_png().map_err(|e| e.to_string())?;
        Ok(png.get_bytes().to_vec())
    }

    fn write(&mut self, items: Vec<(String, Vec<u8>)>, text: Option<String>) -> Result<(), String> {
        use clipboard_rs::{Clipboard as _, ClipboardContent};
        let mut contents: Vec<ClipboardContent> = items
            .into_iter()
            .map(|(name, bytes)| ClipboardContent::Other(name, bytes))
            .collect();
        contents.extend(text.map(ClipboardContent::Text));
        // One set: on macOS each set of its own would replace the last.
        self.ctx()?.set(contents).map_err(|e| e.to_string())
    }
}

/// A linked file's local path: X11 gives `file://` URIs, macOS and
/// Windows give paths.
fn local_path(link: String) -> String {
    offer::file_uri_path(&link).unwrap_or(link)
}

/// The resolution of the PNG other apps get.
pub const PNG_DPI: f64 = 300.0;
/// The longest side of that PNG, in pixels: a bigger selection gets a
/// lower resolution.
pub const PNG_MAX_PX: f64 = 4096.0;

/// The PNG of `svg` (a page in mm): true size at [`PNG_DPI`], or at the
/// resolution that makes its long side [`PNG_MAX_PX`], on a transparent
/// background, with that resolution written in. `None` when the SVG
/// cannot be read or drawn.
pub fn png_of(svg: &str) -> Option<Vec<u8>> {
    let tree =
        usvg::Tree::from_str(svg, &usvg::Options::default(), &usvg::Resolvers::default()).ok()?;
    // usvg's sizes are CSS pixels, 96 to the inch.
    let size = tree.size();
    let (w_in, h_in) = (
        f64::from(size.width()) / 96.0,
        f64::from(size.height()) / 96.0,
    );
    let long_in = w_in.max(h_in);
    if !long_in.is_finite() || long_in <= 0.0 {
        return None;
    }
    let dpi = PNG_DPI.min(PNG_MAX_PX / long_in);
    let px = |inches: f64| ((inches * dpi).round() as u32).max(1);
    let mut pixmap = tiny_skia::Pixmap::new(px(w_in), px(h_in))?;
    let scale = (dpi / 96.0) as f32;
    resvg::render(
        &tree,
        tiny_skia::Transform::from_scale(scale, scale),
        &mut pixmap.as_mut(),
    );
    let png = pixmap.encode_png().ok()?;
    flatcraft_import::dpi::with_png_dpi(&png, dpi)
}

/// The names FlatCraft writes the SVG, PDF and PNG under on this system.
pub struct WriteNames {
    pub svg: &'static str,
    pub pdf: &'static str,
    pub png: &'static str,
}

#[cfg(target_os = "macos")]
pub const WRITE_NAMES: WriteNames = WriteNames {
    svg: "public.svg-image",
    pdf: "com.adobe.pdf",
    png: "public.png",
};

#[cfg(target_os = "windows")]
pub const WRITE_NAMES: WriteNames = WriteNames {
    svg: "image/svg+xml",
    pdf: "Portable Document Format",
    png: "PNG",
};

#[cfg(not(any(target_os = "macos", target_os = "windows")))]
pub const WRITE_NAMES: WriteNames = WriteNames {
    svg: "image/svg+xml",
    pdf: "application/pdf",
    png: "image/png",
};

/// What one write puts on the clipboard: the marker with this window's
/// `token` first, then the SVG, PDF and PNG that are there, and the
/// plain text.
pub fn write_items(
    out: Outgoing,
    png: Option<Vec<u8>>,
    token: &[u8],
) -> (Vec<(String, Vec<u8>)>, Option<String>) {
    let mut items = vec![(MARKER.to_string(), token.to_vec())];
    if let Some(svg) = out.svg {
        items.push((WRITE_NAMES.svg.to_string(), svg.into_bytes()));
    }
    if let Some(pdf) = out.pdf {
        items.push((WRITE_NAMES.pdf.to_string(), pdf));
    }
    if let Some(png) = png {
        items.push((WRITE_NAMES.png.to_string(), png));
    }
    (items, out.text)
}

/// What Paste asks for: the first kind there, or one kind.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Want {
    Paste,
    As(Kind),
}

/// A Paste the worker reads the clipboard for.
#[derive(Debug, Clone, PartialEq)]
pub struct PasteRequest {
    pub doc_id: u64,
    pub want: Want,
    pub at_mm: [f64; 2],
    pub top_left: bool,
    pub in_place: bool,
    pub group_id: Option<u64>,
    pub has_objects: bool,
}

/// What a read of the clipboard gave.
#[derive(Debug, Clone, PartialEq)]
pub enum Read {
    /// FlatCraft's own objects: `object.paste`.
    Objects,
    /// The params of an `object.paste_data`.
    Data(serde_json::Value),
    /// The linked files Import takes, to import as a drop on the mat.
    Files(Vec<PathBuf>),
    /// Nothing FlatCraft can paste.
    Nothing(Unusable),
    /// Nothing FlatCraft can paste, and the shapes there (SVG or PDF)
    /// have no lines to cut.
    NoCutLines,
    /// The kind "Paste as..." asked for is no longer on the clipboard:
    /// another app copied since the menu looked.
    Changed,
    /// The clipboard cannot be read.
    Unavailable,
}

/// A look at the clipboard: what is there, and the clues
/// [`offer::kinds`] asks for (see [`clues`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub found: Found,
    pub clues: Clues,
}

/// What a Paste reads from the clipboard (on the worker): the kind it
/// asks for ([`Want`]) among those there, in Paste's order, and the
/// `object.paste_data` params for it.
///
/// - The marker with `token` and an object clipboard that holds something
///   (`req.has_objects`), or a readable but empty clipboard with one, give
///   [`Read::Objects`].
/// - Nothing usable gives [`Read::Nothing`] with the reason; a kind asked
///   for that is no longer there, [`Read::Changed`].
/// - A format that is listed but cannot be read gives way to the next
///   kind there, and so does an SVG or PDF with no cut lines (a photo
///   copied in Keynote or Preview comes as a PDF that only holds the
///   picture, next to the picture itself); when none is left,
///   [`Unusable::Unknown`]. Never the older objects: another app copied
///   last.
/// - Only file links give [`Read::Files`], the linked files Import takes
///   that are still there; none left gives [`Unusable::FileLink`].
/// - Only a clipboard that cannot be read at all gives
///   [`Read::Unavailable`].
///
/// Where it lands: an SVG or PDF keeps its place on its page, as an
/// import does (no `at_mm`), unless it is pasted here (`req.top_left`) or
/// with a plain Paste into an entered group (`req.group_id`); Paste in
/// place keeps it in a group too. A picture or text carries no place and
/// lands at `req.at_mm`, centred, or top-left for Paste here.
pub fn read(clip: &mut dyn SystemClipboard, req: &PasteRequest, token: &[u8]) -> Read {
    let Ok(found) = clip.found() else {
        return Read::Unavailable;
    };
    // The text read for the clues, kept for the paste.
    let mut cached: Option<Result<String, String>> = None;
    let kinds = offer::kinds(&found, token, req.has_objects, || {
        clues(clip, &found, &mut cached)
    });
    // The kinds to try, in order: for Paste every kind there, for Paste
    // as... the one asked for.
    let tries: Vec<Kind> = match req.want {
        Want::Paste => kinds.clone(),
        Want::As(k) => kinds.iter().copied().filter(|x| *x == k).collect(),
    };
    match tries.first() {
        None if matches!(req.want, Want::As(_)) => return Read::Changed,
        None => return Read::Nothing(offer::unusable(&found)),
        Some(Kind::Objects) => return Read::Objects,
        // Looked at again: a file may be gone since the look.
        Some(Kind::Files) => {
            let files = files_of(&found);
            return if files.is_empty() {
                Read::Nothing(Unusable::FileLink)
            } else {
                Read::Files(files)
            };
        }
        Some(_) => {}
    }
    // Another app copied last: a format that is listed but cannot be read
    // gives way to the next one, and never to FlatCraft's older objects.
    // Shapes were read but had no cut lines: the card says so.
    let mut no_lines = false;
    let got = tries.into_iter().find_map(|kind| {
        read_kind(clip, &found, &mut cached, kind)
            .inspect_err(|e| no_lines |= e == NO_CUT_LINES)
            .ok()
    });
    let Some((kind, name, data, font)) = got else {
        return if no_lines {
            Read::NoCutLines
        } else {
            Read::Nothing(Unusable::Unknown)
        };
    };
    let mut params = serde_json::json!({ "kind": name, "data": data });
    match (kind, &font) {
        (Kind::RichText, Some(f)) => {
            params["font"] = serde_json::to_value(f).unwrap_or_default();
        }
        (Kind::PlainText, _) => params["plain"] = true.into(),
        _ => {}
    }
    // Paste in place always keeps the place; a plain Paste keeps it
    // outside an entered group.
    let keeps_its_place = matches!(kind, Kind::Svg | Kind::Pdf)
        && !req.top_left
        && (req.in_place || req.group_id.is_none());
    if !keeps_its_place {
        params["at_mm"] = serde_json::json!(req.at_mm);
        params["anchor"] = if req.top_left { "top_left" } else { "centre" }.into();
    }
    if let Some(g) = req.group_id {
        params["group_id"] = g.into();
    }
    Read::Data(params)
}

/// What [`read`] sends for `kind`: the kind it goes as, the
/// `object.paste_data` kind, the data and the font facts. An error when its
/// format cannot be read, or when it is an SVG or PDF with no cut lines.
fn read_kind(
    clip: &mut dyn SystemClipboard,
    found: &Found,
    cached: &mut Option<Result<String, String>>,
    kind: Kind,
) -> Result<
    (
        Kind,
        &'static str,
        serde_json::Value,
        Option<rich::FontFacts>,
    ),
    String,
> {
    match kind {
        Kind::Objects | Kind::Files => Err("no bytes on the clipboard".into()),
        Kind::Svg => match offer::first_name(found, offer::SVG) {
            Some(name) => clip.buffer(name),
            None => text_of(cached, clip).map(String::into_bytes),
        }
        .and_then(|b| cuts_something(false, b))
        .map(|b| (kind, "svg", data_of(&b), None)),
        Kind::Pdf => buffer_of(clip, found, offer::PDF)
            .and_then(|b| cuts_something(true, b))
            .map(|b| (kind, "pdf", data_of(&b), None)),
        Kind::Picture => {
            let name = [offer::PNG, offer::TIFF, offer::JPEG]
                .into_iter()
                .find_map(|names| offer::first_name(found, names));
            match name {
                Some(name) => clip.buffer(name),
                None => clip.image_png(),
            }
            .map(|b| (kind, "image", data_of(&b), None))
        }
        // The words come from the text; RTF or HTML that cannot be read
        // only loses the font facts.
        Kind::RichText => text_of(cached, clip).map(|words| {
            let mut facts_of = |names: &[&str], read: fn(&str) -> Option<rich::FontFacts>| {
                let bytes = clip.buffer(offer::first_name(found, names)?).ok()?;
                read(&String::from_utf8_lossy(&bytes))
            };
            let facts = facts_of(offer::RTF, rich::rtf_facts)
                .or_else(|| facts_of(offer::HTML, rich::html_facts));
            match facts {
                Some(f) => (kind, "text", words.into(), Some(f)),
                // No facts to read: the words alone.
                None => (Kind::PlainText, "text", words.into(), None),
            }
        }),
        Kind::PlainText => text_of(cached, clip).map(|words| (kind, "text", words.into(), None)),
    }
}

/// The bytes of an SVG, or a PDF (`pdf`), that gives cut lines; an
/// error for one that gives none, so the next kind is tried. This reads
/// it once more than the paste does, here on the worker.
/// A panic in that check (in hayro or usvg) is not "nothing": the bytes
/// go on, and the paste says what is wrong with them. Never the older
/// objects.
fn cuts_something(pdf: bool, bytes: Vec<u8>) -> Result<Vec<u8>, String> {
    let nothing =
        std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| shape_check()(pdf, &bytes)))
            .unwrap_or_else(|_| {
                eprintln!(
                    "flatcraft: checking the pasted shapes failed; they are pasted as they are"
                );
                false
            });
    if nothing {
        Err(NO_CUT_LINES.into())
    } else {
        Ok(bytes)
    }
}

/// The error of [`cuts_something`] for shapes with no cut lines.
const NO_CUT_LINES: &str = "no cut lines";

/// What decides that an SVG, or a PDF, gives no cut lines.
type ShapeCheck = fn(bool, &[u8]) -> bool;

#[cfg(test)]
thread_local! {
    /// A test's stand-in for [`flatcraft_engine::paste::cuts_nothing`].
    static SHAPE_CHECK: std::cell::Cell<Option<ShapeCheck>> = const { std::cell::Cell::new(None) };
}

/// The check [`cuts_something`] runs.
fn shape_check() -> ShapeCheck {
    #[cfg(test)]
    if let Some(check) = SHAPE_CHECK.with(std::cell::Cell::get) {
        return check;
    }
    flatcraft_engine::paste::cuts_nothing
}

/// What [`offer::kinds`] asks about `found`: whether its text is an SVG
/// document or only names the linked files, and whether a linked file
/// can be imported. The text read is kept in `cached`.
fn clues(
    clip: &mut dyn SystemClipboard,
    found: &Found,
    cached: &mut Option<Result<String, String>>,
) -> Clues {
    let file = offer::has_file(found);
    let svg_format = offer::first_name(found, offer::SVG).is_some();
    let text = if found.text && (file || !svg_format) {
        cached.get_or_insert_with(|| clip.text()).as_ref().ok()
    } else {
        None
    };
    Clues {
        svg_text: !svg_format && text.is_some_and(|t| offer::looks_like_svg(t)),
        text_names_files: file && text.is_some_and(|t| offer::names_files(t, &found.paths)),
        importable_file: file && !files_of(found).is_empty(),
    }
}

/// The linked files of `found` that are there and that Import takes, in
/// their order.
pub fn files_of(found: &Found) -> Vec<PathBuf> {
    found
        .paths
        .iter()
        .map(PathBuf::from)
        .filter(|p| importable(p))
        .collect()
}

/// A file Import takes (as a drop on the mat), that is there.
fn importable(path: &Path) -> bool {
    super::import_dialog::drop_kind(path) == super::import_dialog::DropKind::Import
        && path.is_file()
}

/// The plain text: the one read already, else a read now.
fn text_of(
    cached: &mut Option<Result<String, String>>,
    clip: &mut dyn SystemClipboard,
) -> Result<String, String> {
    cached.take().unwrap_or_else(|| clip.text())
}

/// The `data` of bytes: base64.
fn data_of(bytes: &[u8]) -> serde_json::Value {
    flatcraft_engine::paste::data_param(bytes).into()
}

/// The bytes of the first of `names` on the clipboard.
fn buffer_of(
    clip: &mut dyn SystemClipboard,
    found: &Found,
    names: &[&str],
) -> Result<Vec<u8>, String> {
    let name = offer::first_name(found, names).ok_or_else(|| "not there".to_string())?;
    clip.buffer(name)
}

/// Where a Paste lands its block in the view: the centre of the part of
/// the mat (`mat`, mm) the canvas (`canvas`, points) shows with `view`.
/// When the canvas shows none of the mat, or is not laid out yet, the
/// mat's centre.
pub fn view_centre_mm(view: CanvasView, canvas: egui::Rect, mat: kurbo::Rect) -> [f64; 2] {
    let a = view.screen_to_mm(canvas.min);
    let b = view.screen_to_mm(canvas.max);
    let shown = kurbo::Rect::from_points(a, b).intersect(mat);
    let finite = [shown.x0, shown.y0, shown.x1, shown.y1]
        .iter()
        .all(|v| v.is_finite());
    let c = if finite && shown.width() > 0.0 && shown.height() > 0.0 {
        shown.center()
    } else {
        mat.center()
    };
    [c.x, c.y]
}

/// The title of the card of a Paste with nothing usable on the clipboard.
pub const NOTHING_USABLE: &str = "Nothing FlatCraft can paste";

/// The title and detail of the card of a Paste that found nothing usable,
/// naming what it found (`u`).
pub fn nothing_usable_text(u: Unusable) -> (&'static str, String) {
    let detail = match u {
        Unusable::FileLink => FILE_LINK_CARD.to_string(),
        Unusable::Nothing => nothing_detail("nothing"),
        Unusable::Unknown => nothing_detail("something FlatCraft cannot read"),
    };
    (NOTHING_USABLE, detail)
}

/// What the card of a Paste says the clipboard holds (`found`) and what
/// FlatCraft takes.
fn nothing_detail(found: &str) -> String {
    format!(
        "The clipboard holds {found}. FlatCraft takes shapes (SVG or PDF), pictures and text. Copy one of those and try again. For a file, use Import or drop it on the mat."
    )
}

/// The card's detail when the shapes on the clipboard have no lines to
/// cut and nothing else there can be pasted.
pub const NO_CUT_LINES_CARD: &str = "The clipboard holds shapes (SVG or PDF) with no lines to cut. Often they only hold a picture, as when Keynote or Preview copies a photo. Copy the picture itself and paste again: FlatCraft turns it into cut lines.";

/// The card's detail when the clipboard links only to files FlatCraft
/// cannot import, or to files that are gone.
pub const FILE_LINK_CARD: &str = "The clipboard holds a file link to a file FlatCraft cannot import, or to one that is gone. Paste takes links to SVG, PDF, Illustrator, DXF and picture files, and copied shapes, pictures and text. To bring in a file, use Import or drop it on the mat.";

/// The title of the "Paste as..." submenu.
pub const PASTE_AS: &str = "Paste as...";

/// What "Paste as..." does, for its hover card.
pub const PASTE_AS_CARD: &str = "Pastes what is on the clipboard the way you pick, when it holds more than one kind of thing.\nShapes from Inkscape can come as SVG or as PDF, words as text with their font or as plain text.";

/// Why "Paste as..." is dimmed with one kind on the clipboard.
pub const ONE_KIND: &str = "The clipboard holds one kind of thing, so Paste does it already.";

/// Why "Paste as..." is dimmed while FlatCraft cannot see what the
/// clipboard holds (not looked at yet, or it cannot be read).
pub const CLIPBOARD_UNKNOWN: &str = "FlatCraft cannot see what the clipboard holds right now, so there is nothing to pick from. Paste still brings in what you copied in FlatCraft.";

/// The title of the card of a "Paste as..." row whose kind is gone.
pub const CHANGED: &str = "The clipboard changed";

/// What that card says.
pub const CHANGED_CARD: &str = "What you picked is no longer on the clipboard: something else was copied since the menu opened. Open Paste as... again to see what is there now.";

/// The row of `k` in "Paste as...".
pub fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Objects => "Objects from FlatCraft",
        Kind::Svg => "Shapes (SVG)",
        Kind::Pdf => "Shapes (PDF)",
        Kind::Picture => "Picture, traced",
        Kind::RichText => "Text with its font",
        Kind::PlainText => "Plain text",
        Kind::Files => "File, imported",
    }
}

/// What the row of `k` pastes, for its hover card.
pub fn kind_card(k: Kind) -> &'static str {
    match k {
        Kind::Objects => {
            "Pastes what you copied in FlatCraft, whole: groups, links and cut settings come along."
        }
        Kind::Svg => "Pastes the copied shapes as lines at their true size, like an imported SVG.",
        Kind::Pdf => {
            "Pastes the copied PDF as lines at their true size. Its text arrives as outlines, so no font is needed."
        }
        Kind::Picture => {
            "Pastes the copied picture and traces it into cut lines, like an imported picture. It gets the same card as an imported picture."
        }
        Kind::RichText => {
            "Pastes the words as a text in the font and size they had, when that font is on this computer."
        }
        Kind::PlainText => {
            "Pastes just the words, in IBM Plex Sans at the default size. Handy when the copied font is too fancy for a blade."
        }
        Kind::Files => {
            "Imports the copied files, just like dropping them on the mat.\nSVG, PDF, Illustrator, DXF (the drawing format CAD programs save) and picture files come at their true size. The clipboard holds links to the files, not their content."
        }
    }
}

/// Why "Paste as..." is dimmed with the kinds of the last look (`offer`,
/// `None` while unknown or unreadable): there is nothing to pick with
/// fewer than two. `None` when it can run.
pub fn paste_as_blocked(offer: Option<&[Kind]>) -> Option<&'static str> {
    match offer.map(<[Kind]>::len) {
        None => Some(CLIPBOARD_UNKNOWN),
        Some(0) => Some(super::clipboard::NOTHING_ANYWHERE),
        Some(1) => Some(ONE_KIND),
        Some(_) => None,
    }
}

/// What the worker answers.
#[derive(Debug, Clone, PartialEq)]
pub enum Reply {
    Looked(Result<Look, String>),
    Written(Result<(), String>),
    Read(PasteRequest, Read),
}

/// The work the worker does, in order.
enum Job {
    Write(Box<CopySnapshot>, Vec<u8>),
    Look,
    Read(PasteRequest, Vec<u8>),
    /// The window lost the focus.
    FocusLost,
}

/// The clipboard worker: one thread, its jobs in order (first in, first
/// out). The window polls it once per frame.
pub struct ClipWorker {
    jobs: Option<mpsc::Sender<Job>>,
    replies: mpsc::Receiver<Vec<Reply>>,
    /// Jobs sent whose replies the window has not taken yet.
    pending: usize,
    /// The last look; `None` while unknown or when the clipboard cannot be
    /// read.
    look: Option<Look>,
    /// This window's token, which its marker carries. The only copy:
    /// every write takes it from here.
    token: Vec<u8>,
    /// The window's context, for [`Self::on`].
    ctx: egui::Context,
    /// How many copies the worker made bytes for.
    made: Arc<AtomicUsize>,
    /// The worker is gone and the window was told so.
    gone_told: bool,
}

impl ClipWorker {
    /// Starts the worker on `clip`. It asks `ctx` for a frame when a reply
    /// changes something.
    pub fn new(clip: Box<dyn SystemClipboard>, ctx: egui::Context) -> Self {
        let (jobs_tx, jobs_rx) = mpsc::channel();
        let (replies_tx, replies) = mpsc::channel();
        let repaint = ctx.clone();
        let made = Arc::new(AtomicUsize::new(0));
        let counter = made.clone();
        let spawned = std::thread::Builder::new()
            .name("flatcraft-clipboard".into())
            .spawn(move || work(clip, &jobs_rx, &replies_tx, &repaint, &counter));
        let jobs = match spawned {
            Ok(_) => Some(jobs_tx),
            // No thread: other apps get nothing, as without a clipboard.
            Err(e) => {
                eprintln!("flatcraft: cannot start the clipboard worker: {e}");
                None
            }
        };
        Self {
            jobs,
            replies,
            pending: 0,
            look: None,
            token: Vec::new(),
            ctx,
            made,
            gone_told: false,
        }
    }

    /// A new worker on `clip`, with the same window and token. This one
    /// ends once it is dropped.
    pub fn on(&self, clip: Box<dyn SystemClipboard>) -> Self {
        Self::new(clip, self.ctx.clone()).with_token(self.token.clone())
    }

    /// The token this window's marker carries.
    pub fn with_token(mut self, token: Vec<u8>) -> Self {
        self.token = token;
        self
    }

    /// The token this window's marker carries.
    pub fn token(&self) -> &[u8] {
        &self.token
    }

    /// How many copies this worker made the SVG, PDF and PNG for (none
    /// while the clipboard cannot be reached).
    pub fn copies_made(&self) -> usize {
        self.made.load(Ordering::SeqCst)
    }

    fn send(&mut self, job: Job) {
        if let Some(jobs) = &self.jobs {
            if jobs.send(job).is_ok() {
                self.pending += 1;
            } else {
                self.jobs = None;
            }
        }
    }

    /// Writes what `snap` gives other apps, with this window's marker,
    /// then looks at the clipboard again. The bytes are made on the
    /// worker.
    pub fn write(&mut self, snap: CopySnapshot) {
        let token = self.token.clone();
        self.send(Job::Write(Box::new(snap), token));
    }

    /// Looks at what the clipboard holds now.
    pub fn look(&mut self) {
        self.send(Job::Look);
    }

    /// The window lost the focus: another app may copy now, so a Copy
    /// that missed the clipboard no longer keeps Paste on the objects
    /// (see [`work`]).
    pub fn focus_lost(&mut self) {
        self.send(Job::FocusLost);
    }

    /// Reads the clipboard for a Paste ([`read`] on the worker). The
    /// answer always comes, as [`Reply::Read`].
    pub fn read(&mut self, req: PasteRequest) {
        let token = self.token.clone();
        self.send(Job::Read(req, token));
    }

    /// The replies that came in. Never waits.
    pub fn poll(&mut self) -> Vec<Reply> {
        let mut out = Vec::new();
        loop {
            match self.replies.try_recv() {
                Ok(replies) => {
                    self.pending = self.pending.saturating_sub(1);
                    for r in &replies {
                        if let Reply::Looked(look) = r {
                            self.look = look.as_ref().ok().cloned();
                        }
                    }
                    out.extend(replies);
                }
                Err(mpsc::TryRecvError::Empty) => break,
                // The worker died: nothing more comes.
                Err(mpsc::TryRecvError::Disconnected) => {
                    self.pending = 0;
                    self.jobs = None;
                    if !self.gone_told {
                        self.gone_told = true;
                        eprintln!(
                            "flatcraft: the clipboard worker stopped; other apps get no more copies until FlatCraft starts again"
                        );
                    }
                    break;
                }
            }
        }
        out
    }

    /// A job was sent and its reply not taken yet.
    pub fn busy(&self) -> bool {
        self.pending > 0
    }

    /// The kinds the last look found, in Paste's order, with the object
    /// clipboard holding something (`has_objects`) or not; `None` while
    /// unknown or unreadable.
    pub fn offer(&self, has_objects: bool) -> Option<Vec<Kind>> {
        self.look
            .as_ref()
            .map(|l| offer::kinds(&l.found, &self.token, has_objects, || l.clues))
    }
}

/// The worker's loop: one job after another until the window goes.
///
/// A Copy whose write fails, or whose look right after does not find
/// this window's marker (a write can say it worked and still leave a
/// format out), missed the clipboard: the other app's older copy is
/// still there. Until the window loses the focus (another app needs it
/// to copy) or a Copy lands, Paste then takes the object clipboard; the
/// worker keeps this itself, so a Paste queued right after the Copy
/// already knows it.
fn work(
    mut clip: Box<dyn SystemClipboard>,
    jobs: &mpsc::Receiver<Job>,
    replies: &mpsc::Sender<Vec<Reply>>,
    ctx: &egui::Context,
    made: &AtomicUsize,
) {
    // The last look sent: a look that found the same asks for no frame.
    let mut last: Option<Result<Look, String>> = None;
    // The last Copy missed the clipboard.
    let mut missed = false;
    for job in jobs {
        let (answer, changed) = match job {
            Job::Write(snap, token) => {
                let written = guarded("giving the copy to other apps", || {
                    // A clipboard that cannot be reached gets no bytes
                    // made for it (a big PNG is slow).
                    clip.found()?;
                    made.fetch_add(1, Ordering::SeqCst);
                    let out = snap.outgoing();
                    let png = out.svg.as_deref().and_then(png_of);
                    let (items, text) = write_items(out, png, &token);
                    clip.write(items, text)
                })
                .and_then(|r| r);
                let looked = guarded_look(clip.as_mut());
                let landed = looked
                    .as_ref()
                    .is_ok_and(|l| l.found.marker.as_deref() == Some(token.as_slice()));
                missed = written.is_err() || !landed;
                last = Some(looked.clone());
                (vec![Reply::Written(written), Reply::Looked(looked)], true)
            }
            // An empty answer: the window counts every job's answer.
            Job::FocusLost => {
                missed = false;
                (Vec::new(), false)
            }
            Job::Look => {
                let looked = guarded_look(clip.as_mut());
                let changed = last.as_ref() != Some(&looked);
                last = Some(looked.clone());
                (vec![Reply::Looked(looked)], changed)
            }
            // A read is always answered, and always asks for a frame: the
            // paste waits for it.
            Job::Read(req, token) => {
                let got = if missed && req.has_objects && req.want == Want::Paste {
                    Read::Objects
                } else {
                    guarded("reading the clipboard", || {
                        read(clip.as_mut(), &req, &token)
                    })
                    .unwrap_or(Read::Unavailable)
                };
                (vec![Reply::Read(req, got)], true)
            }
        };
        if replies.send(answer).is_err() {
            return;
        }
        if changed {
            ctx.request_repaint();
        }
    }
}

/// Runs `f` and turns a panic in it into an error, with one line on
/// stderr, so the worker lives on and the next copy tries again.
fn guarded<T>(what: &str, f: impl FnOnce() -> T) -> Result<T, String> {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).map_err(|_| {
        eprintln!("flatcraft: {what} failed; the next copy tries again");
        format!("{what} failed")
    })
}

/// [`look`], with a panic in it as an error.
fn guarded_look(clip: &mut dyn SystemClipboard) -> Result<Look, String> {
    guarded("looking at the clipboard", || look(clip)).and_then(|r| r)
}

/// A look at the clipboard, with every clue [`offer::kinds`] may ask.
fn look(clip: &mut dyn SystemClipboard) -> Result<Look, String> {
    let found = clip.found()?;
    let clues = clues(clip, &found, &mut None);
    Ok(Look { found, clues })
}

#[cfg(test)]
mod tests {
    use super::*;

    const PAGE_20MM: &str = include_str!("../../../flatcraft-engine/tests/fixtures/page_20mm.svg");
    const PAGE_500X100MM: &str =
        include_str!("../../../flatcraft-engine/tests/fixtures/page_500x100mm.svg");

    fn size(png: &[u8]) -> (u32, u32) {
        let p = tiny_skia::Pixmap::decode_png(png).unwrap();
        (p.width(), p.height())
    }

    #[test]
    fn the_png_is_300_dpi_at_true_size() {
        let png = png_of(PAGE_20MM).expect("a PNG");
        // 20 / 25.4 * 300 = 236.2
        assert_eq!(size(&png), (236, 236));
        let dpi = flatcraft_import::dpi::read_dpi(&png).unwrap();
        assert!((dpi - 300.0).abs() < 0.05, "{dpi}");
    }

    #[test]
    fn a_big_selection_is_capped_at_4096_px() {
        let png = png_of(PAGE_500X100MM).expect("a PNG");
        let (w, h) = size(&png);
        assert_eq!(w, 4096);
        // 100 mm at the same resolution.
        assert_eq!(h, (4096.0_f64 / 5.0).round() as u32);
        let dpi = flatcraft_import::dpi::read_dpi(&png).unwrap();
        let want = 4096.0 / 500.0 * 25.4;
        assert!((dpi - want).abs() < 0.05, "{dpi} {want}");
    }

    #[test]
    fn a_slow_clipboard_owner_gets_more_tries() {
        use std::time::Duration;
        // Two timeouts, then the answer.
        let mut tries = 0;
        let got = patient(PATIENCE, || {
            tries += 1;
            if tries < 3 {
                Err(X11_TIMEOUT.to_string())
            } else {
                Ok(tries)
            }
        });
        assert_eq!(got, Ok(3));
        // Another error is not asked again.
        let mut tries = 0;
        let got: Result<(), String> = patient(PATIENCE, || {
            tries += 1;
            Err("no such format".into())
        });
        assert_eq!((got, tries), (Err("no such format".into()), 1));
        // Out of patience: the timeout stands.
        let mut tries = 0;
        let got: Result<(), String> = patient(Duration::ZERO, || {
            tries += 1;
            Err(X11_TIMEOUT.into())
        });
        assert_eq!((got, tries), (Err(X11_TIMEOUT.into()), 1));
    }

    #[test]
    fn the_marker_comes_first_with_the_token() {
        let out = Outgoing {
            svg: Some("svg bytes".into()),
            pdf: Some(b"%PDF".to_vec()),
            text: Some("words".into()),
        };
        let (items, text) = write_items(out, Some(b"png".to_vec()), b"tok");
        let names: Vec<&str> = items.iter().map(|(n, _)| n.as_str()).collect();
        assert_eq!(
            names,
            [MARKER, WRITE_NAMES.svg, WRITE_NAMES.pdf, WRITE_NAMES.png]
        );
        assert_eq!(items[0].1, b"tok");
        assert_eq!(items[1].1, b"svg bytes");
        assert_eq!(items[2].1, b"%PDF");
        assert_eq!(items[3].1, b"png");
        assert_eq!(text.as_deref(), Some("words"));
    }

    #[test]
    fn without_shapes_only_the_marker_and_the_text_go() {
        let out = Outgoing {
            text: Some("A".into()),
            ..Outgoing::default()
        };
        let (items, text) = write_items(out, None, b"tok");
        assert_eq!(items, vec![(MARKER.to_string(), b"tok".to_vec())]);
        assert_eq!(text.as_deref(), Some("A"));
    }

    /// A readable, empty clipboard.
    struct Empty;

    impl SystemClipboard for Empty {
        fn found(&mut self) -> Result<Found, String> {
            Ok(Found::default())
        }
        fn buffer(&mut self, _: &str) -> Result<Vec<u8>, String> {
            Err(String::new())
        }
        fn text(&mut self) -> Result<String, String> {
            Err(String::new())
        }
        fn image_png(&mut self) -> Result<Vec<u8>, String> {
            Err(String::new())
        }
        fn write(&mut self, _: Vec<(String, Vec<u8>)>, _: Option<String>) -> Result<(), String> {
            Ok(())
        }
    }

    /// A clipboard whose first look panics.
    struct PanicsOnce(bool);

    impl SystemClipboard for PanicsOnce {
        fn found(&mut self) -> Result<Found, String> {
            if !self.0 {
                self.0 = true;
                panic!("a broken clipboard");
            }
            Ok(Found::default())
        }
        fn buffer(&mut self, _: &str) -> Result<Vec<u8>, String> {
            Err(String::new())
        }
        fn text(&mut self) -> Result<String, String> {
            Err(String::new())
        }
        fn image_png(&mut self) -> Result<Vec<u8>, String> {
            Err(String::new())
        }
        fn write(&mut self, _: Vec<(String, Vec<u8>)>, _: Option<String>) -> Result<(), String> {
            Ok(())
        }
    }

    fn drain(w: &mut ClipWorker) -> Vec<Reply> {
        let start = std::time::Instant::now();
        let mut out = Vec::new();
        while w.busy() {
            out.extend(w.poll());
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        out
    }

    #[test]
    fn a_panic_on_the_worker_is_an_error_and_the_worker_goes_on() {
        let mut w = ClipWorker::new(Box::new(PanicsOnce(false)), egui::Context::default());
        w.look();
        let first = drain(&mut w);
        assert!(
            matches!(first.as_slice(), [Reply::Looked(Err(_))]),
            "{first:?}"
        );
        w.look();
        let second = drain(&mut w);
        assert!(
            matches!(second.as_slice(), [Reply::Looked(Ok(_))]),
            "{second:?}"
        );
    }

    /// A clipboard in memory, for the reads.
    #[derive(Default)]
    struct Mem {
        formats: Vec<(&'static str, Vec<u8>)>,
        text: Option<String>,
        image: Option<Vec<u8>>,
        /// The paths the file links point to.
        paths: Vec<String>,
    }

    impl SystemClipboard for Mem {
        fn found(&mut self) -> Result<Found, String> {
            Ok(Found {
                formats: self.formats.iter().map(|(n, _)| (*n).to_string()).collect(),
                text: self.text.is_some(),
                image: self.image.is_some(),
                files: !self.paths.is_empty(),
                paths: self.paths.clone(),
                marker: self
                    .formats
                    .iter()
                    .find(|(n, _)| *n == MARKER)
                    .map(|(_, b)| b.clone()),
            })
        }
        fn buffer(&mut self, format: &str) -> Result<Vec<u8>, String> {
            self.formats
                .iter()
                .find(|(n, _)| *n == format)
                .map(|(_, b)| b.clone())
                .ok_or_else(|| format!("no {format}"))
        }
        fn text(&mut self) -> Result<String, String> {
            self.text.clone().ok_or_else(|| "no text".into())
        }
        fn image_png(&mut self) -> Result<Vec<u8>, String> {
            self.image.clone().ok_or_else(|| "no picture".into())
        }
        fn write(&mut self, _: Vec<(String, Vec<u8>)>, _: Option<String>) -> Result<(), String> {
            Ok(())
        }
    }

    const SQUARE: &[u8] =
        include_bytes!("../../../flatcraft-engine/tests/fixtures/square_20mm.svg");
    const WORDS_RTF: &[u8] = include_bytes!("../../../flatcraft-engine/tests/fixtures/words.rtf");

    fn req(want: Want) -> PasteRequest {
        PasteRequest {
            doc_id: 1,
            want,
            at_mm: [10.0, 20.0],
            top_left: false,
            in_place: false,
            group_id: None,
            has_objects: false,
        }
    }

    fn data(read: Read) -> serde_json::Value {
        match read {
            Read::Data(params) => params,
            other => panic!("not data: {other:?}"),
        }
    }

    /// The kind the params `p` paste.
    fn kind_of(p: &serde_json::Value) -> Kind {
        match p["kind"].as_str() {
            Some("svg") => Kind::Svg,
            Some("pdf") => Kind::Pdf,
            Some("image") => Kind::Picture,
            Some("text") if p["plain"] == true => Kind::PlainText,
            Some("text") if p.get("font").is_some() => Kind::RichText,
            _ => panic!("no kind: {p}"),
        }
    }

    #[test]
    fn read_picks_by_the_order_and_builds_the_params() {
        let mut clip = Mem {
            formats: vec![
                (offer::PDF[0], b"%PDF-1.4".to_vec()),
                (offer::SVG[1], SQUARE.to_vec()),
            ],
            text: Some("words".into()),
            ..Mem::default()
        };
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::Svg);
        // Shapes keep the place on their page, as an import does.
        assert_eq!(
            p,
            serde_json::json!({
                "kind": "svg",
                "data": flatcraft_engine::paste::data_param(SQUARE),
            })
        );
        // Inside an entered group they land in the view, and join it.
        let mut r = req(Want::Paste);
        r.group_id = Some(3);
        let p = data(read(&mut clip, &r, b"tok"));
        assert_eq!(p["at_mm"], serde_json::json!([10.0, 20.0]));
        assert_eq!(p["anchor"], "centre");
        assert_eq!(p["group_id"], 3);
        // Paste in place keeps the page's place, also in a group.
        r.in_place = true;
        let p = data(read(&mut clip, &r, b"tok"));
        assert!(p.get("at_mm").is_none(), "{p}");
        assert_eq!(p["group_id"], 3);
        // One kind asked for: that one, when it is there.
        let mut r = req(Want::As(Kind::Pdf));
        r.top_left = true;
        r.group_id = Some(7);
        let p = data(read(&mut clip, &r, b"tok"));
        assert_eq!(kind_of(&p), Kind::Pdf);
        assert_eq!(p["kind"], "pdf");
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(b"%PDF-1.4"));
        assert_eq!(p["anchor"], "top_left");
        assert_eq!(p["group_id"], 7);
        let p = data(read(&mut clip, &req(Want::As(Kind::PlainText)), b"tok"));
        assert_eq!(kind_of(&p), Kind::PlainText);
        assert_eq!(p["kind"], "text");
        assert_eq!(p["data"], "words");
        assert_eq!(p["plain"], true);
        // Text carries no place: it lands in the view.
        assert_eq!(p["at_mm"], serde_json::json!([10.0, 20.0]));
        assert_eq!(p["anchor"], "centre");
        // A kind picked that is no longer there: the clipboard changed.
        assert_eq!(
            read(&mut clip, &req(Want::As(Kind::Picture)), b"tok"),
            Read::Changed
        );
    }

    #[test]
    fn shapes_with_no_cut_lines_give_way_to_the_picture() {
        use flatcraft_import::pdf::testing::picture_pdf;
        // Keynote: a PDF that only holds the photo, and the photo.
        let pdf = picture_pdf(8, 8);
        let mut clip = Mem {
            formats: vec![
                (offer::PDF[0], pdf.clone()),
                (offer::TIFF[0], DOT_TIFF.to_vec()),
            ],
            ..Mem::default()
        };
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::Picture);
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(DOT_TIFF));
        // An SVG with no cut lines too: here the SVG of that PDF.
        let svg = flatcraft_import::pdf::first_page_svg(&pdf).unwrap().svg;
        clip.formats[0] = (offer::SVG[1], svg.into_bytes());
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::Picture);
        // Nothing left after it: the card that says why, never an empty
        // object.
        clip.formats.truncate(1);
        clip.formats[0] = (offer::PDF[0], pdf);
        assert_eq!(read(&mut clip, &req(Want::Paste), b"tok"), Read::NoCutLines);
        assert_eq!(
            read(&mut clip, &req(Want::As(Kind::Pdf)), b"tok"),
            Read::NoCutLines
        );
    }

    /// A panic while checking the shapes passes them on, so the paste
    /// says what is wrong with them: never the older objects.
    #[test]
    fn a_panic_in_the_shape_check_passes_the_shapes_on() {
        SHAPE_CHECK.with(|c| c.set(Some(|_, _| panic!("a broken shape check"))));
        let mut clip = Mem {
            formats: vec![(offer::SVG[1], SQUARE.to_vec())],
            ..Mem::default()
        };
        let mut r = req(Want::Paste);
        r.has_objects = true;
        let got = read(&mut clip, &r, b"tok");
        SHAPE_CHECK.with(|c| c.set(None));
        let p = data(got);
        assert_eq!(kind_of(&p), Kind::Svg);
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(SQUARE));
    }

    #[test]
    fn the_no_cut_lines_card_says_why_and_what_to_do() {
        assert!(NO_CUT_LINES_CARD.contains("no lines to cut"));
        assert!(NO_CUT_LINES_CARD.contains("Copy the picture itself"));
        assert!(!NO_CUT_LINES_CARD.contains("cannot read"));
        assert!(!NO_CUT_LINES_CARD.contains('\u{2014}'));
    }

    #[test]
    fn read_of_a_picture_takes_its_encoded_bytes_first() {
        let mut clip = Mem {
            formats: vec![(offer::TIFF[0], b"tiff".to_vec())],
            image: Some(b"png".to_vec()),
            ..Mem::default()
        };
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::Picture);
        assert_eq!(p["kind"], "image");
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(b"tiff"));
        clip.formats.clear();
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(b"png"));
    }

    #[test]
    fn svg_as_text_is_read_from_the_text() {
        let mut clip = Mem {
            text: Some(String::from_utf8(SQUARE.to_vec()).unwrap()),
            ..Mem::default()
        };
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::Svg);
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(SQUARE));
    }

    #[test]
    fn read_of_rich_text_sends_the_font_facts() {
        let mut clip = Mem {
            formats: vec![(offer::RTF[0], WORDS_RTF.to_vec())],
            text: Some("Hello".into()),
            ..Mem::default()
        };
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::RichText);
        assert_eq!(p["kind"], "text");
        assert_eq!(p["data"], "Hello");
        assert_eq!(p["font"]["family"], "IBMPlexMonoVar-Bold");
        assert!(p.get("plain").is_none(), "{p}");
    }

    #[test]
    fn unreadable_rich_text_goes_as_plain_text() {
        let mut clip = Mem {
            formats: vec![(offer::RTF[0], b"{\\rtf1 junk}".to_vec())],
            text: Some("Hello".into()),
            ..Mem::default()
        };
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::PlainText);
        assert_eq!(p["plain"], true);
        assert_eq!(p["data"], "Hello");
        assert!(p.get("font").is_none(), "{p}");
    }

    #[test]
    fn rich_text_whose_rtf_cannot_be_read_goes_as_plain_text() {
        /// Text that reads, an RTF buffer that does not.
        struct NoRtf;
        impl SystemClipboard for NoRtf {
            fn found(&mut self) -> Result<Found, String> {
                Ok(Found {
                    formats: vec![offer::RTF[0].to_string()],
                    text: true,
                    ..Found::default()
                })
            }
            fn buffer(&mut self, _: &str) -> Result<Vec<u8>, String> {
                Err("gone".into())
            }
            fn text(&mut self) -> Result<String, String> {
                Ok("Hello".into())
            }
            fn image_png(&mut self) -> Result<Vec<u8>, String> {
                Err("gone".into())
            }
            fn write(
                &mut self,
                _: Vec<(String, Vec<u8>)>,
                _: Option<String>,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        let mut r = req(Want::Paste);
        r.has_objects = true;
        let p = data(read(&mut NoRtf, &r, b"tok"));
        assert_eq!(kind_of(&p), Kind::PlainText);
        assert_eq!(p["plain"], true);
        assert_eq!(p["data"], "Hello");
    }

    #[test]
    fn an_unreadable_svg_gives_way_to_the_text() {
        /// SVG listed but its buffer fails; the text reads.
        struct NoSvg;
        impl SystemClipboard for NoSvg {
            fn found(&mut self) -> Result<Found, String> {
                Ok(Found {
                    formats: vec![offer::SVG[1].to_string()],
                    text: true,
                    ..Found::default()
                })
            }
            fn buffer(&mut self, _: &str) -> Result<Vec<u8>, String> {
                Err("gone".into())
            }
            fn text(&mut self) -> Result<String, String> {
                Ok("Hello".into())
            }
            fn image_png(&mut self) -> Result<Vec<u8>, String> {
                Err("gone".into())
            }
            fn write(
                &mut self,
                _: Vec<(String, Vec<u8>)>,
                _: Option<String>,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        let mut r = req(Want::Paste);
        r.has_objects = true;
        let p = data(read(&mut NoSvg, &r, b"tok"));
        assert_eq!(kind_of(&p), Kind::PlainText);
        assert_eq!(p["data"], "Hello");
        // Paste as... SVG: only that one, so the card.
        assert_eq!(
            read(&mut NoSvg, &req(Want::As(Kind::Svg)), b"tok"),
            Read::Nothing(Unusable::Unknown)
        );
    }

    #[test]
    fn what_cannot_be_pasted_says_why() {
        // An empty clipboard: the object clipboard, else nothing.
        let mut r = req(Want::Paste);
        assert_eq!(
            read(&mut Mem::default(), &r, b"tok"),
            Read::Nothing(Unusable::Nothing)
        );
        r.has_objects = true;
        assert_eq!(read(&mut Mem::default(), &r, b"tok"), Read::Objects);
        let mut odd = Mem {
            formats: vec![("com.example.thing", b"x".to_vec())],
            ..Mem::default()
        };
        assert_eq!(
            read(&mut odd, &req(Want::Paste), b"tok"),
            Read::Nothing(Unusable::Unknown)
        );
        assert_eq!(read(&mut Empty, &r, b"tok"), Read::Objects);
        assert_eq!(read(&mut NoClipboard, &r, b"tok"), Read::Unavailable);
        // A format that is listed but cannot be read.
        let mut broken = Mem {
            formats: vec![(offer::PDF[0], Vec::new())],
            ..Mem::default()
        };
        broken.formats[0].0 = offer::PDF[1];
        struct Gone(Mem);
        impl SystemClipboard for Gone {
            fn found(&mut self) -> Result<Found, String> {
                self.0.found()
            }
            fn buffer(&mut self, _: &str) -> Result<Vec<u8>, String> {
                Err("gone".into())
            }
            fn text(&mut self) -> Result<String, String> {
                Err("gone".into())
            }
            fn image_png(&mut self) -> Result<Vec<u8>, String> {
                Err("gone".into())
            }
            fn write(
                &mut self,
                _: Vec<(String, Vec<u8>)>,
                _: Option<String>,
            ) -> Result<(), String> {
                Ok(())
            }
        }
        // Listed but unreadable: the card, never the older objects.
        let mut r = req(Want::Paste);
        r.has_objects = true;
        assert_eq!(
            read(&mut Gone(broken), &r, b"tok"),
            Read::Nothing(Unusable::Unknown)
        );
    }

    #[test]
    fn a_panic_while_reading_is_unavailable() {
        let mut w = ClipWorker::new(Box::new(PanicsOnce(false)), egui::Context::default());
        w.read(req(Want::Paste));
        let replies = drain(&mut w);
        assert!(
            matches!(replies.as_slice(), [Reply::Read(_, Read::Unavailable)]),
            "{replies:?}"
        );
    }

    /// A clipboard with a file link to each of `paths`, as Finder and
    /// Pixelmator Pro put it, next to `formats`.
    fn links(paths: &[&std::path::Path], formats: Vec<(&'static str, Vec<u8>)>) -> Mem {
        let mut all = vec![
            (offer::FILES[0], b"file:///x".to_vec()),
            (offer::FILES[1], b"<plist/>".to_vec()),
        ];
        all.extend(formats);
        Mem {
            formats: all,
            paths: paths.iter().map(|p| p.display().to_string()).collect(),
            ..Mem::default()
        }
    }

    const DOT_TIFF: &[u8] =
        include_bytes!("../../../flatcraft-import/tests/fixtures/dot_200dpi.tif");

    #[test]
    fn a_file_link_next_to_a_picture_pastes_the_picture() {
        // Pixelmator Pro: a link to the file it wrote, and the picture.
        let dir = tempfile::tempdir().unwrap();
        let tiff = dir.path().join("Gruppe.tiff");
        std::fs::write(&tiff, DOT_TIFF).unwrap();
        let mut clip = links(
            &[&tiff],
            vec![
                (offer::TIFF[0], DOT_TIFF.to_vec()),
                ("com.pixelmatorteam.pixelmator.layers", b"x".to_vec()),
            ],
        );
        clip.image = Some(b"png".to_vec());
        let p = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind_of(&p), Kind::Picture);
        assert_eq!(p["kind"], "image");
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(DOT_TIFF));
        assert_eq!(p["anchor"], "centre");
    }

    #[test]
    fn only_a_link_to_a_file_import_takes_gives_the_file() {
        let dir = tempfile::tempdir().unwrap();
        let svg = dir.path().join("square.svg");
        std::fs::write(&svg, SQUARE).unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "hi").unwrap();
        // Finder: the link, the file's icon and its name.
        let mut clip = links(
            &[&notes, &svg],
            vec![
                (offer::FILE_ICON[0], b"icns".to_vec()),
                (offer::TIFF[0], b"icon".to_vec()),
            ],
        );
        clip.text = Some("notes.txt\rsquare.svg".into());
        assert_eq!(
            read(&mut clip, &req(Want::Paste), b"tok"),
            Read::Files(vec![svg.clone()])
        );
        assert_eq!(
            read(&mut clip, &req(Want::As(Kind::Files)), b"tok"),
            Read::Files(vec![svg.clone()])
        );
        // The look offers the file alone.
        let ctx = egui::Context::default();
        let mut w = ClipWorker::new(Box::new(clip), ctx).with_token(b"t".to_vec());
        w.look();
        drain(&mut w);
        assert_eq!(w.offer(false), Some(vec![Kind::Files]));
    }

    #[test]
    fn a_link_to_nothing_import_takes_gives_the_card() {
        let dir = tempfile::tempdir().unwrap();
        let notes = dir.path().join("notes.txt");
        std::fs::write(&notes, "hi").unwrap();
        let gone = dir.path().join("gone.svg");
        for path in [&notes, &gone] {
            let mut clip = links(&[path], Vec::new());
            assert_eq!(
                read(&mut clip, &req(Want::Paste), b"tok"),
                Read::Nothing(Unusable::FileLink),
                "{}",
                path.display()
            );
        }
        // Gone between the look and the paste: the card too.
        let late = dir.path().join("late.svg");
        std::fs::write(&late, SQUARE).unwrap();
        let mut clip = links(&[&late], Vec::new());
        let found = clip.found().unwrap();
        std::fs::remove_file(&late).unwrap();
        assert_eq!(files_of(&found), Vec::<std::path::PathBuf>::new());
        assert_eq!(
            read(&mut clip, &req(Want::Paste), b"tok"),
            Read::Nothing(Unusable::FileLink)
        );
    }

    #[test]
    fn the_view_centre_stays_on_the_mat() {
        let mat = kurbo::Rect::new(0.0, 0.0, 300.0, 300.0);
        // 2 points per mm, the canvas 200 x 100 points from the origin:
        // it shows 0..100 x 0..50 of the mat.
        let view = CanvasView {
            offset: egui::Vec2::ZERO,
            px_per_mm: 2.0,
        };
        let canvas = egui::Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(200.0, 100.0));
        assert_eq!(view_centre_mm(view, canvas, mat), [50.0, 25.0]);
        // Half of it off the mat: the part on the mat counts.
        let left = CanvasView {
            offset: egui::vec2(100.0, 0.0),
            px_per_mm: 2.0,
        };
        assert_eq!(view_centre_mm(left, canvas, mat), [25.0, 25.0]);
        // A view off the mat: the mat's centre.
        let away = CanvasView {
            offset: egui::vec2(-2000.0, -2000.0),
            px_per_mm: 2.0,
        };
        assert_eq!(view_centre_mm(away, canvas, mat), [150.0, 150.0]);
        // No canvas yet: the mat's centre.
        assert_eq!(
            view_centre_mm(view, egui::Rect::NOTHING, mat),
            [150.0, 150.0]
        );
    }

    #[test]
    fn the_nothing_usable_card_names_what_was_found() {
        for (u, found) in [
            (Unusable::Nothing, "nothing"),
            (Unusable::Unknown, "something FlatCraft cannot read"),
        ] {
            let (title, detail) = nothing_usable_text(u);
            assert_eq!(title, "Nothing FlatCraft can paste");
            assert_eq!(
                detail,
                format!(
                    "The clipboard holds {found}. FlatCraft takes shapes (SVG or PDF), pictures and text. Copy one of those and try again. For a file, use Import or drop it on the mat."
                )
            );
            assert!(!detail.contains('\u{2014}'));
        }
        let (title, detail) = nothing_usable_text(Unusable::FileLink);
        assert_eq!(title, "Nothing FlatCraft can paste");
        assert_eq!(detail, FILE_LINK_CARD);
        assert!(detail.contains("a file link to a file FlatCraft cannot import"));
        assert!(detail.contains("Import"));
        assert!(!detail.contains('\u{2014}'));
    }

    #[test]
    fn paste_as_waits_for_two_kinds() {
        use super::super::clipboard::NOTHING_ANYWHERE;
        assert_eq!(paste_as_blocked(None), Some(CLIPBOARD_UNKNOWN));
        assert_eq!(paste_as_blocked(Some(&[])), Some(NOTHING_ANYWHERE));
        assert_eq!(paste_as_blocked(Some(&[Kind::Svg])), Some(ONE_KIND));
        assert_eq!(paste_as_blocked(Some(&[Kind::Svg, Kind::Pdf])), None);
        let all = [
            Kind::Objects,
            Kind::Svg,
            Kind::Pdf,
            Kind::Picture,
            Kind::RichText,
            Kind::PlainText,
            Kind::Files,
        ];
        assert_eq!(
            all.map(kind_label),
            [
                "Objects from FlatCraft",
                "Shapes (SVG)",
                "Shapes (PDF)",
                "Picture, traced",
                "Text with its font",
                "Plain text",
                "File, imported"
            ]
        );
        for text in all.map(kind_card).into_iter().chain([
            PASTE_AS,
            PASTE_AS_CARD,
            ONE_KIND,
            CLIPBOARD_UNKNOWN,
            CHANGED,
            CHANGED_CARD,
        ]) {
            assert!(!text.contains('\u{2014}'), "{text}");
        }
    }

    #[test]
    fn the_offer_follows_the_last_look() {
        let ctx = egui::Context::default();
        let mut w = ClipWorker::new(Box::new(Empty), ctx).with_token(b"t".to_vec());
        assert_eq!(w.offer(true), None);
        w.look();
        let start = std::time::Instant::now();
        while w.busy() {
            w.poll();
            assert!(start.elapsed() < std::time::Duration::from_secs(10));
            std::thread::yield_now();
        }
        // An empty, readable clipboard: the object clipboard counts.
        assert_eq!(w.offer(true), Some(vec![Kind::Objects]));
        assert_eq!(w.offer(false), Some(vec![]));
    }
}
