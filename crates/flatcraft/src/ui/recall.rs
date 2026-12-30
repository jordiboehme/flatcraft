//! What differs from the last good cut, in the start check and the Plan
//! panel: the texts,
//! the card under the heading [`HEADING`] with one line per step and its
//! own hover card, and why "Use those" is dimmed. The comparison is
//! [`flatcraft_engine::recall`]; the window fills it in
//! [`super::FlatCraftApp::with_recall`] and runs "Use those" in
//! [`super::FlatCraftApp::use_last_good`].

use egui::{RichText, Ui};
use flatcraft_engine::recall::{StepRecall, What, line};

use super::groups;
use super::inspector::blocks::{Dismiss, HintButton, Tone, tone_card_with};
use super::theme::Tokens;

/// The heading of the card.
pub const HEADING: &str = "Different from your last good cut";
/// The id of the Plan panel's card, for hiding it
/// (`Preferences.hidden_tips`).
pub const LAST_GOOD_TIP: &str = "plan.last_good";
/// The hover card of [`HEADING`].
pub const HEADING_CARD: &str = "Compares these values with your newest cut of this material on this machine that you rated Worked.\nA kiss cut is compared with a kiss cut and a through cut with a through cut. It is only a hint: what you set now is what gets cut.";
/// The button that puts the last good values back.
pub const USE: &str = "Use those";
/// The hover card of [`USE`] on a step (no job to send again).
pub const USE_CARD: &str = "Puts the force, speed, passes and blade depth of your last good cut back on this step, as one change you can undo.\nHandy when something changed by accident, or when you want what worked last time.";
/// The hover card of [`USE`] on a step of an HPGL cutter (now or in the
/// last good cut): force and speed never go back (ruling X2).
pub const USE_CARD_HPGL: &str = "Puts the passes and the blade depth of the last good cut back on the design, as one step you can undo.\nForce and speed stay with the cutter.";
/// The hover card of [`USE`] in the start check.
pub const USE_CHECK_CARD: &str = "Puts the values of your last good cut back on the design and sends it again. Nothing is cut until you start it.\nThese are force, speed, passes and blade depth, as one change you can undo. This card goes, and a new one shows once the job, now at the end of this machine's line, has its turn.";
/// The hover card of [`USE`] in the start check of an HPGL cutter (now or
/// in the last good cut): force and speed never go back (ruling X2).
pub const USE_CHECK_CARD_HPGL: &str = "Puts the passes and the blade depth of the last good cut back on the design and sends it again.\nIt is one step you can undo. Force and speed stay with the cutter.";
/// Why [`USE`] is dimmed: a one-off send (Send selected only, Cut the
/// test).
pub const ONE_OFF_WHY: &str = "This job has only part of the design. Change the values in the Plan panel, then send that part again.";
/// Why [`USE`] is dimmed: between steps, at a resume, or while another
/// job of the document runs.
pub const RUNNING_WHY: &str =
    "A job of this document is running. Change the values once it is done.";
/// Why the Plan panel's [`USE`] is dimmed: the person's own job of the
/// document waits at its first start check or after a failure, and the
/// panel would only change the design. "Use these settings" and "Make it
/// again" show this text and the next two too, so they fit every button.
pub const WAITING_CHECK_WHY: &str = "A job of this design waits at its start check in Jobs, with the values it had when you pressed Send. New values would not reach it. Let it run or cancel it there, then try again.";
/// Why the Plan panel's [`USE`] is dimmed: the person's own job of the
/// document waits in the machine's line; its start check comes later.
pub const WAITING_LINE_WHY: &str = "A job of this design waits in line, with the values it had when you pressed Send. New values would not reach it. Let it run or cancel it in Jobs, then try again.";
/// Why the Plan panel's [`USE`] is dimmed: the person's own job of the
/// document waits for a folder; that wait has no start check.
pub const WAITING_FOLDER_WHY: &str = "A job of this design waits for a folder, with the values it had when you pressed Send. New values would not reach it. Pick its folder or cancel it in Jobs, then try again.";
/// Why [`USE`] is dimmed: an agent's job.
pub const AGENT_JOB_WHY: &str = "An agent sent this job. Change the values in the Plan panel and send again, or ask the agent to.";
/// Why a button that changes the design is dimmed: an agent's job of the
/// design has not started. Not "this job", as [`AGENT_JOB_WHY`] in that
/// job's own check: the button can stand under another job.
pub const WAITING_AGENT_WHY: &str = "An agent sent a job of this design that has not started yet. New values would not reach it. Let it run or cancel it in Jobs, then try again.";
/// The same for a one-off send of the person ([`ONE_OFF_WHY`] in its own
/// check).
pub const WAITING_PART_WHY: &str = "A job with only a part of this design has not started yet, with the values it had when you pressed Send. New values would not reach it. Let it run or cancel it in Jobs, then try again.";
/// Why [`USE`] is dimmed: the job was run again from an earlier one.
pub const AGAIN_WHY: &str = "This job runs as it did then, so other values cannot go on it. Use these settings on the earlier job takes you to its design.";
/// Why [`USE`] is dimmed: the design of the job is being saved.
pub const SAVING_WHY: &str = "Wait until the design is saved.";
/// Why [`USE`] is dimmed: a blade differs, so its force and depth do not
/// carry over.
pub const BLADE_DIFFERS_WHY: &str = "The blade differs from your last good cut, and the blade sits in your machine. Its force and depth only fit that blade: put in the one named here, or change the values by hand.";
/// Why [`USE`] is dimmed: the document of the job is closed.
pub const DOC_CLOSED_WHY: &str =
    "The document of this job is closed. Open it to change its values.";
