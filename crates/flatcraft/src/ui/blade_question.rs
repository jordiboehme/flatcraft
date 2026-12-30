//! The card "Which blade is in your ...?", in the Plan panel of Prepare and
//! on the Machine tab of Machines. The engine decides whether it shows
//! ([`flatcraft_engine::session::Session::blade_question`]); it asks once,
//! and nothing changes without a click. No registry command leads here.

use egui::{Align, Layout, RichText, Ui, vec2};
use flatcraft_core::numexpr::{Field, Kind as NumKind};
use flatcraft_engine::jobs::{FrozenJob, JobId};
use flatcraft_engine::machine_tools::{
    ANSWERED, BladeQuestion, BladeSet, PickedBlade, blade_name, checked_offset,
};
use flatcraft_engine::machines::{self, MachineId, MachineKind};

use super::inspector::blocks::{self, HIDE_TIP_TARGET};
use super::settings::set_name;
use super::theme::Tokens;
use super::toasts::ToastAction;
use super::{FlatCraftApp, Toast, groups, lock, metrics};

// ---------------------------------------------------------------- texts

/// The text of the card.
pub const WHY_IT_MATTERS: &str = "The tip of a blade trails a little behind its middle, and how far depends on the blade. With the wrong value small circles do not close.";
pub const ANOTHER: &str = "Another one...";
pub const ANOTHER_CARD: &str = "For a blade you know by its maker and name, one with another angle, or when you know its offset. Opens the list of blades in Machines.";
pub const UNKNOWN: &str = "I don't know";
pub const UNKNOWN_CARD: &str = "Puts this question away and changes nothing. The angle stands on the packet of the blade. Or cut a small circle: when its start and end meet, the offset fits.";
/// The X of the card.
pub const PUT_AWAY: &str = "Put this question away";
pub const PUT_AWAY_CARD: &str =
    "Puts this question away and changes nothing. \"Show all hints\" in Settings brings it back.";
/// The notice after both.
pub const PUT_AWAY_NOTE: &str =
    "Nothing changed. \"Show all hints\" in Settings brings the question back.";
pub const ASK_AGAIN_CARD: &str = "Shows the question about the blade again.";
/// The card of the Undo after an answer.
pub const BACK_CARD: &str =
    "Gives the blade back the offset it had before, and shows the question again.";

/// Under a value of the blade files: what is printed on the packet wins.
pub const PACKET: &str = "Does the packet name another offset? Then take that one.";
/// The same after 60 degrees, where the values differ most.
pub const THICK: &str = "Blades for thick material often have 0.5 mm.";
/// The button beside the Undo of an answer.
pub const CHANGE: &str = "Change...";
pub const CHANGE_CARD: &str = "Opens the blade in Machines, where you type another offset.";

/// The button of the notice of a written file.
pub const SET_BLADE: &str = "Set the blade...";
pub const SET_BLADE_CARD: &str = "Opens the list of blades in Machines, where you pick yours or type its offset. The file you wrote stays as it is.";

/// "Change..." when that blade was removed since.
pub const BLADE_GONE: &str = "That blade is not in the list of tools any more.";

/// The field for an offset no blade file names.
pub const OFFSET: &str = "Offset (mm)";
pub const OFFSET_CARD: &str = "How far the tip of the blade trails behind its middle, in millimetres. The maker calls it offset or blade offset.";
pub const SET: &str = "Set";
pub const SET_CARD: &str =
    "Gives the blade in this machine its angle and the offset you typed. The notice has an Undo.";
pub const BACK: &str = "Back";
pub const BACK_BUTTON_CARD: &str = "Goes back to the question. Nothing is stored.";
pub const TYPE_FIRST: &str = "Type the offset first.";

/// The row in Settings that turns the question off.
pub const HINT_LABEL: &str = "Which blade is in the machine";
pub const HINT_CARD: &str = "Asks once per machine which blade is in it, where FlatCraft steers the blade itself. Off: it never asks.";

