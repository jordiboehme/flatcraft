//! Home: the Start page. Start a new project, open a recent one, or try
//! a sample.

use egui::accesskit::Role;
use egui::{Color32, Rect, RichText, Sense, Ui, Vec2, WidgetInfo};

use super::icons::{self, Icon};
use super::theme::Tokens;
use std::path::{Path, PathBuf};

use super::{Action, FlatCraftApp, groups, lock, metrics, project_name};

/// The widest the page gets; wider windows centre it.
pub const MAX_WIDTH: f32 = 1080.0;
/// Room left and right of the page.
pub const SIDE: f32 = metrics::SPACE_24;
/// Room between cards.
pub const GAP: f32 = metrics::SPACE_12;
/// The height of a New card.
pub const NEW_CARD_HEIGHT: f32 = 76.0;
/// A New card is never narrower than this while there are 4 columns.
const NEW_CARD_MIN: f32 = 230.0;

/// The page title and the line under it.
pub const TITLE: &str = "Start";
pub const SUBTITLE: &str = "Create a project, open a recent one, or try a sample.";

/// What a New card starts.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Start {
    /// An empty project on the default mat and plotter, in Prepare.
    Empty,
    /// Pick an SVG, a PDF or an image, then import it into a new project.
    Import,
    /// Pick a project file and open it.
    Open,
    /// A new project with a Quick check test pattern across the whole
    /// cutting width, at once.
    TestPatterns,
}

/// One card of the New row.
pub struct NewCard {
    pub start: Start,
    pub icon: Icon,
    /// The title, also the accessible name.
    pub title: &'static str,
    /// The line under the title.
    pub line: fn() -> String,
    /// The hover card.
    pub hint: &'static str,
}

fn open_line() -> String {
    let key = if cfg!(target_os = "macos") {
        "Cmd+O"
    } else {
        "Ctrl+O"
    };
    format!("A .flatcraft project ({key})")
}

/// The New row, in order.
pub const NEW_CARDS: [NewCard; 4] = [
    NewCard {
        start: Start::Empty,
        icon: Icon::NewFile,
        title: "New project",
        line: || "Your mat and plotter \u{b7} opens in Prepare".into(),
        hint: "Starts an empty project on your default mat, plotter and material, and opens Prepare.",
    },
    NewCard {
        start: Start::Import,
        icon: Icon::Import,
        title: "Import design...",
        line: || "SVG, PDF or a picture into a new project".into(),
        hint: "Pick a design file. It lands in a new project, ready to place. SVG and PDF shapes are cut as drawn; a picture (PNG, JPEG, WebP or GIF) is traced into cut lines first.",
    },
    NewCard {
        start: Start::Open,
        icon: Icon::FolderOpen,
        title: "Open...",
        line: open_line,
        hint: "Opens a FlatCraft project file you saved before. It opens in its own tab.",
    },
    NewCard {
        start: Start::TestPatterns,
        icon: Icon::TestPatterns,
        title: "Test patterns",
        line: || "Check force, blade and size".into(),
        hint: "A new project with numbered tests to cut before the real thing. It starts as a quick check across your material: switch tests on or off and drag its sides to fit any piece, even a scrap. The Cut panel says how to read each test. Trust, but verify.",
    },
];

/// How many cards of at least `min` points fit in a row `width` wide,
/// from `choices` (the first that fits, else the last).
pub fn columns(width: f32, min: f32, choices: &[usize]) -> usize {
    choices
        .iter()
        .copied()
        .find(|&n| n as f32 * min + (n as f32 - 1.0) * GAP <= width)
        .or_else(|| choices.last().copied())
        .unwrap_or(1)
        .max(1)
}

/// The Start page.
pub fn show(ui: &mut Ui, app: &mut FlatCraftApp, actions: &mut Vec<Action>) {
    let t = app.tokens;
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-home")
        .auto_shrink(false)
        .show(ui, |ui| {
            let avail = ui.available_width();
            let width = (avail - 2.0 * SIDE).clamp(200.0, MAX_WIDTH);
            let left = ((avail - width) / 2.0).max(0.0);
            ui.horizontal_top(|ui| {
                ui.add_space(left);
                ui.vertical(|ui| {
                    ui.set_width(width);
                    ui.add_space(metrics::SPACE_24);
                    page(ui, app, &t, width, actions);
                    ui.add_space(metrics::SPACE_24);
                });
            });
        });
}

fn page(ui: &mut Ui, app: &mut FlatCraftApp, t: &Tokens, width: f32, actions: &mut Vec<Action>) {
    let focused = ui.ctx().input(|i| {
        i.raw
            .events
            .iter()
            .any(|e| matches!(e, egui::Event::WindowFocused(true)))
    });
    if focused {
        // A file may have moved while FlatCraft was in the background.
        app.ui.home.versions.clear();
    }
    app.ui.home.collect(ui.ctx());
    ui.label(RichText::new(TITLE).font(metrics::display()).color(t.text));
    ui.add_space(metrics::SPACE_2);
    ui.label(
        RichText::new(SUBTITLE)
            .size(metrics::TEXT_HEADING)
            .color(t.text_dim),
    );
    ui.add_space(metrics::SPACE_24);

    heading(ui, t, "New");
    let cols = columns(width, NEW_CARD_MIN, &[4, 2, 1]);
    card_grid(
        ui,
        width,
        cols,
        NEW_CARD_HEIGHT,
        NEW_CARDS.len(),
        |ui, i, size| {
            let card = &NEW_CARDS[i];
            let resp = new_card(ui, t, card, size);
            groups::card(&resp, card.title, card.hint, None, false);
            if resp.clicked() {
                actions.push(Action::StartWith(card.start));
            }
        },
    );
    ui.add_space(metrics::SPACE_24);

    super::recipes::section(ui, app, t, actions);

    let mut missing = Vec::new();
    if !app.ui.home.recovered.is_empty() {
        let resp = heading(ui, t, RECOVERED);
        groups::card(&resp, RECOVERED, RECOVERED_CARD, None, false);
        recovered(ui, app, t, &mut missing, actions);
        ui.add_space(metrics::SPACE_24);
    }

    heading(ui, t, "Recent");
    recent(ui, app, t, &mut missing, actions);
    ui.add_space(metrics::SPACE_24);

    heading(ui, t, "Samples");
    samples(ui, app, t, width, &mut missing, actions);
    start_worker(app, ui.ctx(), missing);
}

/// A section heading: small, dim capitals.
pub(super) fn heading(ui: &mut Ui, t: &Tokens, text: &str) -> egui::Response {
    let resp = ui.label(
        RichText::new(text.to_uppercase())
            .font(metrics::caption())
            .color(t.text_dim),
    );
    ui.add_space(metrics::SPACE_8);
    resp
}

