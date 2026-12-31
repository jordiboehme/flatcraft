//! The one dialog every FlatCraft question uses: a round badge on the
//! left (warning, info or error), the title as a short question or
//! statement, a × at the top right, one or two plain sentences, and a
//! footer under a line with a secondary (often destructive) action on the
//! left and Cancel plus the primary action on the right.
//!
//! Keys: Enter runs the primary action (Cancel when there is none),
//! Escape and the × cancel, and Cmd+D (Ctrl+D elsewhere) runs the
//! secondary action when the dialog says so ("Don't Save"). Escape never
//! runs anything destructive. At most one answer comes back per frame: a
//! button that has the keyboard focus wins over Enter. A dialog with a
//! safe default ([`Dialog::safe_default`]) answers Enter with Cancel, and
//! its primary action takes a click; a dialog that opens by itself can
//! ignore clicks and keys for a moment ([`Dialog::quiet`]), and a press
//! that began in it when it ends later ([`Held`]). The start
//! check can let Tab reach its primary button anyway, when the person
//! asked for it ([`Dialog::keyboard_primary`]).
//!
//! Error dialogs start their title with "Great Scott!", unless the error
//! is a problem on the machine (a stopped cut, a failed write to the
//! plotter): there the title stays plain, because the person may need to
//! act fast.

use std::collections::HashSet;

use crate::ui::metrics;
use egui::{Color32, Key, Modifiers, RichText, Ui};

use super::groups::card;
use super::icons::{self, Icon};
use super::settings::set_name;
use super::theme::Tokens;

/// The prefix of an error dialog's title.
pub const GREAT_SCOTT: &str = "Great Scott!";
/// The accessible name of the × at the top right.
pub const CLOSE_NAME: &str = "Close dialog";

/// The badge, and what kind of dialog it is.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Info,
    Warning,
    /// Something went wrong in FlatCraft or with a file.
    Error,
    /// Something went wrong on the machine (the plotter, a cut). The title
    /// stays plain.
    MachineError,
}

impl Kind {
    /// The badge's accessible name.
    pub fn badge_name(self) -> &'static str {
        match self {
            Kind::Info => "Info",
            Kind::Warning => "Warning",
            Kind::Error | Kind::MachineError => "Error",
        }
    }

    fn icon(self) -> Icon {
        match self {
            Kind::Info => Icon::Info,
            Kind::Warning => Icon::Warning,
            Kind::Error | Kind::MachineError => Icon::Error,
        }
    }

    fn color(self, t: &Tokens) -> Color32 {
        match self {
            Kind::Info => t.accent_layout,
            Kind::Warning => t.warn,
            Kind::Error | Kind::MachineError => t.danger,
        }
    }
}

/// The answer to a dialog.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Answer {
    Primary,
    Secondary,
    Cancel,
}