pub fn title(machine: &str) -> String {
    format!("Which blade is in your {machine}?")
}

/// "45°"
pub fn angle_label(angle_deg: f64) -> String {
    format!("{angle_deg}°")
}

/// The card of the button of an angle.
pub fn angle_card(q: &BladeQuestion, angle_deg: f64) -> String {
    match q.named(angle_deg) {
        Some(offset) => format!(
            "Sets the offset of the blade in this machine to {} mm. The notice has an Undo.",
            mm(offset)
        ),
        None => format!(
            "FlatCraft knows no offset for a {angle_deg}° blade on this plotter. It asks you for the value next."
        ),
    }
}

/// The text of the card when no blade file names an offset.
pub fn where_to_find(angle_deg: f64) -> String {
    format!(
        "FlatCraft knows no offset for a {angle_deg}° blade on this plotter. You find it on the packet of the blade or on the page of its maker."
    )
}

/// The notice after an answer.
pub fn set_note(set: &BladeSet) -> String {
    let blade = match (&set.named, set.angle_deg) {
        (Some(name), _) => name.clone(),
        (None, angle) => blade_name(angle.unwrap_or_default()),
    };
    format!("Set to {} mm for a {blade}.", mm(set.offset_mm))
}

/// What stands below it: nothing for an offset the person typed, since they
/// have just looked it up.
pub fn set_detail(set: &BladeSet) -> Option<String> {
    if set.typed {
        None
    } else if set.named.is_none() && set.angle_deg == Some(60.0) {
        Some(format!("{PACKET}\n{THICK}"))
    } else {
        Some(PACKET.into())
    }
}

/// The line in the notice of the written file that closed the question.
pub fn file_line(offset_mm: f64) -> String {
    format!(
        "Made with the blade offset of the preset, {} mm. Another blade may need another offset.",
        mm(offset_mm)
    )
}

fn mm(v: f64) -> String {
    super::machines::tools::millimetres(v)
}

// ---------------------------------------------------------------- the card

/// What the person clicked.
#[derive(Debug, Clone, PartialEq)]
pub enum Answer {
    /// The blade has this angle, and the offset typed for it, if any.
    Angle(f64, Option<f64>),
    /// "Another one..."
    Another,
    /// "I don't know", or the X.
    Leave,
}

/// The offset being typed, in egui's memory: the card is the same in
/// Prepare and in Machines.
#[derive(Debug, Clone, Default, PartialEq)]
struct Typing {
    machine: String,
    angle_deg: f64,
    text: String,
    error: Option<String>,
    /// Give the field the keys in the next frame.
    focus: bool,
}

fn typing_id() -> egui::Id {
    egui::Id::unique("flatcraft-blade-question")
}

fn typing(ctx: &egui::Context, q: &BladeQuestion) -> Option<Typing> {
    let typed = ctx
        .data(|d| d.get_temp::<Typing>(typing_id()))
        .filter(|t| t.machine == q.machine.0)?;
    // The machine has another preset now, whose blade file knows the offset.
    if q.named(typed.angle_deg).is_some() {
        keep(ctx, None);
        return None;
    }
    Some(typed)
}

fn keep(ctx: &egui::Context, typing: Option<Typing>) {
    ctx.data_mut(|d| match typing {
        Some(t) => {
            d.insert_temp(typing_id(), t);
        }
        None => {
            d.remove::<Typing>(typing_id());
        }
    });
    ctx.request_repaint();
}

