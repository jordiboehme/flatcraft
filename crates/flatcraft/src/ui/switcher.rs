//! The workspace switcher: a narrow tile left of the ribbon, as tall as the
//! ribbon block. Its popup lists the workspaces, one row each.

use egui::accesskit::Role;
use egui::{
    Align2, Color32, CornerRadius, FocusDirection, Id, Key, Modifiers, Rect, Sense, Ui, Vec2,
    WidgetInfo,
};

use super::icons::{self, Icon};
use super::theme::Tokens;
use super::{Action, FlatCraftApp, Workspace, frame, groups, help, metrics};

/// The workspaces the popup offers, in the order of the table.
pub fn choices() -> impl Iterator<Item = Workspace> {
    frame::WORKSPACES
        .iter()
        .filter(|r| r.in_switcher)
        .map(|r| r.workspace)
}

// The tile's layout values live in `metrics`.
pub use super::metrics::TILE_HEIGHT;
use super::metrics::TILE_PAD;
/// The width of the rows of the list.
const LIST_WIDTH: f32 = 380.0;
/// The height of one row of the list.
///
/// Six rows, the heading and the footer fit under the tile in the smallest
/// window ([`super::MIN_WINDOW`]); in a lower one the rows scroll.
const ROW_HEIGHT: f32 = 56.0;

/// The room of the line over the footer.
const SEPARATOR: f32 = 6.0;

/// The workspace keys, in the switcher's card: in the order of
/// [`frame::WORKSPACES`], each with the key of its "Show ..." row in
/// [`help::SHORTCUTS`]. A workspace without such a row is left out.
pub fn keys() -> String {
    let keys: Vec<String> = frame::WORKSPACES
        .iter()
        .filter_map(|r| {
            let what = format!("Show {}", r.name);
            let key = help::SHORTCUTS.iter().find(|s| s.what == what)?.key()?;
            Some(format!("Cmd+{} {}", key.name(), r.name))
        })
        .collect();
    format!(
        "Keys: {} (Ctrl instead of Cmd on Windows and Linux).",
        keys.join(", ")
    )
}

/// The one sentence of what a workspace is for.
pub fn purpose(w: Workspace) -> &'static str {
    frame::row(w).purpose
}

/// What a workspace holds: its ribbon tabs or its bar's groups, joined
/// with dots.
pub fn holds(w: Workspace) -> String {
    frame::row(w).toolbar.group_names().join(" \u{b7} ")
}

/// What a screen reader says about a workspace's row besides its name:
/// what it is for, after what waits there (`marker` > 0).
fn row_description(w: Workspace, marker: usize) -> String {
    if marker > 0 {
        format!("{}. {}", marker_line(marker), purpose(w))
    } else {
        purpose(w).to_string()
    }
}

/// What a workspace's marker says in its row of the list: how many
/// things wait for the person there.
pub fn marker_line(n: usize) -> String {
    if n == 1 {
        "1 waits for you".to_string()
    } else {
        format!("{n} wait for you")
    }
}

/// The hover card of a workspace's marker: how many wait there, what
/// counts, and the way there.
pub fn marker_card(w: Workspace, n: usize) -> String {
    format!(
        "{} in {}. A job at its start check or waiting for a folder, a paused job, or a machine with a mark counts. Pick {} to see them and go on.",
        marker_line(n),
        w.name(),
        w.name(),
    )
}

/// The note under the list.
pub const FOOTER: &str = "Layout, Prepare and Materials work on the open document. Jobs follows your machines, and the Journal remembers every job.";

/// The ribbon row: the switcher, then the workspace's tools
/// ([`frame::toolbar`]).
pub fn ribbon(ui: &mut Ui, cx: &mut frame::FrameCx<'_>) {
    let t = cx.app.tokens;
    egui::Panel::top("flatcraft-ribbon")
        .frame(egui::Frame::new().fill(t.rail).inner_margin(egui::Margin {
            left: metrics::SPACE_8 as i8,
            right: metrics::SPACE_8 as i8,
            top: (metrics::SPACE_4) as i8,
            bottom: (metrics::SPACE_4) as i8,
        }))
        .show_separator_line(false)
        .show(ui, |ui| {
            ui.horizontal_top(|ui| {
                switcher(ui, cx.app, cx.actions);
                frame::toolbar(ui, cx);
            });
        });
}

