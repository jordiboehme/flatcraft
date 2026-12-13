//! The font picker of the Text section: a button with the font's family
//! that opens a list of every family on this computer, each name drawn in
//! its own letters, with a search field and a switch for single-line pen
//! fonts.
//!
//! Only the rows in view are drawn. A name is laid out from the family's
//! own outlines and filled by tiny-skia into a texture, kept in an LRU of
//! [`NAMES_KEPT`] textures in egui's memory while the picker is open, and
//! dropped when it closes. Its face is loaded for that one render and
//! dropped, so the faces the texts use stay loaded. A frame renders at
//! most [`RENDERS_PER_FRAME`] names, and starts no new one after
//! [`RENDER_BUDGET`]; the rest show in the UI font until a later frame.
//! A very big font file can still hold up the one frame that reads it.
//! A name the font has no letter for is drawn in the UI font; a name too
//! long for the list ends with "..." in its own letters.
//!
//! Opening the picker starts the session's single-line scan (see
//! [`wants_scan`]); the switch lists the families the scan found.

use std::collections::HashMap;
use std::sync::{Arc, Mutex, PoisonError};

use egui::accesskit::Role;
use egui::{Color32, ColorImage, Response, Sense, TextureHandle, Ui, vec2};
use flatcraft_core::text::{Align, FontId};
use flatcraft_engine::text::scan::Scan;
use flatcraft_import::text::layout::{self, Settings};
use flatcraft_import::text::library::{Family, FontLibrary, LoadState, Lookup, StyleEntry};

use super::super::prepare::Snapshot;
use super::super::settings::set_name;
use super::super::text_edit::LOOKING;
use super::super::theme::Tokens;
use super::super::{groups, metrics};
use super::blocks;

/// The label of the single-line switch.
pub const SINGLE_LINE_LABEL: &str = "Single-line fonts only";
/// Its card.
pub const SINGLE_LINE_CARD: &str = "Shows only fonts whose letters are single strokes, made for pens and engraving. FlatCraft finds them by the shape of their letters.";
/// The accessible name of the search field.
pub const SEARCH: &str = "Search fonts";
/// Its card.
pub const SEARCH_CARD: &str =
    "Type part of a font's name to find it. Capital letters do not matter.";
/// The field's hint while it is empty.
const SEARCH_HINT: &str = "Search";
/// The note when no family name holds the searched letters.
pub const NO_NAME: &str = "No font name has these letters. Try fewer letters.";
/// The note when the scan found no single-line font at all.
pub const NO_SINGLE_LINE: &str = "No single-line font is installed on this computer. Install one, like Relief SingleLine CAD, or turn off Single-line fonts only.";
/// The note when no single-line font has the searched letters in its name.
pub const NO_SINGLE_LINE_NAME: &str = "No single-line font has these letters in its name. Try fewer letters, or turn off Single-line fonts only.";

/// The note for an empty list: what the search and the switch left out.
pub fn none_found(searched: bool, single_line: bool) -> &'static str {
    match (searched, single_line) {
        (true, true) => NO_SINGLE_LINE_NAME,
        (false, true) => NO_SINGLE_LINE,
        _ => NO_NAME,
    }
}

/// The note while the scan runs.
pub fn scan_note(done: usize, of: usize) -> String {
    format!("Looking for single-line fonts... {done} of {of}")
}

/// How many names drawn in their own letters are kept.
pub const NAMES_KEPT: usize = 256;
/// How many names a frame draws in their own letters at most.
pub const RENDERS_PER_FRAME: usize = 4;
/// After this much time on names in a frame, the frame starts no new one.
pub const RENDER_BUDGET: std::time::Duration = std::time::Duration::from_millis(8);
/// How often the open picker looks again while the fonts load or the
/// scan runs.
const POLL: std::time::Duration = std::time::Duration::from_millis(100);
/// A capital letter's height as a share of the name's size, as in Plex.
const CAP_SHARE: f32 = 0.7;
/// The down arrow of the button, as a share of its icon box.
const ARROW: (f32, f32) = (0.7, 0.45);

/// The picker's popup.
pub fn popup_id() -> egui::Id {
    egui::Id::unique("flatcraft-font-picker")
}

/// True while the picker is open: the session's single-line scan is then
/// started, once, when the next snapshot is taken.
pub fn wants_scan(ctx: &egui::Context) -> bool {
    egui::Popup::is_id_open(ctx, popup_id())
}