/// Draws the card. `why` dims what changes the blade: a job is being cut.
pub(crate) fn show(
    ui: &mut Ui,
    t: &Tokens,
    q: &BladeQuestion,
    why: Option<&str>,
) -> Option<Answer> {
    let mut answer = None;
    egui::Frame::new()
        .fill(t.surface)
        .stroke(egui::Stroke::new(metrics::HAIRLINE, t.border))
        .corner_radius(t.radius)
        .inner_margin(egui::Margin::same(metrics::CARD_PAD as i8))
        .show(ui, |ui| {
            ui.set_width(ui.available_width());
            ui.spacing_mut().item_spacing.y = metrics::SPACE_4;
            if head(ui, t, &q.name) {
                answer = Some(Answer::Leave);
            }
            let asked = match typing(ui.ctx(), q) {
                Some(typed) => type_offset(ui, t, typed, why),
                None => pick(ui, t, q, why),
            };
            answer = answer.take().or(asked);
        });
    if answer.is_some() {
        keep(ui.ctx(), None);
    }
    answer
}

/// The title, over several lines when the machine has a long name, and the
/// X level with its first line.
fn head(ui: &mut Ui, t: &Tokens, machine: &str) -> bool {
    let width = ui.available_width();
    let x_and_gap = HIDE_TIP_TARGET + metrics::SPACE_4;
    ui.allocate_ui_with_layout(
        vec2(width, HIDE_TIP_TARGET),
        Layout::right_to_left(Align::Min),
        |ui| {
            ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
            let left = blocks::x_button(ui, t, PUT_AWAY, PUT_AWAY_CARD, None);
            let line = metrics::line_height(ui, &metrics::section_title());
            ui.allocate_ui_with_layout(
                vec2(width - x_and_gap, HIDE_TIP_TARGET),
                Layout::top_down(Align::Min),
                |ui| {
                    ui.add_space(((HIDE_TIP_TARGET - line) / 2.0).max(0.0));
                    let text = RichText::new(title(machine))
                        .font(metrics::section_title())
                        .color(t.text);
                    ui.add(egui::Label::new(text).wrap());
                },
            );
            left
        },
    )
    .inner
}

fn text(ui: &mut Ui, t: &Tokens, text: &str) {
    ui.add(egui::Label::new(RichText::new(text).color(t.text)).wrap());
}

/// The buttons and the field of the card, in as many lines as they need.
fn controls(ui: &mut Ui, add: impl FnOnce(&mut Ui)) {
    ui.scope(|ui| {
        // The row is as tall as its controls from the start, so the label
        // stands on the middle of the field.
        ui.spacing_mut().interact_size.y = metrics::CONTROL;
        ui.horizontal_wrapped(|ui| {
            ui.spacing_mut().item_spacing = vec2(metrics::SPACE_4, metrics::SPACE_4);
            add(ui);
        });
    });
}

fn button(ui: &mut Ui, label: &str, card: &str, why: Option<&str>) -> bool {
    add_button(ui, egui::Button::new(label), label, card, why)
}

fn add_button(
    ui: &mut Ui,
    button: egui::Button<'_>,
    label: &str,
    card: &str,
    why: Option<&str>,
) -> bool {
    let r = ui.add_enabled(why.is_none(), button);
    groups::card(&r, label, card, why, false);
    r.clicked()
}

/// The question with its four answers. The angle somebody said already is
/// marked: one click gives the blade the offset for it.
fn pick(ui: &mut Ui, t: &Tokens, q: &BladeQuestion, why: Option<&str>) -> Option<Answer> {
    text(ui, t, WHY_IT_MATTERS);
    let mut answer = None;
    controls(ui, |ui| {
        for angle in [45.0, 60.0] {
            let label = angle_label(angle);
            let mut b = egui::Button::new(&label);
            if q.angle_deg == Some(angle) {
                b = b.selected(true);
            }
            if add_button(ui, b, &label, &angle_card(q, angle), why) {
                if q.named(angle).is_some() {
                    answer = Some(Answer::Angle(angle, None));
                } else {
                    let asks = Typing {
                        machine: q.machine.0.clone(),
                        angle_deg: angle,
                        focus: true,
                        ..Typing::default()
                    };
                    keep(ui.ctx(), Some(asks));
                }
            }
        }
        if button(ui, ANOTHER, ANOTHER_CARD, why) {
            answer = Some(Answer::Another);
        }
        if button(ui, UNKNOWN, UNKNOWN_CARD, None) {
            answer = Some(Answer::Leave);
        }
    });
    answer
}