/// Lays out `n` cards in rows of `cols`, each `height` tall, filling
/// `width`.
pub fn card_grid(
    ui: &mut Ui,
    width: f32,
    cols: usize,
    height: f32,
    n: usize,
    mut card: impl FnMut(&mut Ui, usize, Vec2),
) {
    let w = ((width - (cols as f32 - 1.0) * GAP) / cols as f32).floor();
    for row in 0..n.div_ceil(cols) {
        if row > 0 {
            ui.add_space(GAP);
        }
        ui.horizontal(|ui| {
            ui.spacing_mut().item_spacing.x = GAP;
            for i in row * cols..((row + 1) * cols).min(n) {
                card(ui, i, Vec2::new(w, height));
            }
        });
    }
}

/// The frame of a card: the panel colour, a thin border, 2 pt corners. A
/// hovered or focused card gets the surface colour and an accent border.
pub fn card_frame(ui: &Ui, t: &Tokens, rect: Rect, resp: &egui::Response) {
    let hot = resp.hovered() || resp.has_focus();
    let r = t.ribbon_radius;
    let fill = if hot { t.surface } else { t.panel };
    let stroke = if hot { t.accent_prepare } else { t.border };
    ui.painter().rect(
        rect,
        r,
        fill,
        egui::Stroke::new(1.0, stroke),
        egui::StrokeKind::Inside,
    );
}

/// One New card: the icon in a tile, the title and one line.
fn new_card(ui: &mut Ui, t: &Tokens, card: &NewCard, size: Vec2) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, card.title));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    card_frame(ui, t, rect, &resp);
    const TILE: f32 = 40.0;
    const ICON: f32 = 24.0;
    let tile = Rect::from_min_size(
        egui::pos2(rect.left() + 14.0, rect.center().y - TILE / 2.0),
        Vec2::splat(TILE),
    );
    ui.painter()
        .rect_filled(tile, t.ribbon_radius, t.accent_prepare.gamma_multiply(0.12));
    let tex = icons::texture(ui.ctx(), card.icon, ICON);
    ui.painter().image(
        tex.id(),
        Rect::from_center_size(tile.center(), Vec2::splat(ICON)),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    let x = tile.right() + 12.0;
    let text_w = (rect.right() - 12.0 - x).max(40.0);
    let painter = ui.painter();
    let title = painter.layout(card.title.to_string(), metrics::heading(), t.text, text_w);
    let line = painter.layout((card.line)(), metrics::secondary(), t.text_dim, text_w);
    let total = title.size().y + 2.0 + line.size().y;
    let top = rect.center().y - total / 2.0;
    painter.galley(egui::pos2(x, top), title.clone(), t.text);
    painter.galley(egui::pos2(x, top + title.size().y + 2.0), line, t.text_dim);
    resp
}

// ---------------------------------------------------------------- recent

/// How many recent projects show before "Show all".
pub const SHOWN_RECENT: usize = 8;
/// The height of a recent row.
pub const ROW_HEIGHT: f32 = 60.0;
/// The side of the picture box in a recent row.
pub(super) const THUMB_BOX: f32 = 44.0;

/// Draws the picture of a project file (a PNG), on a worker thread.
pub type Thumbnailer = std::sync::Arc<
    dyn Fn(&flatcraft_device::ProfileStore, &Path, [u8; 3]) -> Result<Vec<u8>, String>
        + Send
        + Sync,
>;

/// The default [`Thumbnailer`]: the picture the project file carries
/// (`thumbnail.png`, written by every save). A project file without one,
/// or with one that does not decode, is loaded, rebuilt and drawn by the
/// preview renderer the agents use (canvas view), as the save would have
/// drawn it. `mat_light` is the Settings default mat colour of the light
/// theme, for a mat without a colour of its own.
pub fn render_project(
    profiles: &flatcraft_device::ProfileStore,
    path: &Path,
    mat_light: [u8; 3],
) -> Result<Vec<u8>, String> {
    if let Some(png) = flatcraft_engine::thumbnails::embedded(path) {
        return Ok(png);
    }
    let doc = flatcraft_engine::commands::project::load_rebuilt(profiles, path)
        .map_err(|e| e.to_string())?;
    draw_document(profiles, &doc, mat_light)
}

/// A sample's picture: the one in its project file, or drawn like a
/// project file without one.
fn render_sample(
    profiles: &flatcraft_device::ProfileStore,
    bytes: &[u8],
    mat_light: [u8; 3],
) -> Result<Vec<u8>, String> {
    if let Some(png) = flatcraft_engine::thumbnails::embedded_in(bytes) {
        return Ok(png);
    }
    let doc =
        flatcraft_engine::commands::project::load_rebuilt_bytes(profiles, bytes, "the sample")
            .map_err(|e| e.to_string())?;
    draw_document(profiles, &doc, mat_light)
}

fn draw_document(
    profiles: &flatcraft_device::ProfileStore,
    doc: &flatcraft_core::document::Document,
    mat_light: [u8; 3],
) -> Result<Vec<u8>, String> {
    flatcraft_engine::commands::project::thumbnail_png(profiles, doc, mat_light)
        .ok_or_else(|| "the picture cannot be drawn".to_string())
}

/// A picture on the page.
#[derive(Clone)]
pub enum Thumb {
    /// A worker draws it.
    Pending,
    Ready(egui::TextureHandle),
    /// It could not be drawn (a broken file): the row shows a plain tile.
    Failed,
}

impl std::fmt::Debug for Thumb {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(match self {
            Thumb::Pending => "Pending",
            Thumb::Ready(_) => "Ready",
            Thumb::Failed => "Failed",
        })
    }
}

/// A picture a worker finished: id, version and the PNG or the reason.
/// `None` as the result: the file changed while it was drawn, so the
/// picture shows an old version and was dropped.
type Done = (String, String, Option<Result<Vec<u8>, String>>);

/// What Home keeps between frames.
#[derive(Debug, Default)]
pub struct HomeState {
    /// "Show all" is open.
    pub show_all: bool,
    /// Pictures by id, with the version they show.
    pub thumbs: std::collections::HashMap<String, (String, Thumb)>,
    /// The worker that draws pictures, if one runs.
    pub job: Option<std::sync::mpsc::Receiver<Done>>,
    /// How many pictures the worker still draws.
    pub drawing: usize,
    /// The project and workspace last noted for the recent list.
    pub last_seen: Option<(PathBuf, super::Workspace)>,
    /// Each recent file's version (`None`: missing), read once per visit
    /// of Home: cleared when another workspace shows, when the window
    /// gets focus and when FlatCraft saves, opens or removes a project.
    pub versions: std::collections::HashMap<PathBuf, Option<String>>,
    /// How often Home looked at a recent file on disk (tests).
    pub file_checks: usize,
    /// Each recent file's description, with the version it was read from:
    /// read again only when the file changed.
    pub descriptions: std::collections::HashMap<PathBuf, (String, String)>,
    /// The copies a crash left behind, newest first: read at start, after
    /// an Open or a Discard of one, and when the window gets the focus
    /// ([`refresh_recovered`]).
    pub recovered: Vec<flatcraft_engine::recovery::Recovered>,
    /// The recovered copy "Throw away the recovered '<name>'?" asks
    /// about.
    pub discard: Option<flatcraft_engine::recovery::Recovered>,
}