/// The first line of Home's band.
pub const HOME_BAND_TITLE: &str = "Ready when you are";
/// Its second line: the quickest ways in.
pub const HOME_BAND_LINE: &str = "Drop an SVG, a PDF, an image or a project anywhere on the window to get going. Cmd+2 goes to Layout, Cmd+3 to Prepare (Ctrl on Windows and Linux).";
/// Its card.
pub const HOME_BAND_CARD: &str = "Home is where projects start: a new one, a recent one or a sample, below. A design dropped on the window is imported into the open document, a dropped project opens. The keys switch workspaces from anywhere.";

/// Home's band, beside the workspace tile where Layout has its ribbon
/// and Prepare its bar: a panel as tall as the tile with the quickest ways in.
pub(crate) fn home_band(ui: &mut Ui, t: &Tokens) {
    let mut full = ui.available_rect_before_wrap();
    full.set_height(metrics::TILE_HEIGHT);
    let r = ui.allocate_rect(full, egui::Sense::hover());
    ui.painter().rect(
        full,
        t.ribbon_radius,
        t.panel,
        egui::Stroke::new(metrics::HAIRLINE, t.border),
        egui::StrokeKind::Inside,
    );
    let inner = full.shrink(metrics::SPACE_16);
    ui.scope_builder(
        egui::UiBuilder::new()
            .max_rect(inner)
            .layout(egui::Layout::top_down(egui::Align::Min)),
        |ui| {
            ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
            ui.label(egui::RichText::new(HOME_BAND_TITLE).font(metrics::heading()));
            ui.add(
                egui::Label::new(
                    egui::RichText::new(HOME_BAND_LINE)
                        .font(metrics::secondary())
                        .color(t.text_dim),
                )
                .wrap(),
            );
        },
    );
    groups::card(&r, HOME_BAND_TITLE, HOME_BAND_CARD, None, false);
}

fn switcher(ui: &mut Ui, app: &FlatCraftApp, actions: &mut Vec<Action>) {
    let t = app.tokens;
    let current = app.ui.workspace;
    // What waits in each workspace; the tile counts the other ones.
    let markers: Vec<(Workspace, usize)> = frame::WORKSPACES
        .iter()
        .filter(|r| r.in_switcher)
        .map(|r| (r.workspace, (r.marker)(app)))
        .collect();
    let elsewhere: Vec<(Workspace, usize)> = markers
        .iter()
        .copied()
        .filter(|(w, n)| *w != current && *n > 0)
        .collect();
    let badge: usize = elsewhere.iter().map(|(_, n)| n).sum();
    let resp = tile(ui, &t, current, badge);
    let keys = keys();
    let mut hint = match current {
        Workspace::Home => {
            format!("You are on Home. Pick Layout or Prepare to start working. {keys}")
        }
        w => format!(
            "You are in {}. Click to pick another workspace. {keys}",
            w.name()
        ),
    };
    for (w, n) in &elsewhere {
        hint.push_str(&format!(" {}", marker_card(*w, *n)));
    }
    groups::card(&resp, "Workspace", &hint, None, false);
    resp.widget_info(|| WidgetInfo::labeled(Role::Button, true, "Workspace"));

    list(ui, &t, &resp, current, &markers, actions);
}

/// The open list between two frames.
#[derive(Clone, Copy)]
struct ListState {
    /// The row with the mark and the focus.
    cursor: usize,
    /// The tile had the focus when the list opened.
    from_tile: bool,
}

