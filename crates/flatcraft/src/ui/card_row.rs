//! A row of large cards that scrolls sideways (Home's samples), with an
//! arrow at each end. The page keeps the mouse wheel; a trackpad, or Shift
//! and the wheel, moves the row, and the row follows the keyboard focus.
//! While every card fits there is nothing to scroll and no arrow.

use egui::{Rect, Ui, Vec2};

use super::icons::Icon;
use super::metrics;
use super::theme::Tokens;

/// Room between two cards.
pub const GAP: f32 = metrics::SPACE_12;
/// The width a card gets when the row has the choice.
const CARD_WISH: f32 = 264.0;
/// The narrowest and the widest card.
pub const CARD_MIN: f32 = 240.0;
pub const CARD_MAX: f32 = 340.0;
/// How much of the card at the edge shows, so one sees there is more: at
/// least and at most this part of it.
const PEEK: (f32, f32) = (0.3, 0.7);

/// The names, the cards and the reasons of the two arrows.
pub const BACK: &str = "Previous samples";
pub const NEXT: &str = "Next samples";
pub const BACK_CARD: &str = "Moves this row back to the cards before these.";
pub const NEXT_CARD: &str = "Moves this row on to the next cards. With a trackpad, swipe sideways over the row. With a mouse, hold Shift and turn the wheel.";
pub const BACK_WHY: &str = "This is the start of the row. The arrow on the right shows more.";
pub const NEXT_WHY: &str = "This is the end of the row. The arrow on the left goes back.";

/// The name of an arrow of the row `title`: two rows have the same arrows.
pub fn arrow_name(arrow: &str, title: &str) -> String {
    format!("{arrow}: {title}")
}

/// How wide each of `n` cards is in a row `width` wide. When all fit they
/// share the width; else the last one that shows is cut off at the edge.
pub fn card_width(width: f32, n: usize) -> f32 {
    let n = n.max(1) as f32;
    let all = (width - (n - 1.0) * GAP) / n;
    if all >= CARD_MIN {
        return all.min(CARD_MAX).floor();
    }
    let share = |whole: f32, peek: f32| (width - whole * GAP) / (whole + peek);
    let fit = (width + GAP) / (CARD_WISH + GAP);
    let whole = fit.floor().max(1.0);
    let w = share(whole, (fit - whole).clamp(PEEK.0, PEEK.1));
    // One card less when that would make them too narrow.
    let w = if w < CARD_MIN && whole > 1.0 {
        share(whole - 1.0, PEEK.1)
    } else {
        w
    };
    w.clamp(CARD_MIN.min(width), CARD_MAX).floor()
}

/// Where an arrow moves the row: on (or back) by the cards that show
/// whole, so that a card starts at the left edge again.
fn target(offset: f32, width: f32, pitch: f32, max: f32, on: bool) -> f32 {
    let page = ((width + GAP) / pitch).floor().max(1.0);
    let first = if on {
        (offset / pitch + 0.01).floor() + page
    } else {
        (offset / pitch - 0.01).ceil() - page
    };
    (first * pitch).clamp(0.0, max)
}

/// Where an arrow sends the row. The row takes a moment to get there, and a
/// click in that time goes on from there, not from somewhere on the way.
#[derive(Clone, Copy, Default)]
struct Going {
    /// The offset it ends at.
    to: f32,
    /// When it is there at the latest, in the time of egui. `None` until the
    /// row was told, one frame after the click.
    until: Option<f64>,
}