/// What a dialog shows.
#[derive(Debug, Clone, PartialEq)]
pub struct Dialog {
    /// Keeps the dialog's state apart from other dialogs.
    pub id: &'static str,
    /// What this question is about (a document id), so two questions with
    /// the same title (two documents with the same name) never share
    /// their key state.
    pub subject: u64,
    pub kind: Kind,
    pub title: String,
    /// One or two plain sentences, one line each.
    pub body: Vec<String>,
    /// The action on the left of the footer, if any.
    pub secondary: Option<String>,
    /// Cmd+D (Ctrl+D) runs the secondary action ("Don't Save").
    pub secondary_key: bool,
    /// The action on the right, in the accent colour.
    pub primary: Option<String>,
    /// Why the primary action cannot run now (a Rename needs a name):
    /// the button is dimmed and its card says this. `None`: it can run.
    pub primary_blocked: Option<String>,
    pub cancel: String,
    /// What the primary button does, for its hover card.
    pub primary_hint: String,
    /// What the secondary button does, for its hover card.
    pub secondary_hint: String,
    /// Why the secondary action cannot run yet: the button is dimmed and
    /// its card says this. `None`: it can run.
    pub secondary_blocked: Option<String>,
    /// What Cancel does, for its hover card.
    pub cancel_hint: String,
    /// Enter answers Cancel, never the primary action, and the primary
    /// button cannot take the keyboard focus: it needs a click. For an
    /// action that must never run by accident (the start check, before a
    /// knife moves). An Enter that ends typing in a text field (the field
    /// had the focus at the start of the frame) is no answer at all.
    /// Escape still cancels.
    pub safe_default: bool,
    /// Clicks and keys are ignored in this frame: a dialog that opened by
    /// itself a moment ago is not answered by a click or key meant for
    /// something else. A press that began while it was quiet does not
    /// count after it either.
    pub quiet: bool,
    /// With [`Dialog::safe_default`]: the primary button takes the keyboard
    /// focus after all (Tab reaches it) and Enter or Space presses it.
    /// Enter and Escape on their own still cancel. A key press counts only
    /// when it is a fresh press (never the auto-repeat of a held key), the
    /// dialog is armed, the button had the focus in the frame before, no
    /// key moved the focus in this frame (Tab, Shift+Tab, an arrow) and the
    /// question did not just change, so Tab and Enter arriving together
    /// never run it; while the dialog is quiet the
    /// button lets go of the focus. The person's choice
    /// ("Reach the start button with the keyboard").
    pub keyboard_primary: bool,
    /// A marker dot before the title, in this colour: a step's pause card
    /// shows the step's colour. The title stays in the text colour.
    pub title_marker: Option<egui::Color32>,
    /// `(reason, line)`: while the primary action is blocked for `reason`,
    /// `line` says so under the footer's buttons (its card gives `reason`).
    pub blocked_line: Option<(String, String)>,
    /// How wide the dialog is: [`WIDTH`], less for a short form, more for a
    /// list with a picture beside it.
    pub width: f32,
    /// The round badge stands at the left. A window to pick from has none: it
    /// is no question about something that happened.
    pub badge: bool,
}

/// The layer of the dialog `id` (see [`Dialog::id`]).
pub fn layer_of(id: &'static str) -> egui::LayerId {
    egui::LayerId::new(
        egui::Order::Foreground,
        egui::Id::unique(("flatcraft-dialog", id)),
    )
}

/// The card of Cancel when the dialog says nothing else.
pub const CANCEL_HINT: &str = "Closes this question without doing anything.";

impl Dialog {
    /// A dialog with a title and its body, a Cancel button and nothing
    /// else yet.
    pub fn new(id: &'static str, kind: Kind, title: impl Into<String>) -> Self {
        let title = title.into();
        Self {
            id,
            subject: 0,
            kind,
            title: Self::titled(kind, &title),
            body: Vec::new(),
            secondary: None,
            secondary_key: false,
            primary: None,
            primary_blocked: None,
            cancel: "Cancel".into(),
            primary_hint: String::new(),
            secondary_hint: String::new(),
            secondary_blocked: None,
            cancel_hint: CANCEL_HINT.into(),
            safe_default: false,
            quiet: false,
            keyboard_primary: false,
            title_marker: None,
            blocked_line: None,
            width: WIDTH,
            badge: true,
        }
    }

    /// Leaves the badge out (see [`Dialog::badge`]).
    pub fn without_badge(mut self) -> Self {
        self.badge = false;
        self
    }

    /// Says `line` under the buttons while the primary action is blocked
    /// for `reason` (see [`Dialog::blocked_line`]).
    pub fn blocked_line(mut self, reason: impl Into<String>, line: impl Into<String>) -> Self {
        self.blocked_line = Some((reason.into(), line.into()));
        self
    }

    /// Puts a dot of `colour` before the title (see
    /// [`Dialog::title_marker`]).
    pub fn title_marker(mut self, colour: Option<egui::Color32>) -> Self {
        self.title_marker = colour;
        self
    }

    /// The title a dialog of `kind` shows for `title`: an error in
    /// FlatCraft or with a file starts with "Great Scott!", a problem on
    /// the machine never does.
    pub fn titled(kind: Kind, title: &str) -> String {
        match kind {
            Kind::Error if !title.starts_with(GREAT_SCOTT) => format!("{GREAT_SCOTT} {title}"),
            _ => title.to_string(),
        }
    }

    /// What the question is about (see [`Dialog::subject`]).
    pub fn about(mut self, subject: u64) -> Self {
        self.subject = subject;
        self
    }

    pub fn body(mut self, line: impl Into<String>) -> Self {
        self.body.push(line.into());
        self
    }

    pub fn primary(mut self, label: impl Into<String>) -> Self {
        self.primary = Some(label.into());
        self
    }

