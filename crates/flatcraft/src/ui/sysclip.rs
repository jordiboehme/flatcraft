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
    Read(PasteRequest),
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

    /// Reads the clipboard for a Paste.
    pub fn read(&mut self, req: PasteRequest) {
        self.send(Job::Read(req));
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
            // Task 9 reads; until then Paste stays with the objects.
            Job::Read(req) => (vec![Reply::Read(req, Read::Unavailable)], true),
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
