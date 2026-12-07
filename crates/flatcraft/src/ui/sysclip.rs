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

use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, mpsc};

use flatcraft_engine::paste::offer::{self, Found, Kind, MARKER, Unusable};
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

impl SystemClipboard for NativeClipboard {
    fn found(&mut self) -> Result<Found, String> {
        use clipboard_rs::{Clipboard as _, ContentFormat};
        let c = self.ctx()?;
        let formats = c.available_formats().map_err(|e| e.to_string())?;
        let marker = formats
            .iter()
            .any(|f| f == MARKER)
            .then(|| c.get_buffer(MARKER).ok())
            .flatten();
        Ok(Found {
            text: c.has(ContentFormat::Text),
            image: c.has(ContentFormat::Image),
            files: c.has(ContentFormat::Files),
            formats,
            marker,
        })
    }

    fn buffer(&mut self, format: &str) -> Result<Vec<u8>, String> {
        use clipboard_rs::Clipboard as _;
        self.ctx()?.get_buffer(format).map_err(|e| e.to_string())
    }

    fn text(&mut self) -> Result<String, String> {
        use clipboard_rs::Clipboard as _;
        self.ctx()?.get_text().map_err(|e| e.to_string())
    }

    fn image_png(&mut self) -> Result<Vec<u8>, String> {
        use clipboard_rs::{Clipboard as _, common::RustImage as _};
        let image = self.ctx()?.get_image().map_err(|e| e.to_string())?;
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
    let tree = usvg::Tree::from_str(svg, &usvg::Options::default()).ok()?;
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
    /// The params of an `object.paste_data` of `kind`.
    Data {
        kind: Kind,
        params: serde_json::Value,
    },
    /// Nothing FlatCraft can paste.
    Nothing(Unusable),
    /// The clipboard cannot be read.
    Unavailable,
}

/// A look at the clipboard: what is there, and whether its plain text is
/// an SVG document (asked only when there is text and no SVG format).
#[derive(Debug, Clone, PartialEq)]
pub struct Look {
    pub found: Found,
    pub svg_text: bool,
}

/// What a Paste reads from the clipboard (on the worker): the kind it
/// asks for ([`Want`]) among those there, in Paste's order, and the
/// `object.paste_data` params for it.
///
/// - The marker with `token` and an object clipboard that holds something
///   (`req.has_objects`), or a readable but empty clipboard with one, give
///   [`Read::Objects`].
/// - Nothing usable gives [`Read::Nothing`] with the reason; a kind asked
///   for that is not there, [`Unusable::Unknown`].
/// - A format that is listed but cannot be read gives way to the next
///   kind there; when none can be read, [`Unusable::Unknown`]. Never the
///   older objects: another app copied last.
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
    // The text read to tell SVG from words, kept for the paste.
    let mut cached: Option<Result<String, String>> = None;
    let kinds = offer::kinds(&found, token, req.has_objects, || {
        let t = clip.text();
        let svg = t.as_ref().is_ok_and(|t| offer::looks_like_svg(t));
        cached = Some(t);
        svg
    });
    // The kinds to try, in order: for Paste every kind there, for Paste
    // as... the one asked for.
    let tries: Vec<Kind> = match req.want {
        Want::Paste => kinds.clone(),
        Want::As(k) => kinds.iter().copied().filter(|x| *x == k).collect(),
    };
    match tries.first() {
        None if kinds.is_empty() => return Read::Nothing(offer::unusable(&found)),
        None => return Read::Nothing(Unusable::Unknown),
        Some(Kind::Objects) => return Read::Objects,
        Some(_) => {}
    }
    // Another app copied last: a format that is listed but cannot be read
    // gives way to the next one, and never to FlatCraft's older objects.
    let got = tries
        .into_iter()
        .find_map(|kind| read_kind(clip, &found, &mut cached, kind).ok());
    let Some((kind, name, data, font)) = got else {
        return Read::Nothing(Unusable::Unknown);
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
    Read::Data { kind, params }
}

/// What [`read`] sends for `kind`: the kind it goes as, the
/// `object.paste_data` kind, the data and the font facts. An error when its
/// format cannot be read.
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
        Kind::Objects => Err("not from another app".into()),
        Kind::Svg => match offer::first_name(found, offer::SVG) {
            Some(name) => clip.buffer(name),
            None => text_of(cached, clip).map(String::into_bytes),
        }
        .map(|b| (kind, "svg", data_of(&b), None)),
        Kind::Pdf => buffer_of(clip, found, offer::PDF).map(|b| (kind, "pdf", data_of(&b), None)),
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
    let found = match u {
        Unusable::FileLink => "a file link",
        Unusable::Nothing => "nothing",
        Unusable::Unknown => "something FlatCraft cannot read",
    };
    (
        NOTHING_USABLE,
        format!(
            "The clipboard holds {found}. FlatCraft takes shapes (SVG or PDF), pictures and text. Copy one of those and try again. For a file, use Import or drop it on the mat."
        ),
    )
}