    /// Dims the primary action with this reason (`None` lets it run).
    pub fn primary_blocked(mut self, why: Option<impl Into<String>>) -> Self {
        self.primary_blocked = why.map(Into::into);
        self
    }

    /// What the primary button does, for its hover card.
    pub fn primary_hint(mut self, hint: impl Into<String>) -> Self {
        self.primary_hint = hint.into();
        self
    }

    /// What the secondary button does, for its hover card.
    pub fn secondary_hint(mut self, hint: impl Into<String>) -> Self {
        self.secondary_hint = hint.into();
        self
    }

    /// Dims the secondary action with `why` in its card (`None`: it can
    /// run).
    pub fn secondary_blocked(mut self, why: Option<String>) -> Self {
        self.secondary_blocked = why;
        self
    }

    /// What Cancel does, for its hover card.
    pub fn cancel_hint(mut self, hint: impl Into<String>) -> Self {
        self.cancel_hint = hint.into();
        self
    }

    /// The left action. With `key`, Cmd+D (Ctrl+D) runs it.
    pub fn secondary(mut self, label: impl Into<String>, key: bool) -> Self {
        self.secondary = Some(label.into());
        self.secondary_key = key;
        self
    }

    /// Enter answers Cancel and the primary action needs a click (see
    /// [`Dialog::safe_default`]).
    pub fn safe_default(mut self) -> Self {
        self.safe_default = true;
        self
    }

    /// Lets Tab reach the primary button of a safe-default dialog (see
    /// [`Dialog::keyboard_primary`]).
    pub fn keyboard_primary(mut self, on: bool) -> Self {
        self.keyboard_primary = on;
        self
    }

    /// Ignores clicks and keys in this frame (see [`Dialog::quiet`]).
    pub fn quiet(mut self, quiet: bool) -> Self {
        self.quiet = quiet;
        self
    }

    pub fn cancel(mut self, label: impl Into<String>) -> Self {
        self.cancel = label.into();
        self
    }

    /// Shows the dialog with `content` under the body (a name field, say)
    /// and returns the answer of this frame, if any.
    pub fn show(
        &self,
        ctx: &egui::Context,
        t: &Tokens,
        content: impl FnOnce(&mut Ui),
    ) -> Option<Answer> {
        self.show_with(ctx, t, |ui| {
            content(ui);
            self.primary_blocked.clone()
        })
    }