impl HomeState {
    /// Drops the picture of `id`, so the next frame reads the cache, and
    /// the file versions, so the next frame reads them again.
    pub fn forget_texture(&mut self, id: &str) {
        self.thumbs.remove(id);
        self.versions.clear();
    }

    /// The version of a recent file, from this visit's cache.
    fn version(&mut self, path: &Path) -> Option<String> {
        if let Some(v) = self.versions.get(path) {
            return v.clone();
        }
        self.file_checks += 1;
        let v = flatcraft_engine::thumbnails::project_version(path);
        self.versions.insert(path.to_path_buf(), v.clone());
        v
    }

    /// The description of a recent file at `version`, read from the file
    /// once per version. A file that cannot be read has none.
    fn description(&mut self, path: &Path, version: &str) -> String {
        if let Some((v, d)) = self.descriptions.get(path)
            && v == version
        {
            return d.clone();
        }
        let d = flatcraft_core::project::read_description(path).unwrap_or_default();
        self.descriptions
            .insert(path.to_path_buf(), (version.to_string(), d.clone()));
        d
    }

    /// The worker still draws pictures.
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }

    /// Takes the pictures the worker finished. Home calls it while it
    /// shows, the window on every other frame, so the worker never stays
    /// busy behind another workspace.
    pub fn collect(&mut self, ctx: &egui::Context) {
        let Some(rx) = &self.job else {
            return;
        };
        let mut finished = false;
        loop {
            match rx.try_recv() {
                Ok((id, _, None)) => {
                    // Drawn from an old version: look again next frame.
                    self.drawing = self.drawing.saturating_sub(1);
                    self.thumbs.remove(&id);
                    self.versions.clear();
                }
                Ok((id, version, Some(result))) => {
                    self.drawing = self.drawing.saturating_sub(1);
                    let thumb = match result.as_deref().map(|png| texture(ctx, &id, png)) {
                        Ok(Some(tex)) => Thumb::Ready(tex),
                        _ => Thumb::Failed,
                    };
                    self.thumbs.insert(id, (version, thumb));
                }
                Err(std::sync::mpsc::TryRecvError::Empty) => break,
                Err(std::sync::mpsc::TryRecvError::Disconnected) => {
                    finished = true;
                    break;
                }
            }
        }
        if finished {
            self.job = None;
            self.drawing = 0;
            // Anything still pending was never sent: try again later.
            self.thumbs.retain(|_, (_, t)| !matches!(t, Thumb::Pending));
        }
    }
}

/// A PNG as a texture, `None` when it does not decode. The pictures are
/// larger than they show, so they are drawn from mipmaps and stay smooth.
fn texture(ctx: &egui::Context, id: &str, png: &[u8]) -> Option<egui::TextureHandle> {
    let p = tiny_skia::Pixmap::decode_png(png).ok()?;
    let image = egui::ColorImage::from_rgba_premultiplied(
        [p.width() as usize, p.height() as usize],
        p.data(),
    );
    Some(ctx.load_texture(
        format!("flatcraft-thumb-{id}"),
        image,
        egui::TextureOptions {
            mipmap_mode: Some(egui::TextureFilter::Linear),
            ..egui::TextureOptions::LINEAR
        },
    ))
}