/// How many names were drawn in their own letters in this context so far.
#[doc(hidden)]
pub fn textures_made(ctx: &egui::Context) -> usize {
    lock(&names(ctx).0).made
}

/// How many names drawn in their own letters are kept now.
#[doc(hidden)]
pub fn names_kept(ctx: &egui::Context) -> usize {
    lock(&names(ctx).0).map.len()
}

/// The style of `family` nearest to `to`: the same italic first, then the
/// nearest weight, then the nearest width.
pub fn nearest_style<'a>(
    styles: impl IntoIterator<Item = &'a StyleEntry>,
    to: &FontId,
) -> Option<&'a StyleEntry> {
    styles.into_iter().min_by_key(|s| {
        (
            s.id.italic != to.italic,
            s.id.weight.abs_diff(to.weight),
            s.id.stretch.abs_diff(to.stretch),
        )
    })
}

/// The style a family's name is drawn in: its upright regular weight, or
/// the nearest to it.
fn shown_style(family: &Family) -> Option<&StyleEntry> {
    let regular = FontId {
        postscript_name: String::new(),
        family: String::new(),
        style: "Regular".into(),
        weight: 400,
        italic: false,
        stretch: 5,
        coords: Vec::new(),
    };
    nearest_style(&family.styles, &regular)
}

/// What the picker keeps between frames.
#[derive(Clone, Default)]
struct PickerState {
    query: String,
    single_line: bool,
    /// The families shown, by index, and what they were worked out from.
    shown: Option<(ShownKey, Arc<Vec<usize>>)>,
}

/// What the shown families depend on: the family list, the search, the
/// switch and the scan with its progress. The lists are held, so they
/// are compared as the same lists, never by an address used again.
#[derive(Clone)]
struct ShownKey {
    families: Arc<Vec<Family>>,
    query: String,
    single_line: bool,
    scan: Option<(Arc<Scan>, usize)>,
}

impl PartialEq for ShownKey {
    fn eq(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.families, &other.families)
            && self.query == other.query
            && self.single_line == other.single_line
            && match (&self.scan, &other.scan) {
                (Some((a, n)), Some((b, m))) => Arc::ptr_eq(a, b) && n == m,
                (None, None) => true,
                _ => false,
            }
    }
}

/// The families of `families` that hold `query` (case ignored) and, with
/// `single_line`, that have a style the scan found single-line.
fn filter(families: &[Family], query: &str, single_line: bool, scan: Option<&Scan>) -> Vec<usize> {
    let query = query.trim().to_lowercase();
    families
        .iter()
        .enumerate()
        .filter(|(_, f)| query.is_empty() || f.name.to_lowercase().contains(&query))
        .filter(|(_, f)| {
            !single_line
                || scan
                    .is_some_and(|sc| f.styles.iter().any(|s| sc.single_line(&s.id) == Some(true)))
        })
        .map(|(i, _)| i)
        .collect()
}

/// The Font row's button and, while it is open, the picker. `current` is
/// the font of the texts (the first one's when `mixed`); a picked family
/// comes back in `picked` in its style nearest to `current`'s weight and
/// italic.
pub fn show(
    ui: &mut Ui,
    snap: &Snapshot,
    current: &FontId,
    mixed: bool,
    picked: &mut Option<FontId>,
) -> Response {
    let id = popup_id();
    let open = egui::Popup::is_id_open(ui.ctx(), id);
    let label = if mixed {
        "Mixed".to_string()
    } else {
        current.family.clone()
    };
    let r = button(ui, &label, open);
    let just_opened = r.clicked() && !open;
    if !open && !just_opened {
        // Closed: its names give their textures back.
        drop_names(ui.ctx());
    }
    egui::Popup::from_toggle_button_response(&r)
        .id(id)
        .close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside)
        .width(metrics::FONT_PICKER_W)
        .show(|ui| {
            ui.set_width(metrics::FONT_PICKER_W);
            if let Some(font) = body(ui, snap, current, mixed, just_opened) {
                *picked = Some(font);
                egui::Popup::close_id(ui.ctx(), id);
            }
        });
    r
}