    /// Like [`Self::show`], with `content` returning why the primary
    /// action cannot run (`None` when it can), read after it drew (a name
    /// field typed this frame). The dimmed button's card gives the reason.
    pub fn show_with(
        &self,
        ctx: &egui::Context,
        t: &Tokens,
        content: impl FnOnce(&mut Ui) -> Option<String>,
    ) -> Option<Answer> {
        // A text field that had the keyboard at the start of this frame
        // takes an Enter for itself: it ends the typing (see
        // [`Dialog::safe_default`]). Read before the field draws, which
        // gives up the focus on Enter.
        let typing = ctx.text_edit_focused();
        // Keys count only once every key that was down when this question
        // appeared is up again: a key still held (or repeating) from the
        // answer before never answers this one.
        let armed_id =
            egui::Id::unique(("flatcraft-dialog-armed", self.id, self.subject, &self.title));
        // A dialog that was not shown in the frame before appears anew
        // (opened again after Not now): it arms again, and no focus is
        // kept from its last showing.
        let shown_id = egui::Id::unique(("flatcraft-dialog-shown", self.id));
        let pass = ctx.cumulative_pass_nr();
        let shown_before: Option<u64> = ctx.data(|d| d.get_temp(shown_id));
        let reappears = shown_before.is_none_or(|p| p + 1 < pass);
        ctx.data_mut(|d| d.insert_temp(shown_id, pass));
        let held_id = egui::Id::unique(("flatcraft-dialog-held", self.id));
        if reappears {
            ctx.data_mut(|d| {
                d.remove::<bool>(armed_id);
                d.remove::<Held>(held_id);
            });
        }
        let mut held: Held = ctx.data(|d| d.get_temp(held_id)).unwrap_or_default();
        // Too soon: what came in was meant for something else.
        let too_soon = self.quiet || held.ends(ctx);
        held.follow(ctx, self.quiet);
        ctx.data_mut(|d| d.insert_temp(held_id, held));
        let armed = ctx.data(|d| d.get_temp::<bool>(armed_id)).unwrap_or(false);
        let keys_up = ctx.input(|i| i.keys_down.is_empty());
        if !armed && keys_up {
            ctx.data_mut(|d| d.insert_temp(armed_id, true));
        }
        // The previous question's arming is gone once another title shows.
        let last_id = egui::Id::unique(("flatcraft-dialog-last", self.id));
        let last: Option<egui::Id> = ctx.data(|d| d.get_temp(last_id));
        // Another question than in the frame before: a focus the primary
        // button had belongs to the old one.
        let new_question = last != Some(armed_id) || reappears;
        if new_question {
            if let Some(old) = last {
                ctx.data_mut(|d| d.remove::<bool>(old));
            }
            ctx.data_mut(|d| d.insert_temp(last_id, armed_id));
        }
        let mut primary_blocked = self.primary_blocked.clone();
        let mut clicked: Option<Answer> = None;
        let frame = egui::Frame::new()
            .fill(t.panel)
            .stroke(egui::Stroke::new(1.0, t.border))
            .corner_radius(t.ribbon_radius * 3)
            .inner_margin(0);
        let modal = egui::Modal::new(layer_of(self.id).id)
            .frame(frame)
            .show(ctx, |ui| {
                ui.set_width(self.width);
                egui::Frame::new()
                    .inner_margin(egui::Margin::same(PAD as i8))
                    .show(ui, |ui| {
                        ui.horizontal_top(|ui| {
                            let mut room = self.width - 2.0 * PAD;
                            if self.badge {
                                badge(ui, self.kind, t);
                                ui.add_space(metrics::SPACE_12);
                                room -= BADGE + metrics::SPACE_12;
                            }
                            ui.vertical(|ui| {
                                ui.set_width(room);
                                // The title leaves room at the right for the ×.
                                ui.scope(|ui| {
                                    ui.set_max_width(
                                        ui.available_width()
                                            - metrics::CLOSE_BUTTON
                                            - metrics::SPACE_4,
                                    );
                                    let label = egui::Label::new(
                                        RichText::new(&self.title)
                                            .font(metrics::title())
                                            .color(t.text),
                                    )
                                    .wrap();
                                    match self.title_marker {
                                        Some(colour) => {
                                            ui.horizontal_top(|ui| {
                                                let h = metrics::line_height(ui, &metrics::title());
                                                let (slot, _) = ui.allocate_exact_size(
                                                    egui::vec2(metrics::MARKER_W, h),
                                                    egui::Sense::hover(),
                                                );
                                                ui.painter().circle_filled(
                                                    slot.center(),
                                                    metrics::MARKER_W / 2.0,
                                                    colour,
                                                );
                                                ui.add(label);
                                            });
                                        }
                                        None => {
                                            ui.add(label);
                                        }
                                    }
                                });
                                ui.add_space(metrics::SPACE_4);
                                for line in &self.body {
                                    ui.add(
                                        egui::Label::new(RichText::new(line).color(t.text_dim))
                                            .wrap(),
                                    );
                                }
                                primary_blocked = content(ui);
                            });
                        });
                    });
                // The × at the top right, over the content.
                let max = ui.min_rect();
                let x_rect = egui::Rect::from_center_size(
                    egui::pos2(
                        max.right() - metrics::CLOSE_INSET - metrics::CLOSE_BUTTON / 2.0,
                        max.top() + metrics::CLOSE_INSET + metrics::CLOSE_BUTTON / 2.0,
                    ),
                    egui::Vec2::splat(metrics::CLOSE_BUTTON),
                );
                let x = ui.place(
                    x_rect,
                    egui::Button::image(
                        icon_image(ui, Icon::Close, metrics::ICON_COMPACT, t.text_dim)
                            .alt_text(CLOSE_NAME),
                    )
                    .frame_when_inactive(false),
                );
                set_name(ui, &x, CLOSE_NAME);
                card(
                    &x,
                    CLOSE_NAME,
                    &format!("Closes this question, like {}.", self.cancel),
                    None,
                    false,
                );
                if x.clicked() {
                    clicked = Some(Answer::Cancel);
                }
                // The footer under a line.
                let line_y = ui.cursor().top();
                let footer_bg = ui.painter().add(egui::Shape::Noop);
                let footer = egui::Frame::new()
                    .inner_margin(egui::Margin::symmetric(PAD as i8, metrics::SPACE_12 as i8))
                    .show(ui, |ui| {
                        ui.set_width(self.width - 2.0 * PAD);
                        let (left, right) = egui::Sides::new().show(
                            ui,
                            |ui| {
                                let label = self.secondary.as_ref()?;
                                let color = if self.kind == Kind::Info {
                                    t.text
                                } else {
                                    t.danger
                                };
                                let b = egui::Button::new(RichText::new(label).color(color));
                                let r = ui.add_enabled(self.secondary_blocked.is_none(), b);
                                card(
                                    &r,
                                    label,
                                    &self.secondary_hint,
                                    self.secondary_blocked.as_deref(),
                                    false,
                                );
                                r.clicked().then_some(Answer::Secondary)
                            },
                            |ui| {
                                let mut out = None;
                                // The accent fill with a text that keeps
                                // its contrast in both themes.
                                let (fill, ink) = t.prepare_button();
                                // Right to left: the primary action is last.
                                let primary = self.primary.as_ref();
                                if let Some(label) = primary {
                                    let started = if self.safe_default {
                                        let g = StartGuard {
                                            keyboard: self.keyboard_primary,
                                            armed,
                                            quiet: self.quiet,
                                            new_question,
                                        };
                                        start_button(
                                            ui,
                                            label,
                                            None,
                                            &self.primary_hint,
                                            primary_blocked.as_deref(),
                                            g,
                                            t,
                                        )
                                    } else {
                                        let b = egui::Button::new(
                                            RichText::new(label).color(ink).strong(),
                                        )
                                        .fill(fill);
                                        let r = ui.add_enabled(primary_blocked.is_none(), b);
                                        card(
                                            &r,
                                            label,
                                            &self.primary_hint,
                                            primary_blocked.as_deref(),
                                            false,
                                        );
                                        r.clicked()
                                    };
                                    if started {
                                        out = Some(Answer::Primary);
                                    }
                                }
                                let cancel = if primary.is_none() {
                                    // Cancel is the default answer then.
                                    egui::Button::new(
                                        RichText::new(&self.cancel).color(ink).strong(),
                                    )
                                    .fill(fill)
                                } else {
                                    egui::Button::new(&self.cancel)
                                };
                                let r = ui.add(cancel);
                                card(&r, &self.cancel, &self.cancel_hint, None, false);
                                if r.clicked() {
                                    out = Some(Answer::Cancel);
                                }
                                out
                            },
                        );
                        if let Some(a) = left.or(right) {
                            clicked = Some(a);
                        }
                        // Why the primary action waits, under the buttons.
                        let note = self.blocked_line.as_ref().filter(|(reason, _)| {
                            primary_blocked.as_deref() == Some(reason.as_str())
                        });
                        if let Some((reason, line)) = note {
                            ui.add_space(metrics::SPACE_4);
                            ui.with_layout(egui::Layout::right_to_left(egui::Align::Min), |ui| {
                                let r = ui.add(
                                    egui::Label::new(
                                        RichText::new(line)
                                            .font(metrics::secondary())
                                            .color(t.text_dim),
                                    )
                                    .wrap()
                                    .sense(egui::Sense::hover()),
                                );
                                let title = self.primary.as_deref().unwrap_or(&self.cancel);
                                card(&r, title, reason, None, false);
                            });
                        }
                    });
                // The footer's band across the whole dialog, under a line;
                // the bottom corners follow the dialog's.
                let band = egui::Rect::from_x_y_ranges(
                    max.x_range(),
                    line_y..=footer.response.rect.bottom(),
                );
                let r = t.ribbon_radius * 3;
                ui.painter().set(
                    footer_bg,
                    egui::Shape::rect_filled(
                        band,
                        egui::CornerRadius {
                            nw: 0,
                            ne: 0,
                            sw: r,
                            se: r,
                        },
                        t.rail,
                    ),
                );
                ui.painter()
                    .hline(max.x_range(), line_y, egui::Stroke::new(1.0, t.border));
            });
        if too_soon {
            return None;
        }
        if clicked.is_some() {
            return clicked;
        }
        // A click outside is Cancel, like the ×.
        if modal.backdrop_response.clicked() {
            return Some(Answer::Cancel);
        }
        // Keys only for the dialog on top, and only once armed.
        if !armed || !modal.is_top_modal {
            return None;
        }
        // Cmd+D (Ctrl+D): only a fresh press, never a repeat of a held key.
        let key_d = self.secondary.is_some()
            && self.secondary_key
            && ctx.input_mut(|i| take_fresh_press(i, Modifiers::COMMAND, Key::D));
        if key_d {
            return Some(Answer::Secondary);
        }
        // Escape: Cancel. Never the destructive action.
        if ctx.input_mut(|i| i.consume_key(Modifiers::NONE, Key::Escape)) {
            return Some(Answer::Cancel);
        }
        let enter = ctx.input(|i| i.key_pressed(Key::Enter));
        if enter && self.safe_default && typing {
            // The Enter that ends typing in a field is no answer here.
            return None;
        }
        if enter {
            return match &self.primary {
                _ if self.safe_default => Some(Answer::Cancel),
                Some(_) if primary_blocked.is_none() => Some(Answer::Primary),
                Some(_) => None,
                None => Some(Answer::Cancel),
            };
        }
        None
    }
}