/// What a picture is drawn from.
#[derive(Debug, Clone)]
enum Source {
    /// A project file, with [`FlatCraftApp::thumbnailer`].
    File(PathBuf),
    /// A sample's project file.
    Sample(&'static [u8]),
}

/// A picture to draw: id, version and what it is drawn from.
type Wanted = (String, String, Source);

/// The picture `id` at `version`: from memory, or queued for the worker
/// (`missing`).
fn thumb_for(
    app: &mut FlatCraftApp,
    id: String,
    version: &str,
    source: Source,
    missing: &mut Vec<Wanted>,
) -> Thumb {
    if let Some((v, t)) = app.ui.home.thumbs.get(&id)
        && v == version
    {
        return t.clone();
    }
    if app.ui.home.busy() {
        return Thumb::Pending;
    }
    missing.push((id.clone(), version.to_string(), source));
    let thumb = Thumb::Pending;
    app.ui
        .home
        .thumbs
        .insert(id, (version.to_string(), thumb.clone()));
    thumb
}

/// Starts a worker that reads (or draws) the pictures in `missing`.
fn start_worker(app: &mut FlatCraftApp, ctx: &egui::Context, missing: Vec<Wanted>) {
    if missing.is_empty() {
        return;
    }
    let (profiles, mat_light) = {
        let s = lock(&app.session);
        (s.profiles.clone(), s.prefs.mat_color_light)
    };
    let draw = app.thumbnailer.clone();
    let paint = move |_id: &str, version: &str, source: &Source| {
        let result = match source {
            Source::File(path) => draw(&profiles, path, mat_light),
            Source::Sample(bytes) => render_sample(&profiles, bytes, mat_light),
        };
        // A file that changed while it was read (a save) may show an old
        // version: dropped, and the next frame reads it again.
        if let Source::File(path) = source {
            let now = flatcraft_engine::thumbnails::project_version(path);
            if now.as_deref() != Some(version) {
                return None;
            }
        }
        Some(result)
    };
    if app.inline_pictures {
        // Tests: drawn in this frame, so no worker wakes the window later.
        for (id, version, source) in missing {
            let Some(result) = paint(&id, &version, &source) else {
                app.ui.home.thumbs.remove(&id);
                app.ui.home.versions.clear();
                continue;
            };
            let thumb = match result.as_deref().map(|png| texture(ctx, &id, png)) {
                Ok(Some(tex)) => Thumb::Ready(tex),
                _ => Thumb::Failed,
            };
            app.ui.home.thumbs.insert(id, (version, thumb));
        }
        return;
    }
    let (tx, rx) = std::sync::mpsc::channel();
    let repaint = ctx.clone();
    app.ui.home.drawing = missing.len();
    app.ui.home.job = Some(rx);
    std::thread::spawn(move || {
        for (id, version, source) in missing {
            let result = paint(&id, &version, &source);
            if tx.send((id, version, result)).is_err() {
                return;
            }
            repaint.request_repaint();
        }
        drop(tx);
        repaint.request_repaint();
    });
}

/// "2 hours ago", "just now", "yesterday": the time between `then` and `now` (seconds since 1970)
/// in plain words. Empty when `then` is unknown (0).
pub fn ago(now: u64, then: u64) -> String {
    if then == 0 {
        return String::new();
    }
    let s = now.saturating_sub(then);
    let n = |v: u64, one: &str, many: &str| {
        if v == 1 {
            format!("1 {one} ago")
        } else {
            format!("{v} {many} ago")
        }
    };
    match s {
        0..60 => "just now".into(),
        60..3600 => n(s / 60, "minute", "minutes"),
        3600..86_400 => n(s / 3600, "hour", "hours"),
        86_400..172_800 => "yesterday".into(),
        172_800..1_209_600 => n(s / 86_400, "day", "days"),
        1_209_600..5_184_000 => n(s / 604_800, "week", "weeks"),
        5_184_000..31_536_000 => n(s / 2_592_000, "month", "months"),
        _ => "over a year ago".into(),
    }
}

/// `ago` with the first letter upper case, for places where the text stands
/// alone ("Just now", "Yesterday").
pub fn ago_title(now: u64, then: u64) -> String {
    let when = ago(now, then);
    let mut chars = when.chars();
    match chars.next() {
        Some(first) => format!("{}{}", first.to_uppercase(), chars.as_str()),
        None => String::new(),
    }
}

/// The folder of `path`, with the home folder shown as "~".
pub fn short_folder(path: &Path, home: Option<&Path>) -> String {
    let dir = path.parent().unwrap_or(path);
    if let Some(home) = home
        && let Ok(rest) = dir.strip_prefix(home)
    {
        return if rest.as_os_str().is_empty() {
            "~".into()
        } else {
            format!("~/{}", rest.display())
        };
    }
    dir.display().to_string()
}

/// One recent project, as a row shows it.
struct Row {
    path: PathBuf,
    /// The file's version; `None` when it is missing.
    version: Option<String>,
    /// The open tab that shows it.
    open: Option<u64>,
    opened: u64,
    workspace: Option<super::Workspace>,
    /// The project's one-line description (empty when none).
    description: String,
}

/// The recent projects, newest first.
fn recent(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    t: &Tokens,
    missing: &mut Vec<Wanted>,
    actions: &mut Vec<Action>,
) {
    let rows: Vec<Row> = {
        let s = lock(&app.session);
        let open: Vec<(PathBuf, u64)> = s
            .docs
            .iter()
            .filter_map(|d| {
                let p = d.path.as_deref()?;
                Some((
                    std::path::absolute(p).unwrap_or_else(|_| p.to_path_buf()),
                    d.id(),
                ))
            })
            .collect();
        s.prefs
            .recent_projects
            .iter()
            .map(|path| {
                let abs = std::path::absolute(path).unwrap_or_else(|_| path.clone());
                let detail = s.prefs.recent_detail(path);
                Row {
                    version: None,
                    open: open.iter().find(|(p, _)| *p == abs).map(|(_, id)| *id),
                    opened: detail.map_or(0, |d| d.opened_unix_s),
                    workspace: detail.and_then(|d| match d.workspace.as_str() {
                        "Prepare" => Some(super::Workspace::Layout),
                        "Cut" => Some(super::Workspace::Prepare),
                        _ => None,
                    }),
                    path: path.clone(),
                    description: String::new(),
                }
            })
            .collect()
    };
    if rows.is_empty() {
        ui.label(
            RichText::new("No recent projects yet. Save one and it shows up here.")
                .color(t.text_dim),
        );
        return;
    }
    let total = rows.len();
    let shown = if app.ui.home.show_all {
        total
    } else {
        total.min(SHOWN_RECENT)
    };
    let now = (app.wall_clock)()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let home_dir = std::env::home_dir();
    let width = ui.available_width();
    egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(t.ribbon_radius)
        .show(ui, |ui| {
            ui.set_width(width - 2.0);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, mut row) in rows.into_iter().take(shown).enumerate() {
                if i > 0 {
                    let y = ui.cursor().top();
                    let x = ui.max_rect().x_range();
                    ui.painter().hline(x, y, egui::Stroke::new(1.0, t.border));
                }
                row.version = app.ui.home.version(&row.path);
                if let Some(v) = &row.version {
                    row.description = app.ui.home.description(&row.path, v);
                }
                let thumb = row.version.clone().map(|v| {
                    let id = flatcraft_engine::thumbnails::project_id(&row.path);
                    let source = Source::File(row.path.clone());
                    thumb_for(app, id, &v, source, missing)
                });
                recent_row(ui, t, &row, thumb, now, home_dir.as_deref(), actions);
            }
        });
    if total > SHOWN_RECENT {
        ui.add_space(metrics::SPACE_8);
        let (label, hint) = if app.ui.home.show_all {
            (
                "Show fewer".to_string(),
                format!("Shows only the {SHOWN_RECENT} newest projects again."),
            )
        } else {
            (
                format!("Show all ({total})"),
                format!("Lists the {} older projects too.", total - SHOWN_RECENT),
            )
        };
        let resp =
            ui.add(egui::Button::new(RichText::new(&label).color(t.prepare_ink)).frame(false));
        groups::card(&resp, &label, &hint, None, false);
        if resp.clicked() {
            app.ui.home.show_all = !app.ui.home.show_all;
        }
    }
}

