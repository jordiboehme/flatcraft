//! A click means what the person saw when they pressed. A tab, an agent or
//! a rating may change what a panel shows between the look and the click,
//! and the first click of a double-click may put another button under the
//! pointer. Materials and the Material card of Prepare share this.
//!
//! - [`Aim`] remembers what the last frame showed, and what it showed at the
//!   press: the panel compares it with what is there at the click.
//! - [`Presses`] remembers which button the person pressed ([`Spot`]) and
//!   says whether a click is the second one of a double-click ([`Click`]).

use egui::{Context, PointerButton};

/// What the person saw in the last frame and when they pressed the mouse.
#[derive(Debug, Clone)]
pub struct Aim<T> {
    seen: Option<T>,
    aimed: Option<T>,
}

impl<T> Default for Aim<T> {
    fn default() -> Self {
        Self {
            seen: None,
            aimed: None,
        }
    }
}

impl<T: Clone> Aim<T> {
    /// Before the panel draws. A click counts for what showed at the press,
    /// not for what shows when the person lets go; a key counts for what
    /// showed last.
    pub fn follow(&mut self, ctx: &Context) {
        let held = ctx.input(|i| {
            let p = &i.pointer;
            !p.any_pressed() && (p.any_down() || p.any_released())
        });
        if !held {
            self.aimed = self.seen.clone();
        }
    }

    /// This frame showed `now`.
    pub fn showed(&mut self, now: T) {
        self.seen = Some(now);
    }

    /// What the person saw when they pressed.
    pub fn at_press(&self) -> Option<&T> {
        self.aimed.as_ref()
    }
}

/// A button whose click must mean what the person saw: its widget and what
/// it asks for.
#[derive(Debug, Clone)]
pub struct Spot<A> {
    pub id: egui::Id,
    pub ask: A,
}

/// The buttons the last frame drew, and the one the person pressed.
#[derive(Debug, Clone)]
pub struct Presses<A> {
    spots: Vec<Spot<A>>,
    pressed: Option<Spot<A>>,
}

impl<A> Default for Presses<A> {
    fn default() -> Self {
        Self {
            spots: Vec::new(),
            pressed: None,
        }
    }
}

/// What the main mouse button did in this frame.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Click {
    pub released: bool,
    pub clicked: bool,
    /// The second click of a double-click, unless the first one is in this
    /// very frame: the first one counted, and what it changed may have put
    /// another button under the pointer.
    pub again: bool,
}

impl<A: Clone> Presses<A> {
    /// Before the buttons draw. What the person pressed on is a button the
    /// last frame drew, as egui finds it (a little outside of a button
    /// counts, too).
    pub fn begin(&mut self, ctx: &Context) -> Click {
        let left = PointerButton::Primary;
        let (pressed, click) = ctx.input(|i| {
            let p = &i.pointer;
            let down = |e: &&egui::Event| {
                matches!(e, egui::Event::PointerButton { button, pressed: true, .. } if *button == left)
            };
            let again = (p.button_double_clicked(left) || p.button_triple_clicked(left))
                && i.events.iter().filter(down).count() < 2;
            let click = Click {
                released: p.primary_released(),
                clicked: p.primary_clicked(),
                again,
            };
            (p.primary_pressed(), click)
        });
        if pressed {
            let spots = &self.spots;
            let hit = |s: &egui::InteractionSnapshot| {
                spots.iter().find(|x| s.hovered.contains(&x.id)).cloned()
            };
            self.pressed = ctx.interaction_snapshot(hit);
        }
        self.spots.clear();
        click
    }

    /// The buttons this frame drew.
    pub fn drew(&mut self, spots: Vec<Spot<A>>) {
        self.spots = spots;
    }

    pub fn spots(&self) -> &[Spot<A>] {
        &self.spots
    }

    /// The button the person pressed, once.
    pub fn take(&mut self) -> Option<Spot<A>> {
        self.pressed.take()
    }
}