/// What the person pressed while a question was quiet and holds since: it
/// was meant for something else, so it does not count when it ends or
/// repeats after that moment either. The mouse and the keys are judged
/// apart: a held key takes no click away.
#[derive(Debug, Clone, Default)]
pub(crate) struct Held {
    pointer: bool,
    /// Of [`Self::ANSWERS`].
    keys: HashSet<Key>,
}

impl Held {
    /// The keys that answer a question. (Cmd+D takes no repeat anyway, see
    /// [`take_fresh_press`].)
    const ANSWERS: [Key; 3] = [Key::Enter, Key::Space, Key::Escape];

    /// True in the frame a held press of the mouse ends. Ask it before
    /// [`Self::follow`].
    pub(crate) fn ends(&self, ctx: &egui::Context) -> bool {
        self.pointer && ctx.input(|i| i.pointer.any_released())
    }

    /// Once a frame, before the buttons draw: takes the repeats of the held
    /// keys out of this frame, so they press nothing, and lets go of what
    /// is up again. In the quiet moment (`quiet`) everything that is down
    /// belongs to it.
    pub(crate) fn follow(&mut self, ctx: &egui::Context, quiet: bool) {
        ctx.input_mut(|i| {
            if quiet {
                self.pointer = i.pointer.any_down();
                self.keys = Self::ANSWERS.into();
                self.keys.retain(|k| i.keys_down.contains(k));
                return;
            }
            // Up and down again in one frame is a new press.
            self.pointer &= i.pointer.any_down() && !i.pointer.any_released();
            i.events.retain(|e| {
                !matches!(e, egui::Event::Key { key, pressed: true, repeat: true, .. }
                    if self.keys.contains(key))
            });
            self.keys.retain(|k| i.keys_down.contains(k));
        });
    }
}