/// One recent row: the picture, the name and folder, and when it was last
/// opened and in which workspace, or "Open now". A missing file offers
/// Locate and Remove from list instead. Right-click offers Remove from
/// list.
fn recent_row(
    ui: &mut Ui,
    t: &Tokens,
    row: &Row,
    thumb: Option<Thumb>,
    now: u64,
    home_dir: Option<&Path>,
    actions: &mut Vec<Action>,
) {
    let name = project_name(&row.path);
    let gone = row.version.is_none();
    // A missing row also senses clicks, for its right-click menu; a left
    // click on it does nothing.
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::click());
    if gone {
        let label = format!("{name}: file moved or deleted");
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    } else {
        // Not the bare name: an open project's tab has that one.
        let label = if row.open.is_some() {
            format!("Go to {name}")
        } else {
            format!("Open {name}")
        };
        resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, &label));
    }
    let hot = !gone && (resp.hovered() || resp.has_focus());
    let painter = ui.painter().clone();
    if hot {
        painter.rect_filled(rect.shrink(1.0), t.ribbon_radius, t.surface);
    }
    // The picture, fitted in its box on a tile.
    let tile = Rect::from_min_size(
        egui::pos2(rect.left() + 10.0, rect.center().y - THUMB_BOX / 2.0),
        Vec2::splat(THUMB_BOX),
    );
    picture(ui, &painter, t, tile, thumb, gone);
    let x = tile.right() + 12.0;
    let right_room = if gone { 250.0 } else { 150.0 };
    let text_w = (rect.right() - right_room - x).max(60.0);
    let name_g = painter.layout_job(trunc(
        &name,
        metrics::heading(),
        if gone { t.text_dim } else { t.text },
        text_w,
    ));
    let (second, second_colour) = if gone {
        ("File moved or deleted".to_string(), t.warn_text)
    } else {
        (short_folder(&row.path, home_dir), t.text_dim)
    };
    let second_g = painter.layout_job(trunc(&second, metrics::secondary(), second_colour, text_w));
    // The description, when there is one, sits between the name and the
    // folder.
    let desc_g = (!gone && !row.description.is_empty()).then(|| {
        painter.layout_job(trunc(
            &row.description,
            metrics::secondary(),
            t.text,
            text_w,
        ))
    });
    let desc_h = desc_g.as_ref().map_or(0.0, |g| g.size().y + 1.0);
    let top = rect.center().y - (name_g.size().y + 2.0 + desc_h + second_g.size().y) / 2.0;
    painter.galley(egui::pos2(x, top), name_g.clone(), t.text);
    let mut y = top + name_g.size().y + 2.0;
    if let Some(g) = desc_g {
        painter.galley(egui::pos2(x, y), g, t.text);
        y += desc_h;
    }
    painter.galley(egui::pos2(x, y), second_g, second_colour);

    if gone {
        let h = 24.0;
        let remove_w = 128.0;
        let locate_w = 82.0;
        let remove = Rect::from_min_size(
            egui::pos2(rect.right() - 12.0 - remove_w, rect.center().y - h / 2.0),
            Vec2::new(remove_w, h),
        );
        let locate = Rect::from_min_size(
            egui::pos2(remove.left() - 8.0 - locate_w, remove.top()),
            Vec2::new(locate_w, h),
        );
        let l = ui.place(locate, egui::Button::new("Locate..."));
        groups::card(
            &l,
            "Locate...",
            &format!(
                "{name} is no longer at {}. Show FlatCraft where it went, and the list points there from now on.",
                row.path.display()
            ),
            None,
            false,
        );
        if l.clicked() {
            actions.push(Action::LocateRecent(row.path.clone()));
        }
        let r = ui.place(remove, egui::Button::new("Remove from list"));
        groups::card(
            &r,
            "Remove from list",
            "Takes it off the recent list. No file is deleted.",
            None,
            false,
        );
        if r.clicked() {
            actions.push(Action::RemoveRecent(row.path.clone()));
        }
    } else {
        let right = rect.right() - 14.0;
        if let Some(doc) = row.open {
            let badge =
                painter.layout_no_wrap("Open now".into(), metrics::caption(), t.prepare_ink);
            let pad = Vec2::new(7.0, 2.0);
            let b = Rect::from_min_size(
                egui::pos2(
                    right - badge.size().x - 2.0 * pad.x,
                    rect.center().y - badge.size().y / 2.0 - pad.y,
                ),
                badge.size() + 2.0 * pad,
            );
            painter.rect_filled(b, t.ribbon_radius, t.accent_prepare.gamma_multiply(0.18));
            painter.galley(b.min + pad, badge, t.prepare_ink);
            if resp.clicked() {
                let w = row.workspace.unwrap_or(super::Workspace::Layout);
                actions.push(Action::ShowOpen(doc, w));
            }
        } else {
            let when = ago_title(now, row.opened);
            let ws = row.workspace;
            let when_g = painter.layout_no_wrap(when.clone(), metrics::secondary(), t.text_dim);
            let ws_g =
                ws.map(|w| painter.layout_no_wrap(w.name().into(), metrics::secondary(), w.ink(t)));
            let h = when_g.size().y + ws_g.as_ref().map_or(0.0, |g| g.size().y + 2.0);
            let top = rect.center().y - h / 2.0;
            painter.galley(
                egui::pos2(right - when_g.size().x, top),
                when_g.clone(),
                t.text_dim,
            );
            if let (Some(g), Some(w)) = (ws_g, ws) {
                let y = top + when_g.size().y + 2.0;
                let x = right - g.size().x;
                painter.circle_filled(egui::pos2(x - 7.0, y + g.size().y / 2.0), 3.0, w.accent(t));
                painter.galley(egui::pos2(x, y), g, w.ink(t));
            }
            if resp.clicked() {
                actions.push(Action::Open(row.path.clone()));
            }
        }
    }
    let hint = if gone {
        format!(
            "FlatCraft cannot find {name} at {}. Locate it or take it off the list. Right-click for more.",
            row.path.display()
        )
    } else if row.open.is_some() {
        format!(
            "{name} is open in a tab. Click to go there. Right-click to take it off the list.\n{}",
            row.path.display()
        )
    } else {
        format!(
            "Opens {name} in a new tab. Right-click to take it off the list.\n{}",
            row.path.display()
        )
    };
    let hint = if gone || row.description.is_empty() {
        hint
    } else {
        format!("{}\n{hint}", row.description)
    };
    groups::card(&resp, &name, &hint, None, false);
    resp.context_menu(|ui| {
        let r = ui.button("Remove from list");
        groups::card(
            &r,
            "Remove from list",
            "Takes it off the recent list. No file is deleted.",
            None,
            false,
        );
        if r.clicked() {
            actions.push(Action::RemoveRecent(row.path.clone()));
            ui.close();
        }
    });
}