/// A button that looks like the panel's combo boxes.
fn button(ui: &mut Ui, label: &str, open: bool) -> Response {
    let (rect, r) =
        ui.allocate_exact_size(vec2(ui.available_width(), metrics::CONTROL), Sense::click());
    let enabled = ui.is_enabled();
    r.widget_info(|| {
        let mut info = egui::WidgetInfo::new(Role::ComboBox);
        info.enabled = enabled;
        info.current_text_value = Some(label.to_string());
        info
    });
    if ui.is_rect_visible(rect) {
        let v = if open {
            ui.visuals().widgets.open
        } else {
            *ui.style().interact(&r)
        };
        let p = ui.painter();
        p.rect(
            rect.expand(v.expansion),
            v.corner_radius,
            v.weak_bg_fill,
            v.bg_stroke,
            egui::StrokeKind::Inside,
        );
        let pad = ui.spacing().button_padding.x;
        let icon = ui.spacing().icon_width;
        let arrow = egui::Rect::from_center_size(
            egui::pos2(rect.right() - pad - icon / 2.0, rect.center().y),
            vec2(icon * ARROW.0, icon * ARROW.1),
        );
        p.add(egui::Shape::rotated_triangle(arrow, 0.0, v.fg_stroke.color));
        blocks::one_line(
            p,
            label,
            metrics::body(),
            v.fg_stroke.color,
            egui::pos2(rect.left() + pad, rect.center().y),
            (arrow.left() - rect.left() - 2.0 * pad).max(0.0),
            egui::Align::LEFT,
        );
    }
    r
}

/// The picker's content; the family picked, in its nearest style.
fn body(
    ui: &mut Ui,
    snap: &Snapshot,
    current: &FontId,
    mixed: bool,
    just_opened: bool,
) -> Option<FontId> {
    let ctx = ui.ctx().clone();
    let tk = Tokens::of(ui.visuals());
    let state_id = popup_id().with("state");
    let mut st: PickerState = ctx.data(|d| d.get_temp(state_id)).unwrap_or_default();
    // A new look starts with an empty search; the switch stays.
    if just_opened {
        st.query.clear();
    }

    // Search.
    let search = ui.add(
        egui::TextEdit::singleline(&mut st.query)
            .hint_text(SEARCH_HINT)
            .desired_width(f32::INFINITY)
            .margin(egui::Margin::symmetric(
                metrics::FIELD_MARGIN.x as i8,
                metrics::FIELD_MARGIN.y as i8,
            )),
    );
    set_name(ui, &search, SEARCH);
    groups::card(&search, SEARCH, SEARCH_CARD, None, true);
    if just_opened {
        search.request_focus();
    }

    // The switch.
    if blocks::switch_row(
        ui,
        SINGLE_LINE_LABEL,
        SINGLE_LINE_CARD,
        st.single_line,
        None,
    )
    .clicked()
    {
        st.single_line = !st.single_line;
    }

    let fonts = &snap.fonts;
    let loading = fonts.state() == LoadState::Loading;
    let scan = snap.scan.as_ref();
    let scanning = scan.is_some_and(|(_, _, sc)| !sc.is_done());
    if loading {
        blocks::note(ui, LOOKING, tk.text_dim);
    } else if st.single_line {
        match scan {
            Some((done, of, sc)) if !sc.is_done() && *of > 0 => {
                blocks::note(ui, &scan_note(*done, *of), tk.text_dim);
            }
            Some((_, _, sc)) if sc.is_done() => {}
            // Started, the count not known yet.
            _ => {
                blocks::note(ui, LOOKING, tk.text_dim);
            }
        }
    }
    if wants_poll(loading, st.single_line, scan) {
        ctx.request_repaint_after(POLL);
    }

    let families = fonts.families_now();
    let key = ShownKey {
        families: families.clone(),
        query: st.query.clone(),
        single_line: st.single_line,
        scan: scan.map(|(done, _, sc)| (sc.clone(), *done)),
    };
    let shown = match &st.shown {
        Some((k, shown)) if *k == key => shown.clone(),
        _ => {
            let shown = Arc::new(filter(
                &families,
                &st.query,
                st.single_line,
                scan.map(|(_, _, sc)| sc.as_ref()),
            ));
            st.shown = Some((key, shown.clone()));
            shown
        }
    };

    let mut picked = None;
    if shown.is_empty() {
        if !loading && !(st.single_line && scanning) {
            let searched = !st.query.trim().is_empty();
            blocks::note(ui, none_found(searched, st.single_line), tk.text_dim);
        }
    } else {
        ui.scope(|ui| {
            ui.spacing_mut().item_spacing.y = 0.0;
            egui::ScrollArea::vertical()
                .id_salt(popup_id().with("list"))
                .max_height(metrics::FONT_LIST_H)
                // A popup keeps its last size: the list takes its own
                // height, also when it grows.
                .min_scrolled_height(metrics::FONT_LIST_H)
                .auto_shrink([false, true])
                .show_rows(ui, metrics::ROW, shown.len(), |ui, rows| {
                    for i in rows {
                        let Some(family) = families.get(shown[i]) else {
                            continue;
                        };
                        let selected = !mixed && family.name == current.family;
                        if row(ui, fonts, family, selected, &tk).clicked() {
                            let styles = family.styles.iter().filter(|s| {
                                !st.single_line
                                    || scan.is_some_and(|(_, _, sc)| {
                                        sc.single_line(&s.id) == Some(true)
                                    })
                            });
                            picked = nearest_style(styles, current)
                                .or_else(|| nearest_style(&family.styles, current))
                                .map(|s| s.id.clone());
                        }
                    }
                });
        });
    }
    ctx.data_mut(|d| d.insert_temp(state_id, st));
    picked
}