/// What keeps a key press from starting by accident (see [`start_button`]).
pub(crate) struct StartGuard {
    /// The person asked for it: Tab reaches the button and Enter or Space
    /// presses it (see [`Dialog::keyboard_primary`]).
    pub keyboard: bool,
    /// Every key that was down when the question appeared is up again.
    pub armed: bool,
    /// The question opened by itself a moment ago: the button lets go of
    /// the focus.
    pub quiet: bool,
    /// Another question than in the frame before: a focus the button had
    /// belongs to the old one.
    pub new_question: bool,
}

/// The filled start button (`about`: what it starts, for a screen reader): a click starts; with `keyboard`, a focused button takes Enter or Space
/// only as a fresh press, focused last frame, with no focus move this frame, past `quiet`, same question.
pub(crate) fn start_button(
    ui: &mut Ui,
    label: &str,
    about: Option<&str>,
    hint: &str,
    blocked: Option<&str>,
    g: StartGuard,
    t: &Tokens,
) -> bool {
    let ctx = ui.ctx().clone();
    // The accent fill with a text that keeps its contrast in both themes.
    let (fill, ink) = t.prepare_button();
    let mut b = egui::Button::new(RichText::new(label).color(ink).strong()).fill(fill);
    if !g.keyboard {
        // Never focusable: Tab never reaches it, so Enter or Space cannot
        // run it. It takes a click.
        b = b.sense(egui::Sense::CLICK);
    }
    let r = ui.add_enabled(blocked.is_none(), b);
    if let Some(about) = about {
        ctx.accesskit_node_builder(r.id, |node| node.set_description(about));
    }
    // A key press on it counts only when it is a fresh press (no
    // auto-repeat of a held key), the question is armed, the button had
    // the focus before this frame, no key moved the focus now (Tab,
    // Shift+Tab, the arrows) and the question is the one it had focus in.
    let ignored = g.keyboard && {
        let keys = key_presses(&ctx);
        let had = ctx.memory(|m| m.had_focus_last_frame(r.id));
        keys.enter_or_space && !(keys.fresh && g.armed && had && !keys.moved && !g.new_question)
    };
    if g.keyboard && (g.quiet || g.new_question) {
        // Not reached during the quiet moment, nor kept from the question
        // before.
        ctx.memory_mut(|m| m.surrender_focus(r.id));
    }
    card(&r, label, hint, blocked, false);
    r.clicked() && !ignored
}