/// The picture of a row on its tile, fitted in its box; a plain icon
/// while there is none (a broken link icon when the file is `gone`).
pub(super) fn picture(
    ui: &Ui,
    painter: &egui::Painter,
    t: &Tokens,
    tile: Rect,
    thumb: Option<Thumb>,
    gone: bool,
) {
    painter.rect_filled(tile, t.ribbon_radius, t.surface);
    match thumb {
        Some(Thumb::Ready(tex)) => {
            let [w, h] = tex.resolution();
            let s = (THUMB_BOX - 4.0) / (w.max(h) as f32);
            let img = Rect::from_center_size(tile.center(), Vec2::new(w as f32 * s, h as f32 * s));
            painter.image(
                tex.id(),
                img,
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
            painter.rect_stroke(
                img,
                0,
                egui::Stroke::new(1.0, t.border),
                egui::StrokeKind::Outside,
            );
        }
        _ => {
            let icon = if gone {
                Icon::BrokenLink
            } else {
                Icon::SvgFile
            };
            let color = if gone { t.warn } else { t.text_dim };
            let tex = icons::texture_colored(ui.ctx(), icon, 20.0, color);
            painter.image(
                tex.id(),
                Rect::from_center_size(tile.center(), Vec2::splat(20.0)),
                Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
    }
}

// ---------------------------------------------------------------- recovered

/// The heading of the recovered copies.
pub const RECOVERED: &str = "Recovered";
/// The heading's card.
pub const RECOVERED_CARD: &str =
    "FlatCraft closed before these were saved. Open one to keep working, then save it.";
/// The card of a recovered row's Open.
pub const OPEN_RECOVERED_CARD: &str =
    "Opens the recovered copy in a tab, with its changes not saved yet. Save it to keep it.";
/// The card of a recovered row's Discard.
pub const DISCARD_RECOVERED_CARD: &str =
    "Throws the recovered copy away. Your saved project file stays as it is.";
/// The buttons of the Discard question.
pub const KEEP_IT: &str = "Keep it";
pub const THROW_IT_AWAY: &str = "Throw it away";
/// Their cards.
pub const KEEP_IT_CARD: &str = "Closes this question. The recovered copy stays on Home.";
pub const THROW_IT_AWAY_CARD: &str = "Deletes the recovered copy for good. There is no undo for it. Your saved project file stays as it is.";
/// [`THROW_IT_AWAY_CARD`] for a copy without a project file.
pub const THROW_IT_AWAY_UNSAVED_CARD: &str =
    "Deletes the recovered copy for good. There is no undo for it.";
/// The line of the Discard question for a copy with a project file.
pub const DISCARD_BODY: &str = "There is no undo for it. Your saved project file stays as it is.";
/// The line of the Discard question for a copy without one.
pub const DISCARD_UNSAVED_BODY: &str = "There is no undo for it.";

/// The card of a recovered row.
pub fn recovered_row_card(entry: &flatcraft_engine::recovery::Entry) -> String {
    let name = &entry.name;
    match &entry.original {
        Some(path) => format!(
            "A copy of {name} with changes that were never saved. Its project file: {}",
            path.display()
        ),
        None => format!("A copy of {name} that has no project file yet."),
    }
}

/// The Discard question's title.
pub fn discard_question(name: &str) -> String {
    format!("Throw away the recovered '{name}'?")
}

/// The toast after an Open of a recovered copy.
pub fn recovered_toast(name: &str) -> String {
    format!("Recovered '{name}'. Save it to keep it.")
}

/// The notice when a recovered copy is no longer there to open.
pub fn recovered_gone(name: &str) -> String {
    format!(
        "The recovered '{name}' is gone: another FlatCraft window opened or threw it away first."
    )
}

/// "Recovered 12 minutes ago": the second line of a recovered row.
pub fn recovered_line(now: u64, saved: u64) -> String {
    let when = ago(now, saved);
    if when.is_empty() {
        RECOVERED.to_string()
    } else {
        format!("{RECOVERED} {when}")
    }
}

/// Reads the copies a crash left behind again (none without autosave:
/// they could not be opened).
/// A copy whose Open runs or waits is left out: it is on its way to a
/// tab, and a second click would only find it gone.
pub fn refresh_recovered(app: &mut FlatCraftApp) {
    let mut list = match &app.autosave.instance {
        Some(own) => flatcraft_engine::recovery::found(&app.config_dir, Some(own.dir())),
        None => Vec::new(),
    };
    let opening = app.long.recovering();
    list.retain(|r| !opening.contains(r));
    app.ui.home.recovered = list;
}

/// The recovered copies, one row each: the picture, the name, when it
/// was recovered, and Open and Discard.
fn recovered(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    t: &Tokens,
    missing: &mut Vec<Wanted>,
    actions: &mut Vec<Action>,
) {
    let now = (app.wall_clock)()
        .duration_since(std::time::UNIX_EPOCH)
        .map_or(0, |d| d.as_secs());
    let list = app.ui.home.recovered.clone();
    let width = ui.available_width();
    egui::Frame::new()
        .fill(t.panel)
        .stroke(egui::Stroke::new(1.0, t.border))
        .corner_radius(t.ribbon_radius)
        .show(ui, |ui| {
            ui.set_width(width - 2.0 * metrics::HAIRLINE);
            ui.spacing_mut().item_spacing.y = 0.0;
            for (i, r) in list.iter().enumerate() {
                if i > 0 {
                    let y = ui.cursor().top();
                    let x = ui.max_rect().x_range();
                    ui.painter().hline(x, y, egui::Stroke::new(1.0, t.border));
                }
                let archive = r.archive();
                let thumb = app.ui.home.version(&archive).map(|v| {
                    let id = flatcraft_engine::thumbnails::project_id(&archive);
                    thumb_for(app, id, &v, Source::File(archive.clone()), missing)
                });
                recovered_row(ui, t, i, r, thumb, now, actions);
            }
        });
}

/// One recovered row.
fn recovered_row(
    ui: &mut Ui,
    t: &Tokens,
    i: usize,
    r: &flatcraft_engine::recovery::Recovered,
    thumb: Option<Thumb>,
    now: u64,
    actions: &mut Vec<Action>,
) {
    let name = &r.entry.name;
    let (rect, resp) =
        ui.allocate_exact_size(Vec2::new(ui.available_width(), ROW_HEIGHT), Sense::hover());
    resp.widget_info(|| WidgetInfo::labeled(Role::Label, true, name));
    let painter = ui.painter().clone();
    let tile = Rect::from_min_size(
        egui::pos2(
            rect.left() + metrics::SPACE_12,
            rect.center().y - THUMB_BOX / 2.0,
        ),
        Vec2::splat(THUMB_BOX),
    );
    picture(ui, &painter, t, tile, thumb, false);

    let button = Vec2::new(metrics::BUTTON_MIN_W, metrics::CONTROL);
    let discard = Rect::from_min_size(
        egui::pos2(
            rect.right() - metrics::SPACE_12 - button.x,
            rect.center().y - button.y / 2.0,
        ),
        button,
    );
    let open = discard.translate(Vec2::new(-(button.x + metrics::SPACE_8), 0.0));

    let x = tile.right() + metrics::SPACE_12;
    let text_w = (open.left() - metrics::SPACE_12 - x).max(metrics::BUTTON_MIN_W);
    let name_g = painter.layout_job(trunc(name, metrics::heading(), t.text, text_w));
    let line = recovered_line(now, r.entry.saved_unix_s);
    let line_g = painter.layout_job(trunc(&line, metrics::secondary(), t.text_dim, text_w));
    let gap = metrics::SPACE_2;
    let top = rect.center().y - (name_g.size().y + gap + line_g.size().y) / 2.0;
    painter.galley(egui::pos2(x, top), name_g.clone(), t.text);
    painter.galley(
        egui::pos2(x, top + name_g.size().y + gap),
        line_g,
        t.text_dim,
    );

    let o = ui.place(open, egui::Button::new("Open"));
    groups::card(&o, "Open", OPEN_RECOVERED_CARD, None, false);
    if o.clicked() {
        actions.push(Action::OpenRecovered(i));
    }
    let d = ui.place(discard, egui::Button::new("Discard"));
    groups::card(&d, "Discard", DISCARD_RECOVERED_CARD, None, false);
    if d.clicked() {
        actions.push(Action::DiscardRecovered(i));
    }

    groups::card(&resp, name, &recovered_row_card(&r.entry), None, false);
}

/// "Throw away the recovered '<name>'?": "Keep it" keeps the copy,
/// "Throw it away" deletes it. There is no undo for it.
pub fn discard_dialog(ctx: &egui::Context, app: &mut FlatCraftApp, actions: &mut Vec<Action>) {
    let Some(r) = app.ui.home.discard.clone() else {
        return;
    };
    let saved = r.entry.original.is_some();
    let d = super::dialog::Dialog::new(
        "recovered-discard",
        super::dialog::Kind::Warning,
        discard_question(&r.entry.name),
    )
    .about(r.doc_id)
    .body(if saved {
        DISCARD_BODY
    } else {
        DISCARD_UNSAVED_BODY
    })
    .secondary(THROW_IT_AWAY, false)
    .secondary_hint(if saved {
        THROW_IT_AWAY_CARD
    } else {
        THROW_IT_AWAY_UNSAVED_CARD
    })
    .cancel(KEEP_IT)
    .cancel_hint(KEEP_IT_CARD);
    let t = app.tokens;
    match d.show(ctx, &t, |_| {}) {
        Some(super::dialog::Answer::Secondary) => {
            actions.push(Action::DiscardRecoveredConfirmed);
        }
        Some(_) => app.ui.home.discard = None,
        None => {}
    }
}

/// One line of text cut with "…" at `width`.
pub(super) fn trunc(
    text: &str,
    font: egui::FontId,
    colour: Color32,
    width: f32,
) -> egui::text::LayoutJob {
    let mut job = egui::text::LayoutJob::simple_singleline(text.to_string(), font, colour);
    job.wrap = egui::text::TextWrapping::truncate_at_width(width);
    job
}

// ---------------------------------------------------------------- samples

/// The height of the picture on a sample card.
const SAMPLE_PICTURE: f32 = 170.0;
/// The height of a sample card.
pub const SAMPLE_CARD_HEIGHT: f32 = SAMPLE_PICTURE + 92.0;
/// A sample card is never narrower than this while there are 3 columns.
const SAMPLE_CARD_MIN: f32 = 260.0;

/// A sample project built into the app: an original design made for
/// FlatCraft, bundled under MPL-2.0 (`assets/samples`).
pub struct Sample {
    /// The file name in `assets/samples`, without ".flatcraft".
    pub id: &'static str,
    /// The card title, also its accessible name.
    pub title: &'static str,
    /// The one sentence on the card.
    pub sentence: &'static str,
    /// The hover card.
    pub hint: &'static str,
    /// The project file.
    pub bytes: &'static [u8],
}

macro_rules! sample_bytes {
    ($id:literal) => {
        include_bytes!(concat!("../../../../assets/samples/", $id, ".flatcraft"))
    };
}

/// The samples, in order.
pub const SAMPLES: [Sample; 7] = [
    Sample {
        id: "make-something",
        title: "Make something",
        sentence: "Ringed planets, a rocket and a stencil headline - FlatCraft's best tricks on one mat. Ignition!",
        hint: "Opens a copy of a showcase for cardstock. The headline is text with Keep set to Stencil: the letters fall out and the sheet stays, and Auto bridges hold the middles of letters like O, A and D, so they stay in your stencil. The planets wear linked outlines (Offset): change a planet and its outline follows. The planets and the rocket are cut in pieces with a gap between them, so they come apart cleanly. The stars are an Auto-copy group that fills its frame with copies. The small line of text is drawn as Centre line, one stroke along the middle of each letter. The peel test in the corner is a small test cut: cut it first to check your blade before the real job.",
        bytes: sample_bytes!("make-something"),
    },
    Sample {
        id: "pantry-labels",
        title: "Pantry labels",
        sentence: "A whole sheet of tidy labels from one design - edit one and all the copies follow.",
        hint: "Opens a copy of 12 pantry labels: one label and 11 linked copies in a grid. Linked copies share their shape, size and cut options, so a change to one changes them all. Try Scale on one of them. Cut them from vinyl, chalkboard vinyl or sticker paper. The job uses Outlines last: every inner cut comes before the outlines, so the sheet holds together until the end.",
        bytes: sample_bytes!("pantry-labels"),
    },
    Sample {
        id: "iron-on-shirt",
        title: "Iron-on shirt motif",
        sentence: "Your design reads right on the canvas, and FlatCraft mirrors the cut for you. No more backwards shirts.",
        hint: "Opens a copy of a shirt motif for heat transfer vinyl (HTV, the iron-on kind). HTV lies shiny side down on the mat and is cut from the back, so the cut must be mirrored: it reads backwards on the mat and right on the shirt. Forgetting to mirror is the classic first iron-on mistake. Here the canvas shows the design the right way round, and the job's Mirror is set to Whole layout, so FlatCraft flips only the cut. Weed it (peel away the vinyl you don't want), iron it on and wear it.",
        bytes: sample_bytes!("iron-on-shirt"),
    },
    Sample {
        id: "stencil",
        title: "Stencil",
        sentence: "The letters CUT fall out of a sheet you paint through.",
        hint: "Opens a copy of a stencil: the letters C, U and T cut out of the sheet on the mat. Its Keep mode is Stencil: you keep the sheet with the holes, and the letters fall out as waste. So the blade starts its cuts inside the letters and never nicks your stencil. The Cut workspace shows the kept sheet as plain paper and the waste hatched; in Prepare, turn on Show kept and waste in View. The letters have no closed inner parts, so nothing falls out that you need.",
        bytes: sample_bytes!("stencil"),
    },
    Sample {
        id: "gift-tags",
        title: "Gift tags",
        sentence: "Six tags in a circular pattern, each with a hole for the ribbon.",
        hint: "Opens a copy of six gift tags, made as linked copies in a circular pattern. Each tag has a hole: the hole is cut before the tag, so the paper stays in place while the blade works.",
        bytes: sample_bytes!("gift-tags"),
    },
    Sample {
        id: "window-star",
        title: "Window star",
        sentence: "Paper cut work with 25 inner shapes, cut from the inside out.",
        hint: "Opens a copy of an eight-point window star with 25 inner shapes. FlatCraft cuts every inner shape before the outline around it. See the order in the Cut workspace: the numbers on the mat.",
        bytes: sample_bytes!("window-star"),
    },
    Sample {
        id: "maker-quotes",
        title: "Maker quotes",
        sentence: "Maker wisdom to stick on your toolbox, laptop or shirt. For iron-on, FlatCraft mirrors the cut for you.",
        hint: "Opens a copy of seven vinyl stickers with maker quotes: solid letters inside a frame. Every line and gap is at least 1 mm wide and the background inside each frame comes out in one piece, so it is easy to weed (to peel away the vinyl you don't want). Each name is its own object: use Skip cutting on it to cut only the quote. For a shirt, pick heat transfer vinyl and choose Whole layout under Mirror in Cut. Leave the design on the canvas as it is: only the cut is flipped.",
        bytes: sample_bytes!("maker-quotes"),
    },
];

/// The picture id of a sample.
pub fn sample_id(sample: &Sample) -> String {
    format!("sample:{}", sample.id)
}

/// The sample cards.
fn samples(
    ui: &mut Ui,
    app: &mut FlatCraftApp,
    t: &Tokens,
    width: f32,
    missing: &mut Vec<Wanted>,
    actions: &mut Vec<Action>,
) {
    let thumbs: Vec<Thumb> = SAMPLES
        .iter()
        .map(|x| {
            let version = flatcraft_engine::thumbnails::bytes_version(x.bytes);
            thumb_for(
                app,
                sample_id(x),
                &version,
                Source::Sample(x.bytes),
                missing,
            )
        })
        .collect();
    let cols = columns(width, SAMPLE_CARD_MIN, &[3, 2, 1]);
    card_grid(
        ui,
        width,
        cols,
        SAMPLE_CARD_HEIGHT,
        SAMPLES.len(),
        |ui, i, size| {
            let sample = &SAMPLES[i];
            let resp = sample_card(ui, t, sample, &thumbs[i], size);
            groups::card_inside(&resp, sample.title, sample.hint);
            if resp.clicked() {
                actions.push(Action::OpenSample(i));
            }
        },
    );
}

/// One sample card: the picture of the mat, the title and the sentence.
fn sample_card(
    ui: &mut Ui,
    t: &Tokens,
    sample: &Sample,
    thumb: &Thumb,
    size: Vec2,
) -> egui::Response {
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, sample.title));
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    card_frame(ui, t, rect, &resp);
    let painter = ui.painter();
    let pic = Rect::from_min_size(
        rect.min + Vec2::splat(1.0),
        Vec2::new(rect.width() - 2.0, SAMPLE_PICTURE),
    );
    painter.rect_filled(
        pic,
        egui::CornerRadius {
            nw: t.ribbon_radius,
            ne: t.ribbon_radius,
            sw: 0,
            se: 0,
        },
        t.rail,
    );
    if let Thumb::Ready(tex) = thumb {
        let [w, h] = tex.resolution();
        let room = pic.shrink(10.0);
        let s = (room.width() / w as f32).min(room.height() / h as f32);
        let img = Rect::from_center_size(room.center(), Vec2::new(w as f32 * s, h as f32 * s));
        painter.image(
            tex.id(),
            img,
            Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
            Color32::WHITE,
        );
        painter.rect_stroke(
            img,
            0,
            egui::Stroke::new(1.0, t.border),
            egui::StrokeKind::Outside,
        );
    }
    painter.hline(
        pic.x_range(),
        pic.bottom(),
        egui::Stroke::new(1.0, t.border),
    );
    let x = rect.left() + 14.0;
    let text_w = rect.width() - 28.0;
    let title = painter.layout(sample.title.to_string(), metrics::heading(), t.text, text_w);
    let line = painter.layout(
        sample.sentence.to_string(),
        metrics::secondary(),
        t.text_dim,
        text_w,
    );
    let top = pic.bottom() + 12.0;
    painter.galley(egui::pos2(x, top), title.clone(), t.text);
    painter.galley(egui::pos2(x, top + title.size().y + 3.0), line, t.text_dim);
    resp
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cards_wrap_to_fewer_columns() {
        assert_eq!(columns(1352.0, NEW_CARD_MIN, &[4, 2, 1]), 4);
        assert_eq!(columns(852.0, NEW_CARD_MIN, &[4, 2, 1]), 2);
        assert_eq!(columns(300.0, NEW_CARD_MIN, &[4, 2, 1]), 1);
        assert_eq!(columns(100.0, NEW_CARD_MIN, &[4, 2, 1]), 1);
    }

    #[test]
    fn times_read_in_plain_words() {
        let now = 1_000_000_000;
        assert_eq!(ago(now, 0), "");
        assert_eq!(ago(now, now - 5), "just now");
        assert_eq!(ago(now, now - 60), "1 minute ago");
        assert_eq!(ago(now, now - 7200), "2 hours ago");
        assert_eq!(ago(now, now - 90_000), "yesterday");
        assert_eq!(ago(now, now - 3 * 86_400), "3 days ago");
        assert_eq!(ago(now, now - 15 * 86_400), "2 weeks ago");
        assert_eq!(ago(now, now - 90 * 86_400), "3 months ago");
        assert_eq!(ago(now, now - 400 * 86_400), "over a year ago");
        // A clock that went back is "just now", not a panic.
        assert_eq!(ago(now, now + 50), "just now");
        assert_eq!(ago_title(now, now - 5), "Just now");
        assert_eq!(ago_title(now, now - 90_000), "Yesterday");
        assert_eq!(ago_title(now, now - 7200), "2 hours ago");
        assert_eq!(ago_title(now, 0), "");
        assert_eq!(recovered_line(now, now - 5), "Recovered just now");
        assert_eq!(recovered_line(now, now - 120), "Recovered 2 minutes ago");
        assert_eq!(recovered_line(now, 0), "Recovered");
    }

    #[test]
    fn folders_shorten_the_home_folder() {
        let home = Path::new("/Users/maker");
        assert_eq!(
            short_folder(Path::new("/Users/maker/Crafts/a.flatcraft"), Some(home)),
            "~/Crafts"
        );
        assert_eq!(
            short_folder(Path::new("/Users/maker/a.flatcraft"), Some(home)),
            "~"
        );
        assert_eq!(
            short_folder(Path::new("/Volumes/USB/a.flatcraft"), Some(home)),
            "/Volumes/USB"
        );
        assert_eq!(
            short_folder(Path::new("/Users/makerspace/a.flatcraft"), Some(home)),
            "/Users/makerspace"
        );
    }

    /// The title and the sentence of every sample fit under its picture,
    /// on the narrowest card.
    #[test]
    fn sample_texts_fit_their_cards() {
        let ctx = egui::Context::default();
        crate::ui::fonts::install(&ctx);
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
        let width = SAMPLE_CARD_MIN - 28.0;
        for x in &SAMPLES {
            let (title, line) = ctx.fonts_mut(|f| {
                (
                    f.layout(x.title.into(), metrics::heading(), Color32::WHITE, width)
                        .size()
                        .y,
                    f.layout(
                        x.sentence.into(),
                        metrics::secondary(),
                        Color32::WHITE,
                        width,
                    )
                    .size()
                    .y,
                )
            });
            // 12 above the title, 3 between, at least 8 below.
            let used = 12.0 + title + 3.0 + line + 8.0;
            assert!(
                used <= SAMPLE_CARD_HEIGHT - SAMPLE_PICTURE - 1.0,
                "{}: {used}",
                x.id
            );
        }
        let mut out = ctx.run_ui(Default::default(), |_| {});
        out.textures_delta.clear();
    }

    #[test]
    fn texts_are_plain() {
        let mut all = vec![TITLE.to_string(), SUBTITLE.to_string()];
        for c in &NEW_CARDS {
            all.extend([c.title.to_string(), (c.line)(), c.hint.to_string()]);
        }
        for x in &SAMPLES {
            all.extend([
                x.title.to_string(),
                x.sentence.to_string(),
                x.hint.to_string(),
            ]);
        }
        all.extend(
            [
                RECOVERED,
                RECOVERED_CARD,
                OPEN_RECOVERED_CARD,
                DISCARD_RECOVERED_CARD,
                KEEP_IT,
                THROW_IT_AWAY,
                KEEP_IT_CARD,
                THROW_IT_AWAY_CARD,
                THROW_IT_AWAY_UNSAVED_CARD,
                DISCARD_BODY,
                DISCARD_UNSAVED_BODY,
            ]
            .map(String::from),
        );
        all.extend([
            discard_question("x"),
            recovered_toast("x"),
            recovered_gone("x"),
            recovered_line(100, 40),
        ]);
        for s in all {
            assert!(!s.contains('\u{2014}'), "em-dash in {s}");
            assert!(
                !s.contains('\u{2318}'),
                "no glyph for the command key in {s}"
            );
        }
    }
}