/// The popup under the tile `tile`: the heading, one row per workspace and
/// the footer. The rows scroll when the window is too low for all of them.
///
/// The marked row has egui's focus, so there is one mark and a screen
/// reader follows it: Down and Tab go to the next row, Up and Shift+Tab to
/// the one before.
fn list(
    ui: &mut Ui,
    t: &Tokens,
    tile: &egui::Response,
    current: Workspace,
    markers: &[(Workspace, usize)],
    actions: &mut Vec<Action>,
) {
    let state_id = Id::unique("flatcraft-workspace-cursor");
    let choices: Vec<Workspace> = choices().collect();
    let row_id = |w: Workspace| state_id.with(w.name());
    let step = ROW_HEIGHT + metrics::SPACE_4;
    let window_bottom = ui.ctx().content_rect().bottom();
    let mut picked = None;
    let mut by_key = false;
    // A click on the scroll bar is no pick: only a pick closes the list.
    let popup =
        egui::Popup::menu(tile).close_behavior(egui::PopupCloseBehavior::CloseOnClickOutside);
    let open = popup.show(|ui| {
        ui.set_width(LIST_WIDTH);
        ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
        let content_top = ui.cursor().top();
        ui.label(
            egui::RichText::new("WORKSPACE")
                .font(metrics::caption())
                .color(t.text_dim),
        );
        let heading_height = ui.cursor().top() - content_top;
        let margin = egui::Frame::popup(ui.style()).total_margin();
        // The first frame only opens: the Enter that opened the list must
        // not also pick from it.
        let state = ui.data(|d| d.get_temp::<ListState>(state_id));
        let fresh = state.is_none();
        let mut state = state.unwrap_or_else(|| {
            // Start on the row under the pointer, else on the current one.
            // The menu's own place is not settled in this frame, so count
            // from the tile.
            let top =
                tile.rect.left_bottom() + egui::vec2(margin.left, margin.top + heading_height);
            let pointer = ui.input(|i| i.pointer.hover_pos());
            let cursor = (0..choices.len())
                .find(|i| {
                    let r = Rect::from_min_size(
                        egui::pos2(top.x, top.y + *i as f32 * step),
                        Vec2::new(LIST_WIDTH, ROW_HEIGHT),
                    );
                    pointer.is_some_and(|p| r.contains(p))
                })
                .or_else(|| choices.iter().position(|w| *w == current))
                .unwrap_or(0);
            ListState {
                cursor,
                from_tile: tile.has_focus(),
            }
        });
        let focused = ui.memory(|m| m.focused());
        if fresh && let Some(id) = focused {
            // The list takes the keys in the next frame.
            ui.memory_mut(|m| m.surrender_focus(id));
        }
        let on_row = choices.iter().position(|w| focused == Some(row_id(*w)));
        // A dialog over the list, or a field clicked beside it, has the keys.
        let active = !fresh
            && (on_row.is_some() || focused.is_none_or(|id| id == tile.id))
            && ui.memory(|m| m.allows_interaction(ui.layer_id()));
        let mut scroll = false;
        if active {
            // A screen reader may have moved the focus to a row.
            state.cursor = on_row.unwrap_or(state.cursor);
            let (next, back, enter) = ui.input_mut(|i| {
                let down = i.consume_key(Modifiers::NONE, Key::ArrowDown);
                let up = i.consume_key(Modifiers::NONE, Key::ArrowUp);
                // Shift+Tab first: a key without modifiers matches it too.
                let shift_tab = i.consume_key(Modifiers::SHIFT, Key::Tab);
                let tab = i.consume_key(Modifiers::NONE, Key::Tab);
                let enter = i.consume_key(Modifiers::NONE, Key::Enter);
                (down || tab, up || shift_tab, enter)
            });
            if next {
                state.cursor = (state.cursor + 1).min(choices.len() - 1);
            }
            if back {
                state.cursor = state.cursor.saturating_sub(1);
            }
            if enter {
                picked = Some(choices[state.cursor]);
                by_key = true;
            }
            let id = row_id(choices[state.cursor]);
            // Also when the mark stays on its row (Up on the first one): the
            // scroll bar may have moved it out of view.
            scroll = focused != Some(id) || next || back;
            ui.memory_mut(|m| {
                // These keys are the list's: egui does not move the focus too.
                m.move_focus(FocusDirection::None);
                if focused != Some(id) {
                    m.request_focus(id);
                }
            });
        }
        // The rows get what the heading, the footer and the menu's margins
        // leave of the room between the tile and the window's bottom.
        let footer = egui::RichText::new(FOOTER)
            .font(metrics::small())
            .color(t.text_dim);
        let footer_height = ui.fonts_mut(|f| {
            f.layout(
                FOOTER.to_owned(),
                metrics::small(),
                t.text_dim,
                ui.available_width(),
            )
            .size()
            .y
        });
        let below = 2.0 * metrics::SPACE_4 + metrics::SPACE_2 + SEPARATOR + footer_height;
        let room = window_bottom
            - tile.rect.bottom()
            - heading_height
            - below
            - margin.sum().y
            - metrics::SPACE_8;
        let mut rows = egui::ScrollArea::vertical()
            .id_salt("flatcraft-workspace-rows")
            .max_height(room.max(ROW_HEIGHT))
            .min_scrolled_height(ROW_HEIGHT);
        if fresh {
            rows = rows.vertical_scroll_offset(0.0);
        }
        // The bar shows without a pointer on it: it tells that there is more.
        let bar = &mut ui.spacing_mut().scroll;
        bar.dormant_handle_opacity = bar.interact_handle_opacity;
        rows.show(ui, |ui| {
            for (i, w) in choices.iter().copied().enumerate() {
                let marker = markers.iter().find(|(m, _)| *m == w).map_or(0, |(_, n)| *n);
                let marked = i == state.cursor;
                let r = row(ui, t, w, row_id(w), w == current, marked, marker);
                r.widget_info(|| WidgetInfo::selected(Role::Button, true, w == current, w.name()));
                ui.ctx().accesskit_node_builder(r.id, |node| {
                    node.set_description(row_description(w, marker));
                });
                if marked && scroll {
                    r.scroll_to_me_animation(None, egui::style::ScrollAnimation::none());
                }
                if marker > 0 {
                    groups::card(
                        &r,
                        &marker_line(marker),
                        &marker_card(w, marker),
                        None,
                        false,
                    );
                }
                // The mark follows the pointer, not a pointer that rests
                // while the keys move the mark.
                let moved = ui.input(|i| {
                    i.pointer.delta() != Vec2::ZERO || i.smooth_scroll_delta != Vec2::ZERO
                });
                if active && r.hovered() && moved && state.cursor != i {
                    state.cursor = i;
                    r.request_focus();
                }
                if r.clicked() {
                    picked = Some(w);
                    by_key |= !r.clicked_by(egui::PointerButton::Primary);
                }
            }
        });
        ui.add_space(metrics::SPACE_2);
        ui.add(egui::Separator::default().spacing(SEPARATOR));
        ui.add(egui::Label::new(footer).wrap());
        ui.data_mut(|d| d.insert_temp(state_id, state));
        if picked.is_some() {
            ui.close();
        }
        state
    });
    let Some(open) = open else {
        ui.data_mut(|d| d.remove::<ListState>(state_id));
        return;
    };
    let escape = picked.is_none() && ui.input(|i| i.key_pressed(Key::Escape));
    if let Some(w) = picked {
        actions.push(Action::SetWorkspace(w));
    } else if !escape {
        return;
    }
    // Back to where the keys were. When the mouse opened the list or picked
    // from it, nothing has the focus: the tile would take the keys from the
    // canvas.
    if (by_key || escape) && open.inner.from_tile {
        tile.request_focus();
    } else {
        ui.memory_mut(|m| m.surrender_focus(row_id(choices[open.inner.cursor])));
    }
}