/// The offset of a blade no file knows.
fn type_offset(ui: &mut Ui, t: &Tokens, mut typed: Typing, why: Option<&str>) -> Option<Answer> {
    let before = typed.clone();
    text(ui, t, &where_to_find(typed.angle_deg));
    let mut send = false;
    let mut back = false;
    controls(ui, |ui| {
        let r = ui.label(OFFSET);
        groups::card(&r, OFFSET, OFFSET_CARD, None, false);
        let r = ui.add_enabled(
            why.is_none(),
            egui::TextEdit::singleline(&mut typed.text).desired_width(metrics::BUTTON_MIN_W),
        );
        set_name(ui, &r, OFFSET);
        groups::card(&r, OFFSET, OFFSET_CARD, why, false);
        if std::mem::take(&mut typed.focus) {
            r.request_focus();
        }
        if r.changed() {
            typed.error = None;
        }
        send = r.lost_focus() && ui.input(|i| i.key_pressed(egui::Key::Enter));
        let empty = typed.text.trim().is_empty().then_some(TYPE_FIRST);
        send |= button(ui, SET, SET_CARD, why.or(empty));
        back = button(ui, BACK, BACK_BUTTON_CARD, None);
    });
    if let Some(e) = &typed.error {
        ui.add(egui::Label::new(RichText::new(e).color(t.warn_text)).wrap());
    }
    if back {
        keep(ui.ctx(), None);
        return None;
    }
    if send {
        let value = Field::new(NumKind::Length)
            .eval(&typed.text, None)
            .map_err(|e| e.message)
            .and_then(checked_offset);
        match value {
            Ok(mm) => return Some(Answer::Angle(typed.angle_deg, Some(mm))),
            Err(e) => {
                typed.error = Some(e);
                typed.focus = true;
            }
        }
    }
    if typed != before {
        keep(ui.ctx(), Some(typed));
    }
    None
}

// ---------------------------------------------------------------- app

impl FlatCraftApp {
    /// Does what the person answered about `machine`. Never call it while
    /// holding the session lock.
    pub(crate) fn answer_blade(&mut self, machine: &MachineId, answer: Answer) {
        match answer {
            Answer::Angle(angle, typed) => {
                let done = lock(&self.session).answer_blade(machine, angle, typed);
                self.say_blade(machine, done);
            }
            Answer::Another => {
                self.open_blade(machine);
            }
            Answer::Leave => {
                let done = lock(&self.session).leave_blade_question(machine);
                match done {
                    Ok(()) => {
                        let undo = ToastAction::AskBlade {
                            machine: machine.clone(),
                        };
                        self.ui.toasts.retain(|t| t.action.as_ref() != Some(&undo));
                        self.toast(Toast::info(PUT_AWAY_NOTE).with_action(undo));
                    }
                    Err(why) => self.toast(Toast::error(why)),
                }
            }
        }
    }

    /// The blade in `machine` was picked from the list of blades.
    pub(crate) fn pick_blade(&mut self, machine: &MachineId, picked: &PickedBlade) {
        let done = lock(&self.session).pick_blade(machine, picked);
        self.say_blade(machine, done);
    }

    pub(crate) fn say_blade(&mut self, machine: &MachineId, done: Result<BladeSet, String>) {
        match done {
            Ok(set) => {
                let mut note = Toast::success(set_note(&set));
                if let Some(detail) = set_detail(&set) {
                    note = note.with_detail(detail);
                }
                self.toast(note.with_action(ToastAction::BladeBack {
                    machine: machine.clone(),
                    set: Box::new(set),
                }));
            }
            Err(why) if why == ANSWERED => self.toast(Toast::info(why)),
            Err(why) => self.toast(Toast::error(why)),
        }
    }