/// Whether the open picker must look again soon: the fonts load, or the
/// switch waits for the scan.
fn wants_poll(loading: bool, single_line: bool, scan: Option<&(usize, usize, Arc<Scan>)>) -> bool {
    loading || (single_line && scan.is_none_or(|(_, _, sc)| !sc.is_done()))
}

/// One family's row: its name in its own letters when they are drawn
/// yet, else in the UI font.
fn row(ui: &mut Ui, fonts: &FontLibrary, family: &Family, selected: bool, tk: &Tokens) -> Response {
    let (rect, r) =
        ui.allocate_exact_size(vec2(ui.available_width(), metrics::ROW), Sense::click());
    r.widget_info(|| egui::WidgetInfo::selected(Role::ListBoxOption, true, selected, &family.name));
    set_name(ui, &r, &family.name);
    if !ui.is_rect_visible(rect) {
        return r;
    }
    let p = ui.painter().with_clip_rect(rect);
    let v = ui.visuals();
    if selected {
        p.rect_filled(
            rect,
            v.widgets.open.corner_radius,
            v.widgets.open.weak_bg_fill,
        );
    } else if r.hovered() {
        p.rect_filled(
            rect,
            v.widgets.hovered.corner_radius,
            v.widgets.hovered.weak_bg_fill,
        );
    }
    let left = rect.left() + metrics::SPACE_8;
    match name_texture(ui.ctx(), fonts, family, tk.text) {
        Some(tex) => {
            let size = tex.resolution_vec2() / ui.ctx().pixels_per_point();
            let at = egui::pos2(left, rect.center().y - size.y / 2.0);
            p.image(
                tex.id(),
                egui::Rect::from_min_size(at, size),
                egui::Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
                Color32::WHITE,
            );
        }
        None => {
            blocks::one_line(
                &p,
                &family.name,
                egui::FontId::proportional(metrics::FONT_NAME),
                tk.text,
                egui::pos2(left, rect.center().y),
                (rect.right() - left).max(0.0),
                egui::Align::LEFT,
            );
        }
    }
    r
}

// ------------------------------------------------------------- the names

/// Family, size in pixels and colour.
type NameKey = (String, u32, [u8; 4]);

#[derive(Clone, Default)]
struct Names(Arc<Mutex<NamesInner>>);

#[derive(Default)]
struct NamesInner {
    /// The texture of each name, `None` for one drawn in the UI font,
    /// with when it was last used.
    map: HashMap<NameKey, (Option<TextureHandle>, u64)>,
    tick: u64,
    /// How many names were rendered.
    made: usize,
    /// The frame of the last render, how many it made and the time they
    /// took.
    frame: (u64, usize, std::time::Duration),
}

fn names_id() -> egui::Id {
    popup_id().with("names")
}

fn names(ctx: &egui::Context) -> Names {
    ctx.data_mut(|d| d.get_temp_mut_or_default::<Names>(names_id()).clone())
}

/// Drops the names drawn so far (their textures with them).
fn drop_names(ctx: &egui::Context) {
    if let Some(names) = ctx.data(|d| d.get_temp::<Names>(names_id())) {
        let mut c = lock(&names.0);
        if !c.map.is_empty() {
            c.map.clear();
        }
    }
}

fn lock<T>(m: &Mutex<T>) -> std::sync::MutexGuard<'_, T> {
    m.lock().unwrap_or_else(PoisonError::into_inner)
}