/// The width of the tile for the workspace `w`: its widest line and the
/// padding, nothing more.
///
/// The foot is drawn in the footers' Small style now, but the width is
/// still measured with the 10.5 pt "Workspace" it had before: a narrower
/// tile would move every group of the ribbon and the Prepare bar to the left.
/// Change it only together with the ribbon's look.
pub fn tile_width(ui: &Ui, w: Workspace) -> f32 {
    let name = ui.fonts_mut(|f| {
        f.layout_no_wrap(w.name().to_owned(), metrics::heading(), Color32::WHITE)
            .size()
            .x
    });
    let sub = ui.fonts_mut(|f| {
        f.layout_no_wrap(
            "Workspace".to_owned(),
            egui::FontId::proportional(10.5),
            Color32::WHITE,
        )
        .size()
        .x
    });
    (name.max(sub + 14.0)).ceil() + 2.0 * TILE_PAD
}

/// The top of the tile's bottom line ("Workspace" and its chevron) in a
/// tile whose top is `top`: on the baseline of the group footers beside
/// it ("Files", "Edit" in Layout, "Machine", "Material" in Prepare). The
/// Prepare bar has no tab row but taller groups, so its footers sit on the
/// same line ([`metrics::CUT_ROW`]).
pub fn bottom_line_top(ui: &Ui, top: f32) -> f32 {
    let footer = top
        + metrics::TAB_ROW
        + metrics::RIBBON_PAD.y
        + metrics::BIG_HEIGHT
        + metrics::GROUP_GAP
        + metrics::GROUP_FOOTER / 2.0;
    groups::footer_text_top(ui, footer)
}