/// Shows `n` cards of `height` in one row that fills the width. `card`
/// draws the card `i` at the size it is given, and gives back its place
/// when something in it just got the keyboard focus. The arrows sit at the
/// middle of the topmost `picture` points of the cards.
pub fn show(
    ui: &mut Ui,
    t: &Tokens,
    title: &str,
    n: usize,
    height: f32,
    picture: f32,
    mut card: impl FnMut(&mut Ui, usize, Vec2) -> Option<Rect>,
) {
    let width = ui.available_width();
    let size = Vec2::new(card_width(width, n), height);
    let pitch = size.x + GAP;
    let max = (n as f32 * pitch - GAP - width).max(0.0);
    let id = ui.make_persistent_id(("flatcraft-card-row", title));
    let now = ui.input(|i| i.time);
    let mut going: Option<Going> = ui.data_mut(|d| d.remove_temp(id));
    going = going.filter(|g| g.until.is_none_or(|until| now < until));
    let mut focused = None;
    let out = egui::ScrollArea::horizontal()
        .id_salt(id)
        .auto_shrink([false, true])
        .scroll_bar_visibility(egui::scroll_area::ScrollBarVisibility::AlwaysHidden)
        .show_viewport(ui, |ui, seen| {
            if let Some(g) = going.as_mut().filter(|g| g.until.is_none()) {
                ui.scroll_with_delta(Vec2::new(seen.left() - g.to, 0.0));
                let most = ui.style().scroll_animation.duration.max;
                g.until = Some(now + f64::from(most));
            }
            ui.horizontal(|ui| {
                ui.spacing_mut().item_spacing.x = GAP;
                for i in 0..n {
                    if let Some(rect) = card(ui, i, size) {
                        ui.scroll_to_rect(rect, None);
                        focused = Some(rect);
                    }
                }
            });
        });
    if let Some(rect) = focused {
        going = None;
        // The row takes the wish for both directions: said again for the page.
        ui.scroll_to_rect(rect, None);
    }
    if max < 1.0 {
        return;
    }
    let row = out.inner_rect;
    let offset = going.map_or(out.state.clamped_offset().x, |g| g.to.min(max));
    let y = row.top() + picture / 2.0;
    for (icon, x, name, text, why, on) in [
        (
            Icon::ChevronLeft,
            row.left(),
            BACK,
            BACK_CARD,
            BACK_WHY,
            false,
        ),
        (
            Icon::ChevronRight,
            row.right(),
            NEXT,
            NEXT_CARD,
            NEXT_WHY,
            true,
        ),
    ] {
        let left = if on { max - offset } else { offset };
        let why = (left < 1.0).then_some(why);
        let at = Rect::from_center_size(egui::pos2(x, y), Vec2::splat(metrics::ICON_BUTTON));
        if arrow(ui, t, at, icon, &arrow_name(name, title), text, why) {
            going = Some(Going {
                to: target(offset, width, pitch, max, on),
                until: None,
            });
            ui.ctx().request_repaint();
        }
    }
    if let Some(g) = going {
        ui.data_mut(|d| d.insert_temp(id, g));
    }
}

/// One arrow, true when it was clicked.
fn arrow(
    ui: &mut Ui,
    t: &Tokens,
    at: Rect,
    icon: Icon,
    name: &str,
    text: &str,
    why: Option<&str>,
) -> bool {
    // It lies on the edge of a card and covers what is under it. egui looks
    // through a dimmed button, so a click on it would open that card: this
    // takes the click, and says why the arrow is dimmed.
    let under = ui.interact(at, ui.scope_id().with(name), egui::Sense::CLICK);
    if why.is_some() {
        super::groups::card(&under, name, text, why, false);
    }
    // As round as the button, so no corner of it shows on the picture.
    let round = ui.visuals().widgets.inactive.corner_radius;
    ui.painter().rect_filled(at, round, t.panel);
    // A child of its own: the page goes on after the row, not after the arrow.
    let mut ui = ui.new_child(egui::UiBuilder::new().max_rect(at));
    super::small_icon_button(&mut ui, icon, super::IconLook::Boxed, name, text, why).clicked()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_last_card_is_cut_off_at_every_width() {
        for width in 480..=1600 {
            let width = width as f32;
            for n in 1..=10 {
                let w = card_width(width, n);
                assert!((CARD_MIN..=CARD_MAX).contains(&w), "{width}, {n}: {w}");
                let all = n as f32 * (w + GAP) - GAP;
                if all <= width {
                    continue;
                }
                // The part of the card at the right edge that shows.
                let whole = ((width + GAP) / (w + GAP)).floor();
                let shows = (width - whole * (w + GAP)) / w;
                assert!((0.2..=0.8).contains(&shows), "{width}, {n}: {shows}");
            }
        }
    }

    #[test]
    fn the_arrows_stop_with_a_card_at_the_left_edge() {
        let (width, pitch, max) = (1000.0, 280.0, 1788.0);
        let on = |x| target(x, width, pitch, max, true);
        let back = |x| target(x, width, pitch, max, false);
        assert_eq!(on(0.0), 840.0);
        assert_eq!(on(840.0), 1680.0);
        assert_eq!(on(1680.0), max);
        assert_eq!(back(max), 1120.0);
        assert_eq!(back(1120.0), 280.0);
        assert_eq!(back(280.0), 0.0);
        // From between two cards.
        assert_eq!(on(100.0), 840.0);
        assert_eq!(back(900.0), 280.0);
    }
}