    /// Opens the list of blades for the one in `machine`, in Machines. False when it could
    /// not be put on the list; a notice says why.
    fn open_blade(&mut self, machine: &MachineId) -> bool {
        let listed = lock(&self.session).list_the_blade(machine);
        match listed {
            Ok(tool) => {
                self.show_blades(machine, tool);
                true
            }
            Err(why) => {
                self.toast(Toast::error(why));
                false
            }
        }
    }

    /// "Set the blade..." on the notice `toast` of a written file.
    pub(crate) fn pick_blade_of(&mut self, toast: u64, machine: &MachineId) {
        if self.open_blade(machine) {
            self.ui.toasts.retain(|t| t.id != toast);
        }
    }

    /// The Undo of an answer, from the notice `toast`. A refusal keeps the
    /// answer, and the notice stays until it is closed.
    pub(crate) fn take_blade_back(&mut self, toast: u64, machine: &MachineId, set: &BladeSet) {
        let done = lock(&self.session).take_blade_back(machine, set);
        self.close_or_say(toast, done);
    }

    /// "Change..." on the notice `toast` of an answer: opens the field of
    /// that blade. The notice goes, since its value may not be true any more.
    pub(crate) fn change_blade(&mut self, toast: u64, machine: &MachineId, tool: String) {
        self.ui.toasts.retain(|t| t.id != toast);
        let there = {
            let s = lock(&self.session);
            let m = s.machines.get(machine);
            m.is_some_and(|m| m.tool(&tool).is_some())
        };
        if there {
            self.show_blade(machine, tool);
        } else {
            self.toast(Toast::info(BLADE_GONE));
        }
    }

    /// The Undo of "I don't know" and of the X.
    pub(crate) fn ask_blade_again(&mut self, toast: u64, machine: &MachineId) {
        let done = lock(&self.session).ask_blade_again(machine);
        self.close_or_say(toast, done);
    }

    fn close_or_say(&mut self, toast: u64, done: Result<(), String>) {
        match done {
            Ok(()) => self.ui.toasts.retain(|t| t.id != toast),
            Err(why) => self.toast(Toast::error(why)),
        }
    }

    /// The person's `job` was done. A written file has no start check, so
    /// here it counts as an answer when the question is open for its blade.
    /// See [`Self::saved_passed_by`].
    pub(crate) fn file_passed_by(&mut self, job: JobId) -> Option<(String, ToastAction)> {
        let runner = std::sync::Arc::clone(&lock(&self.session).jobs);
        let job = runner.frozen(job)?;
        if machines::kind(&job.profile) != MachineKind::File {
            return None;
        }
        self.saved_passed_by(&job)
    }

    /// `job` was written into a file, by File Output or "Save as file...".
    /// With the question open for its blade its notice says so with the line
    /// this returns ([`file_line`]), and has the button that leads to the
    /// blade.
    pub(crate) fn saved_passed_by(&mut self, job: &FrozenJob) -> Option<(String, ToastAction)> {
        let offset_mm = lock(&self.session).unknown_offset_of_job(job)?;
        self.blade_passed_by(&job.machine);
        let machine = job.machine.clone();
        Some((file_line(offset_mm), ToastAction::PickBlade { machine }))
    }