/// The closed switcher: a colour bar on top, the icon and the name in the
/// middle, and "Workspace" with a chevron at the foot, on the line of the
/// group footers beside it and drawn like them. `badge` > 0: an amber
/// badge with that count at the top right, what waits in the other
/// workspaces.
fn tile(ui: &mut Ui, t: &Tokens, w: Workspace, badge: usize) -> egui::Response {
    let size = Vec2::new(tile_width(ui, w), TILE_HEIGHT);
    let (rect, resp) = ui.allocate_exact_size(size, Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let accent = w.accent(t);
    let radius = t.ribbon_radius;
    let lit = resp.hovered() || resp.has_focus();
    let fill = if resp.hovered() { t.surface } else { t.panel };
    let painter = ui.painter();
    painter.rect(
        rect,
        radius,
        fill,
        egui::Stroke::new(1.0, t.border),
        egui::StrokeKind::Inside,
    );
    // The colour bar on top.
    let bar = 3.0;
    painter.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(rect.width(), bar)),
        CornerRadius {
            nw: radius,
            ne: radius,
            sw: 0,
            se: 0,
        },
        accent,
    );
    // The foot, like a group footer: Small text and a chevron, weak until
    // hovered.
    let colour = if lit {
        ui.style().interact(&resp).text_color()
    } else {
        ui.visuals().weak_text_color()
    };
    let galley = ui.painter().layout_no_wrap(
        "Workspace".to_owned(),
        egui::TextStyle::Small.resolve(ui.style()),
        colour,
    );
    let sub_y = bottom_line_top(ui, rect.top());
    // The icon and the name, centred in the room above the foot.
    let icon_size = metrics::ICON_BIG;
    let gap = 5.0;
    let name = ui
        .painter()
        .layout_no_wrap(w.name().to_owned(), metrics::heading(), t.text);
    let content = icon_size + gap + name.size().y;
    let top = rect.top() + bar + (sub_y - rect.top() - bar - content) / 2.0;
    let tex = icons::texture_colored(ui.ctx(), w.icon(), icon_size, accent);
    let painter = ui.painter();
    painter.image(
        tex.id(),
        Rect::from_center_size(
            egui::pos2(rect.center().x, top + icon_size / 2.0),
            Vec2::splat(icon_size),
        ),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    let name_y = top + icon_size + gap;
    painter.galley(
        egui::pos2(rect.center().x - name.size().x / 2.0, name_y),
        name,
        t.text,
    );
    let chevron = metrics::ICON_SMALL;
    let total = galley.size().x + 2.0 + chevron;
    let x0 = rect.center().x - total / 2.0;
    let line_h = galley.size().y;
    let text_w = galley.size().x;
    painter.galley(egui::pos2(x0, sub_y), galley, colour);
    groups::image(ui, Icon::ChevronDown, chevron).paint_at(
        ui,
        Rect::from_center_size(
            egui::pos2(x0 + text_w + 2.0 + chevron / 2.0, sub_y + line_h / 2.0),
            Vec2::splat(chevron),
        ),
    );
    if badge > 0 {
        amber_badge(ui, t, rect, bar, badge);
    }
    resp
}