/// Why [`USE`] is dimmed: the job was cut together from the cut list.
pub const JOINED_WHY: &str = "This job was cut together from your cut list, so it has no single project to change. To use other values, cancel it, change them in the project of each design and put the designs on the cut list again.";
/// Why [`USE`] is dimmed: only the preset's `VS` differs (an HPGL cutter),
/// and nothing of the step can go back.
pub const USE_PRESET_WHY: &str = "Nothing here can go back on the design. The difference is the speed in the machine's preset: change Speed (VS) in Machines, under Presets.";
/// Why [`USE`] is dimmed: the design changed after Send.
pub const CHANGED_WHY: &str = "The design changed after Send, so this job no longer matches it. Change the values in the Plan panel and send again.";

/// The end of [`card`] when the blade differs.
const BLADE_SITS: &str =
    " FlatCraft cannot swap the blade for you: the blade sits in your machine.";

/// The hover card of the line of `r`: "Last good cut: \"Fox\" on 3 Dec
/// 2026, rated Worked." in the local time zone, and when the blade
/// differs, that FlatCraft cannot swap it.
pub fn card(r: &StepRecall) -> String {
    card_in(r, &jiff::tz::TimeZone::system())
}

/// [`card`] in the time zone `tz`.
pub fn card_in(r: &StepRecall, tz: &jiff::tz::TimeZone) -> String {
    let day = r.good.date.parse::<jiff::Timestamp>().map_or_else(
        |_| r.good.date.clone(),
        |ts| tz.to_datetime(ts).strftime("%-d %b %Y").to_string(),
    );
    let mut text = format!(
        "Last good cut: \"{}\" on {day}, rated Worked.",
        r.good.document
    );
    if r.differences.iter().any(|d| d.what == What::Blade) {
        text.push_str(BLADE_SITS);
    }
    text
}

/// The card of `recalls` (not empty) with its "Use those" button, its
/// hover card `use_card` ([`USE_CHECK_CARD`] or [`USE_CHECK_CARD_HPGL`] in the start check,
/// [`USE_CARD`] or [`USE_CARD_HPGL`] in the Plan panel), dimmed with `why`. True when the
/// button was clicked. `tip`: the card has an X that hides it (the Plan
/// panel's; never at the start check).
pub fn show(
    ui: &mut Ui,
    t: &Tokens,
    recalls: &[StepRecall],
    use_card: &str,
    why: Option<&str>,
    tip: bool,
) -> bool {
    let several = recalls.len() > 1;
    let button = [HintButton {
        label: USE,
        card: use_card,
        why,
    }];
    let clicked = tone_card_with(
        ui,
        t,
        tip.then_some(Dismiss::Tip(LAST_GOOD_TIP)),
        Some((HEADING, HEADING_CARD)),
        Tone::Info,
        &button,
        |ui| {
            for r in recalls {
                let text = line(r, several);
                let l = ui.add(
                    egui::Label::new(RichText::new(&text).color(t.text))
                        .wrap()
                        .sense(egui::Sense::hover()),
                );
                groups::card(&l, &text, &card(r), None, false);
            }
        },
    );
    clicked.is_some()
}