    /// A job of `machine` was started with the question open: that is an
    /// answer too.
    pub(crate) fn blade_passed_by(&mut self, machine: &MachineId) {
        let done = lock(&self.session).leave_blade_question(machine);
        if let Err(why) = done {
            self.toast(Toast::error(why));
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::sync::{Arc, Mutex};
    use std::time::{Duration, Instant};

    use flatcraft_device::link::fake::FakeFinder;
    use flatcraft_device::{PlotterProfile, ProfileStore, Transport, TransportError};
    use flatcraft_engine::jobs::runner::OutputFolder;
    use flatcraft_engine::jobs::state::{CheckReason, JobState};
    use flatcraft_engine::jobs::{JobRunner, TransportFactory};
    use flatcraft_engine::machines::Machine;
    use flatcraft_engine::prefs::Preferences;
    use flatcraft_engine::session::{Origin, Session};
    use flatcraft_engine::unlocked;
    use serde_json::json;

    use super::*;
    use crate::ui::Workspace;

    const JINKA: &str = "jinka-xl-pro-721";
    const RECT: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="200mm" height="200mm" viewBox="0 0 200 200"><rect x="20" y="20" width="40" height="30"/></svg>"#;

    /// Opens no plotter.
    struct Nothing;

    impl TransportFactory for Nothing {
        fn open(
            &self,
            _: &Machine,
            _: &PlotterProfile,
            _: Option<OutputFolder>,
            _: f64,
        ) -> Result<Box<dyn Transport + Send>, TransportError> {
            Err(TransportError::NotAvailable("no plotter".into()))
        }

        fn profile_now(&self, _: &MachineId) -> Option<PlotterProfile> {
            ProfileStore::system().plotter(JINKA).ok()
        }
    }

    fn app(dir: &Path) -> (FlatCraftApp, Arc<JobRunner>, MachineId) {
        let text = format!(
            "[[machine]]\nid = \"m-0000000000000721\"\nname = \"Garage\"\nprofile_id = \"{JINKA}\"\n"
        );
        std::fs::write(dir.join(machines::FILE_NAME), text).unwrap();
        let mut session = Session::with_finder(
            ProfileStore::load(&dir.join("profiles")).unwrap(),
            Preferences::default(),
            true,
            dir.into(),
            Arc::new(FakeFinder::new(Vec::new())),
        );
        session.use_transports(Box::new(Nothing));
        for (command, params) in [
            ("job.set_plotter", json!({ "id": JINKA })),
            ("object.import_svg", json!({ "name": "rect", "svg": RECT })),
        ] {
            session.execute(command, params, Origin::User).unwrap();
        }
        let step = session.doc().document.job.steps[0].id;
        let values = json!({ "id": step, "speed": 5, "force": 10, "passes": 1 });
        session.execute("steps.set", values, Origin::User).unwrap();
        let runner = Arc::clone(&session.jobs);
        let now = Instant::now();
        let session = Arc::new(Mutex::new(session));
        let app = FlatCraftApp::new(&egui::Context::default(), session, dir.into())
            .with_clock(move || now);
        (app, runner, MachineId("m-0000000000000721".into()))
    }

    /// A save can end and start its job while Jobs is not shown: whether the
    /// question is open is asked at that start.
    #[test]
    fn a_start_away_from_jobs_counts_as_an_answer() {
        let dir = tempfile::tempdir().unwrap();
        let (mut app, runner, machine) = app(dir.path());
        let sent = unlocked::execute(&app.session, "job.send", json!({}), Origin::User).unwrap();
        let job = JobId(sent["job_id"].as_u64().unwrap());
        app.ui.workspace = Workspace::Prepare;
        app.pump_start_checks(&egui::Context::default());
        let Some(JobState::Waiting(check)) = runner.get(job).map(|j| j.state) else {
            panic!("{sent}");
        };
        assert_eq!(check.reason, CheckReason::Start);
        let answered = |app: &FlatCraftApp| {
            let s = lock(&app.session);
            s.machines.get(&machine).unwrap().remembered.blade_answered
        };
        assert!(!answered(&app));
        app.start_job(&runner, job, (check.number, 0), &check.reason, &[]);
        assert!(answered(&app));
        let until = Instant::now() + Duration::from_secs(60);
        while runner.get(job).unwrap().state.is_active() {
            assert!(Instant::now() < until);
            std::thread::sleep(Duration::from_millis(1));
        }
    }
}