/// The title of the "Paste as..." submenu.
pub const PASTE_AS: &str = "Paste as...";

/// What "Paste as..." does, for its hover card.
pub const PASTE_AS_CARD: &str = "Pick how to paste what is on the clipboard when it holds more than one kind of thing. Shapes from Inkscape can come as SVG or as PDF, words as text with their font or as plain text.";

/// Why "Paste as..." is dimmed with one kind on the clipboard.
pub const ONE_KIND: &str = "The clipboard holds one kind of thing, so Paste does it already.";

/// The row of `k` in "Paste as...".
pub fn kind_label(k: Kind) -> &'static str {
    match k {
        Kind::Objects => "Objects from FlatCraft",
        Kind::Svg => "Shapes (SVG)",
        Kind::Pdf => "Shapes (PDF)",
        Kind::Picture => "Picture, traced",
        Kind::RichText => "Text with its font",
        Kind::PlainText => "Plain text",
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
    }
}

/// Why "Paste as..." is dimmed with the kinds of the last look (`offer`):
/// there is nothing to pick with fewer than two. `None` when it can run.
pub fn paste_as_blocked(offer: Option<&[Kind]>) -> Option<&'static str> {
    match offer.map_or(0, <[Kind]>::len) {
        0 => Some(super::clipboard::NOTHING_ANYWHERE),
        1 => Some(ONE_KIND),
        _ => None,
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
            .map(|l| offer::kinds(&l.found, &self.token, has_objects, || l.svg_text))
    }
}