/// The name of `family` drawn in its own letters in `color`; `None` while
/// it waits for a later frame, or when it is drawn in the UI font.
fn name_texture(
    ctx: &egui::Context,
    fonts: &FontLibrary,
    family: &Family,
    color: Color32,
) -> Option<TextureHandle> {
    let ppp = ctx.pixels_per_point();
    let px = (metrics::FONT_NAME * ppp).round().max(1.0) as u32;
    let key: NameKey = (family.name.clone(), px, color.to_array());
    let cache = names(ctx);
    let mut c = lock(&cache.0);
    c.tick += 1;
    let tick = c.tick;
    if let Some((tex, used)) = c.map.get_mut(&key) {
        *used = tick;
        return tex.clone();
    }
    let frame = ctx.cumulative_pass_nr();
    if c.frame.0 != frame {
        c.frame = (frame, 0, std::time::Duration::ZERO);
    }
    if c.frame.1 >= RENDERS_PER_FRAME || c.frame.2 >= RENDER_BUDGET {
        ctx.request_repaint();
        return None;
    }
    let started = std::time::Instant::now();
    c.frame.1 += 1;
    c.made += 1;
    let row_px = (metrics::ROW * ppp).round().max(1.0) as u32;
    let max_px = (metrics::FONT_PICKER_W * ppp).round().max(1.0) as u32;
    let tex = render(fonts, family, px, row_px, max_px, color).map(|img| {
        ctx.load_texture(
            format!("font-name-{}", family.name),
            img,
            egui::TextureOptions::LINEAR,
        )
    });
    if c.map.len() >= NAMES_KEPT
        && let Some(oldest) = c
            .map
            .iter()
            .min_by_key(|(_, (_, used))| *used)
            .map(|(k, _)| k.clone())
    {
        c.map.remove(&oldest);
    }
    c.map.insert(key, (tex.clone(), tick));
    c.frame.2 += started.elapsed();
    tex
}

/// `family`'s name in its own letters, `px` pixels a size, on an image
/// `row_px` high and at most `max_px` wide; a longer name ends with "..."
/// in its own letters. `None` when its face cannot be read or has no
/// letter for a character of the name. The face is loaded for this
/// render only.
fn render(
    fonts: &FontLibrary,
    family: &Family,
    px: u32,
    row_px: u32,
    max_px: u32,
    color: Color32,
) -> Option<ColorImage> {
    let style = shown_style(family)?;
    // A broken font draws its name in the UI font, never ends the app.
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| {
        let Lookup::Found(face) = fonts.find_uncached(&style.id) else {
            return None;
        };
        let cap = f64::from(px as f32 * CAP_SHARE);
        let lay = |string: &str| {
            layout::layout(
                &face,
                &Settings {
                    string,
                    size_mm: cap,
                    letter_spacing_mm: 0.0,
                    line_spacing: 1.0,
                    align: Align::Left,
                },
            )
        };
        let l = lay(&family.name);
        let line = l.lines.first()?;
        if !l.missing.is_empty() {
            return None;
        }
        let max = f64::from(max_px);
        let mut pb = tiny_skia::PathBuilder::new();
        let mut add = |l: &layout::Layout, g: &layout::PlacedGlyph, dx: f64| {
            if let Some(path) = layout::placed_outline(&face, l, g) {
                add_path(&mut pb, &(kurbo::Affine::translate((dx, 0.0)) * path));
            }
        };
        let width = if line.x1 - line.x0 <= max {
            for g in &line.glyphs {
                add(&l, g, -line.x0);
            }
            line.x1 - line.x0
        } else {
            // The letters that fit before "...", then "...".
            let dots = lay(DOTS);
            let dl = dots.lines.first().filter(|_| dots.missing.is_empty());
            let dots_w = dl.map_or(0.0, |d| d.x1 - d.x0);
            let mut end = 0.0;
            for g in &line.glyphs {
                let right = g.x + g.advance - line.x0;
                if right > max - dots_w {
                    break;
                }
                add(&l, g, -line.x0);
                end = right;
            }
            if let Some(d) = dl {
                for g in &d.glyphs {
                    add(&dots, g, end - d.x0);
                }
            }
            end + dots_w
        };
        let width = (width.ceil() as u32 + 1).clamp(1, max_px);
        let mut pixmap = tiny_skia::Pixmap::new(width, row_px)?;
        let baseline = (f64::from(row_px) + cap) / 2.0;
        let path = pb.finish()?;
        let mut paint = tiny_skia::Paint::default();
        let [r, g, b, a] = color.to_srgba_unmultiplied();
        paint.set_color_rgba8(r, g, b, a);
        paint.anti_alias = true;
        pixmap.fill_path(
            &path,
            &paint,
            tiny_skia::FillRule::Winding,
            tiny_skia::Transform::from_translate(0.0, baseline as f32),
            None,
        );
        // tiny-skia stores premultiplied RGBA, as egui expects here.
        Some(ColorImage::from_rgba_premultiplied(
            [width as usize, row_px as usize],
            pixmap.data(),
        ))
    }))
    .ok()
    .flatten()
}