/// The amber count at the top right of the tile `rect`, under its colour
/// bar of height `bar`: a pill in the warning colour, its number in the
/// warning text colour.
fn amber_badge(ui: &Ui, t: &Tokens, rect: Rect, bar: f32, n: usize) {
    let painter = ui.painter();
    let text = painter.layout_no_wrap(n.to_string(), metrics::caption(), t.warn_text);
    let pad = Vec2::new(metrics::SPACE_4, 1.0);
    let size = Vec2::new(
        (text.size().x + 2.0 * pad.x).max(text.size().y + 2.0 * pad.y),
        text.size().y + 2.0 * pad.y,
    );
    let b = Rect::from_min_size(
        egui::pos2(
            rect.right() - metrics::SPACE_4 - size.x,
            rect.top() + bar + metrics::SPACE_4,
        ),
        size,
    );
    let round = (size.y / 2.0) as u8;
    painter.rect(
        b,
        round,
        t.warn.gamma_multiply(0.2),
        egui::Stroke::new(metrics::HAIRLINE, t.warn),
        egui::StrokeKind::Inside,
    );
    let at = b.center() - text.size() / 2.0;
    painter.galley(at, text, t.warn_text);
}

/// One row of the list: a colour bar, the icon in a tile, the name with a
/// badge when it is the current one, what it is for and what it holds.
/// `marker` > 0: [`marker_line`] in amber at the right of the name's line.
fn row(
    ui: &mut Ui,
    t: &Tokens,
    w: Workspace,
    id: Id,
    current: bool,
    cursor: bool,
    marker: usize,
) -> egui::Response {
    let (_, rect) = ui.allocate_space(Vec2::new(LIST_WIDTH, ROW_HEIGHT));
    let resp = ui.interact(rect, id, Sense::click());
    if !ui.is_rect_visible(rect) {
        return resp;
    }
    let accent = w.accent(t);
    let r = t.radius;
    let fill = if cursor {
        t.surface
    } else if current {
        accent.gamma_multiply(0.08)
    } else {
        Color32::TRANSPARENT
    };
    let painter = ui.painter();
    painter.rect_filled(rect, r, fill);
    if cursor {
        painter.rect_stroke(
            rect,
            r,
            egui::Stroke::new(1.0, accent),
            egui::StrokeKind::Inside,
        );
    }
    painter.rect_filled(
        Rect::from_min_size(rect.min, Vec2::new(4.0, rect.height())),
        CornerRadius {
            nw: r,
            sw: r,
            ne: 0,
            se: 0,
        },
        accent,
    );
    let tile_rect = Rect::from_min_size(
        egui::pos2(rect.left() + 16.0, rect.center().y - 18.0),
        Vec2::splat(36.0),
    );
    painter.rect_filled(tile_rect, r, accent.gamma_multiply(0.18));
    let tex = icons::texture_colored(ui.ctx(), w.icon(), 22.0, accent);
    let painter = ui.painter();
    painter.image(
        tex.id(),
        Rect::from_center_size(tile_rect.center(), Vec2::splat(22.0)),
        Rect::from_min_max(egui::pos2(0.0, 0.0), egui::pos2(1.0, 1.0)),
        Color32::WHITE,
    );
    let x = tile_rect.right() + 12.0;
    let name = painter.text(
        egui::pos2(x, rect.top() + 5.0),
        Align2::LEFT_TOP,
        w.name(),
        metrics::heading(),
        t.text,
    );
    if current {
        // Text in the workspace's ink, the fill in its accent.
        let ink = w.ink(t);
        let badge = painter.layout_no_wrap("Current".to_owned(), metrics::caption(), ink);
        let pad = Vec2::new(6.0, 1.0);
        let b = Rect::from_min_size(
            egui::pos2(
                name.right() + 8.0,
                name.center().y - badge.size().y / 2.0 - pad.y,
            ),
            badge.size() + 2.0 * pad,
        );
        painter.rect_filled(b, r, accent.gamma_multiply(0.2));
        painter.galley(b.min + pad, badge, ink);
    }
    if marker > 0 {
        painter.text(
            egui::pos2(rect.right() - 12.0, name.center().y),
            Align2::RIGHT_CENTER,
            marker_line(marker),
            metrics::secondary(),
            t.warn_text,
        );
    }
    painter.text(
        egui::pos2(x, rect.top() + 22.0),
        Align2::LEFT_TOP,
        purpose(w),
        metrics::secondary(),
        t.text,
    );
    painter.text(
        egui::pos2(x, rect.top() + 38.0),
        Align2::LEFT_TOP,
        holds(w),
        metrics::small(),
        t.text_dim,
    );
    resp
}