/// The worker's loop: one job after another until the window goes.
fn work(
    mut clip: Box<dyn SystemClipboard>,
    jobs: &mpsc::Receiver<Job>,
    replies: &mpsc::Sender<Vec<Reply>>,
    ctx: &egui::Context,
    made: &AtomicUsize,
) {
    // The last look sent: a look that found the same asks for no frame.
    let mut last: Option<Result<Look, String>> = None;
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
                last = Some(looked.clone());
                (vec![Reply::Written(written), Reply::Looked(looked)], true)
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
                let got = guarded("reading the clipboard", || {
                    read(clip.as_mut(), &req, &token)
                })
                .unwrap_or(Read::Unavailable);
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

/// A look at the clipboard.
fn look(clip: &mut dyn SystemClipboard) -> Result<Look, String> {
    let found = clip.found()?;
    let svg_text = found.text
        && offer::first_name(&found, offer::SVG).is_none()
        && clip.text().is_ok_and(|t| offer::looks_like_svg(&t));
    Ok(Look { found, svg_text })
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
    }

    impl SystemClipboard for Mem {
        fn found(&mut self) -> Result<Found, String> {
            Ok(Found {
                formats: self.formats.iter().map(|(n, _)| (*n).to_string()).collect(),
                text: self.text.is_some(),
                image: self.image.is_some(),
                files: false,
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

    fn data(read: Read) -> (Kind, serde_json::Value) {
        match read {
            Read::Data { kind, params } => (kind, params),
            other => panic!("not data: {other:?}"),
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
        let (kind, p) = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind, Kind::Svg);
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
        let (_, p) = data(read(&mut clip, &r, b"tok"));
        assert_eq!(p["at_mm"], serde_json::json!([10.0, 20.0]));
        assert_eq!(p["anchor"], "centre");
        assert_eq!(p["group_id"], 3);
        // Paste in place keeps the page's place, also in a group.
        r.in_place = true;
        let (_, p) = data(read(&mut clip, &r, b"tok"));
        assert!(p.get("at_mm").is_none(), "{p}");
        assert_eq!(p["group_id"], 3);
        // One kind asked for: that one, when it is there.
        let mut r = req(Want::As(Kind::Pdf));
        r.top_left = true;
        r.group_id = Some(7);
        let (kind, p) = data(read(&mut clip, &r, b"tok"));
        assert_eq!(kind, Kind::Pdf);
        assert_eq!(p["kind"], "pdf");
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(b"%PDF-1.4"));
        assert_eq!(p["anchor"], "top_left");
        assert_eq!(p["group_id"], 7);
        let (kind, p) = data(read(&mut clip, &req(Want::As(Kind::PlainText)), b"tok"));
        assert_eq!(kind, Kind::PlainText);
        assert_eq!(p["kind"], "text");
        assert_eq!(p["data"], "words");
        assert_eq!(p["plain"], true);
        // Text carries no place: it lands in the view.
        assert_eq!(p["at_mm"], serde_json::json!([10.0, 20.0]));
        assert_eq!(p["anchor"], "centre");
        assert_eq!(
            read(&mut clip, &req(Want::As(Kind::Picture)), b"tok"),
            Read::Nothing(Unusable::Unknown)
        );
    }

    #[test]
    fn read_of_a_picture_takes_its_encoded_bytes_first() {
        let mut clip = Mem {
            formats: vec![(offer::TIFF[0], b"tiff".to_vec())],
            image: Some(b"png".to_vec()),
            ..Mem::default()
        };
        let (kind, p) = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind, Kind::Picture);
        assert_eq!(p["kind"], "image");
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(b"tiff"));
        clip.formats.clear();
        let (_, p) = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(b"png"));
    }

    #[test]
    fn svg_as_text_is_read_from_the_text() {
        let mut clip = Mem {
            text: Some(String::from_utf8(SQUARE.to_vec()).unwrap()),
            ..Mem::default()
        };
        let (kind, p) = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind, Kind::Svg);
        assert_eq!(p["data"], flatcraft_engine::paste::data_param(SQUARE));
    }

    #[test]
    fn read_of_rich_text_sends_the_font_facts() {
        let mut clip = Mem {
            formats: vec![(offer::RTF[0], WORDS_RTF.to_vec())],
            text: Some("Hello".into()),
            ..Mem::default()
        };
        let (kind, p) = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind, Kind::RichText);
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
        let (kind, p) = data(read(&mut clip, &req(Want::Paste), b"tok"));
        assert_eq!(kind, Kind::PlainText);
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
        let (kind, p) = data(read(&mut NoRtf, &r, b"tok"));
        assert_eq!(kind, Kind::PlainText);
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
        let (kind, p) = data(read(&mut NoSvg, &r, b"tok"));
        assert_eq!(kind, Kind::PlainText);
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
            (Unusable::FileLink, "a file link"),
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
    }

    #[test]
    fn paste_as_waits_for_two_kinds() {
        use super::super::clipboard::NOTHING_ANYWHERE;
        assert_eq!(paste_as_blocked(None), Some(NOTHING_ANYWHERE));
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
        ];
        assert_eq!(
            all.map(kind_label),
            [
                "Objects from FlatCraft",
                "Shapes (SVG)",
                "Shapes (PDF)",
                "Picture, traced",
                "Text with its font",
                "Plain text"
            ]
        );
        for text in all
            .map(kind_card)
            .into_iter()
            .chain([PASTE_AS, PASTE_AS_CARD, ONE_KIND])
        {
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