/// What a name too long for the list ends with.
const DOTS: &str = "...";

fn add_path(pb: &mut tiny_skia::PathBuilder, path: &kurbo::BezPath) {
    let f = |v: f64| v as f32;
    for el in path.elements() {
        match *el {
            kurbo::PathEl::MoveTo(p) => pb.move_to(f(p.x), f(p.y)),
            kurbo::PathEl::LineTo(p) => pb.line_to(f(p.x), f(p.y)),
            kurbo::PathEl::QuadTo(a, p) => pb.quad_to(f(a.x), f(a.y), f(p.x), f(p.y)),
            kurbo::PathEl::CurveTo(a, b, p) => {
                pb.cubic_to(f(a.x), f(a.y), f(b.x), f(b.y), f(p.x), f(p.y));
            }
            kurbo::PathEl::ClosePath => pb.close(),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use flatcraft_import::text::testing::{fixed_library, fixture_font};

    fn family(lib: &FontLibrary, name: &str) -> Family {
        lib.families_now()
            .iter()
            .find(|f| f.name == name)
            .cloned()
            .expect(name)
    }

    #[test]
    fn a_name_is_drawn_in_its_own_letters() {
        let lib = fixed_library();
        let img = render(
            &lib,
            &family(&lib, "IBM Plex Sans Hebrew"),
            16,
            28,
            400,
            Color32::BLACK,
        )
        .expect("drawn");
        assert_eq!(img.resolution()[1], 28);
        assert!(img.resolution()[0] > 100, "{:?}", img.resolution());
        assert!(img.pixels().iter().any(|p| p.a() == 255));
    }

    #[test]
    fn a_long_name_ends_with_dots() {
        let lib = fixed_library();
        let hebrew = family(&lib, "IBM Plex Sans Hebrew");
        let full = render(&lib, &hebrew, 16, 28, 400, Color32::BLACK).expect("drawn");
        let short = render(&lib, &hebrew, 16, 28, 60, Color32::BLACK).expect("drawn");
        assert!(short.resolution()[0] <= 60, "{:?}", short.resolution());
        // Ink up to its right end: the dots, not a letter cut in half.
        let ink = |img: &ColorImage, x: usize| {
            (0..img.resolution()[1]).any(|y| img.pixels()[y * img.resolution()[0] + x].a() > 0)
        };
        let last_ink = (0..short.resolution()[0])
            .rev()
            .find(|x| ink(&short, *x))
            .unwrap();
        assert!(
            last_ink + 4 >= short.resolution()[0] - 1,
            "{last_ink} of {}",
            short.resolution()[0]
        );
        // Dots are low: no ink in the top half of the last columns.
        let top = |x: usize| {
            (0..short.resolution()[1] / 2)
                .any(|y| short.pixels()[y * short.resolution()[0] + x].a() > 0)
        };
        assert!(!top(last_ink));
        assert!(full.resolution()[0] > short.resolution()[0]);
    }

    #[test]
    fn a_name_the_font_cannot_write_is_drawn_in_the_ui_font() {
        // Plex Sans Arabic has no Hebrew letters.
        let lib = FontLibrary::fixed_copies(
            fixture_font("IBMPlexSansArabic-Regular.ttf"),
            &["שלום".to_string()],
        );
        assert!(render(&lib, &family(&lib, "שלום"), 16, 28, 400, Color32::BLACK).is_none());
    }

    #[test]
    fn the_nearest_style_keeps_weight_and_italic() {
        let lib = fixed_library();
        let mono = family(&lib, "IBM Plex Mono Var");
        let mut to = FontLibrary::default_font();
        assert_eq!(
            nearest_style(&mono.styles, &to).unwrap().id.style,
            "SemiBold"
        );
        to.weight = 650;
        assert_eq!(nearest_style(&mono.styles, &to).unwrap().id.weight, 600);
        assert_eq!(shown_style(&mono).unwrap().id.style, "Regular");
    }
}