/// The key presses of this frame that matter to a focused primary button.
struct KeyPresses {
    /// Enter or Space came in, a fresh press or an auto-repeat.
    enter_or_space: bool,
    /// One of them was a fresh press, not an auto-repeat.
    fresh: bool,
    /// A key that moves the focus came in: Tab (with or without Shift) or
    /// an arrow.
    moved: bool,
}

fn key_presses(ctx: &egui::Context) -> KeyPresses {
    ctx.input(|i| {
        let mut k = KeyPresses {
            enter_or_space: false,
            fresh: false,
            moved: false,
        };
        for e in &i.events {
            if let egui::Event::Key {
                key,
                pressed: true,
                repeat,
                ..
            } = e
            {
                match key {
                    Key::Enter | Key::Space => {
                        k.enter_or_space = true;
                        k.fresh |= !repeat;
                    }
                    Key::Tab | Key::ArrowUp | Key::ArrowDown | Key::ArrowLeft | Key::ArrowRight => {
                        k.moved = true;
                    }
                    _ => {}
                }
            }
        }
        k
    })
}

/// Takes a press of `key` with `modifiers` that is not a key repeat out of
/// this frame's events. Repeats of it are taken out too, and ignored.
fn take_fresh_press(i: &mut egui::InputState, modifiers: Modifiers, key: Key) -> bool {
    let mut fresh = false;
    i.events.retain(|e| match e {
        egui::Event::Key {
            key: k,
            pressed: true,
            repeat,
            modifiers: m,
            ..
        } if *k == key && m.matches_logically(modifiers) => {
            fresh |= !repeat;
            false
        }
        _ => true,
    });
    fresh
}

/// Width of every dialog.
const WIDTH: f32 = 440.0;
/// Room inside the dialog's edge.
const PAD: f32 = metrics::WINDOW_PAD;
/// Size of the round badge.
const BADGE: f32 = 36.0;

fn icon_image(ui: &Ui, icon: Icon, size: f32, tint: Color32) -> egui::Image<'static> {
    let tex = icons::texture_colored(ui.ctx(), icon, size, tint);
    egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(size),
    ))
}

/// The round badge: a tinted circle with the kind's icon in its colour.
fn badge(ui: &mut Ui, kind: Kind, t: &Tokens) {
    let (rect, resp) = ui.allocate_exact_size(egui::Vec2::splat(BADGE), egui::Sense::hover());
    resp.widget_info(|| {
        egui::WidgetInfo::labeled(egui::accesskit::Role::Image, true, kind.badge_name())
    });
    let color = kind.color(t);
    ui.painter()
        .circle_filled(rect.center(), BADGE / 2.0, color.gamma_multiply(0.18));
    let icon = egui::Rect::from_center_size(rect.center(), egui::Vec2::splat(20.0));
    icon_image(ui, kind.icon(), 20.0, color).paint_at(ui, icon);
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn errors_say_great_scott_but_machine_errors_never_do() {
        let d = Dialog::new("t", Kind::Error, "The file could not be opened.");
        assert_eq!(d.title, "Great Scott! The file could not be opened.");
        // Never twice.
        assert_eq!(
            Dialog::titled(Kind::Error, "Great Scott! It broke."),
            "Great Scott! It broke."
        );
        for title in ["The cut stopped", "The plotter did not take the job"] {
            let d = Dialog::new("t", Kind::MachineError, title);
            assert_eq!(d.title, title);
            assert!(!d.title.contains(GREAT_SCOTT));
        }
        for kind in [Kind::Info, Kind::Warning] {
            assert_eq!(Dialog::titled(kind, "Save changes?"), "Save changes?");
        }
    }
}
