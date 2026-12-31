//! "How did it go?": the person says how a cut went, with two questions
//! per blade step ("Did it cut through the material?", "Is the backing
//! sheet cut or marked?"), a tick for "Something else went wrong" and a
//! folded "More" (blade depth, new blade, a note). A force ladder gets a
//! grid instead: one row per square. The answers become own records
//! ([`flatcraft_engine::session::Session::record_rating`] and
//! `record_ladder`): a worked step is "Your setting" from then on, the
//! squares teach FlatCraft where the material lives (spec Part 5b).
//!
//! The question opens from the Job card's "Rate the cut of ..." button,
//! for the newest cut with the material that nobody rated yet, and from a
//! row's "Rate..." in Jobs ([`can_rate`]). It never opens by
//! itself: the end note of a USB job the window sent carries a one-tap
//! rating instead ([`toast_rating`]), never after File Output, which cut
//! nothing yet ([`cutlog::asks_after`]). Rating stays the person's: no
//! command rates a cut.

use crate::ui::metrics;
use egui::{RichText, Ui};
use flatcraft_core::document::Tool;
use flatcraft_engine::cutlog::{self, CutEntry, CutLanguage};
use flatcraft_engine::materials::{Backing, StepAnswer, Through, classify, material_machine_of};
use flatcraft_engine::session::Session;
use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::record::{CutResult, RecordOrigin};

use super::Action;
use super::dialog::{Answer, Dialog, Kind};
use super::groups::card;
use super::icons::{self, Icon};
use super::inspector::job::passes_word;
use super::settings::set_name;
use super::theme::Tokens;
use super::toasts::ToastAction;

/// The dialog's title.
pub const TITLE: &str = "How did it go?";
/// The first question of a block.
pub const THROUGH_Q: &str = "Did it cut through the material?";
pub const THROUGH_YES: &str = "Yes, all the way";
pub const THROUGH_PLACES: &str = "Only in places";
pub const THROUGH_NO: &str = "No";
/// The second question of a block on a backing sheet.
pub const BACKING_Q: &str = "Is the backing sheet cut or marked?";
/// The second question of a block of a through cut (no backing sheet).
pub const MAT_Q: &str = "Is the mat cut or marked?";
pub const BACKING_NO: &str = "No, or a faint line";
pub const BACKING_YES: &str = "Yes, cut or deeply scored";
/// The tick of a block.
pub const SOMETHING_ELSE: &str = "Something else went wrong (tearing, dragging, wrong place)";
/// The folded part with the blade depth, the new blade and the note.
pub const MORE: &str = "More";
pub const DEPTH_USED: &str = "Blade depth you used";
pub const NEW_BLADE: &str = "I just put in a new blade";
pub const NOTE: &str = "Note";
/// The one-tap buttons on the end note of a USB job ([`toast_rating`]).
pub const TOO_SHALLOW: &str = "Too shallow";
pub const TOO_SHALLOW_CARD: &str = "The blade did not get all the way through. FlatCraft keeps it as too shallow and suggests more force next time.";
pub const WORKED: &str = "Worked";
pub const WORKED_CARD: &str = "Cut through, backing fine. FlatCraft keeps it, and these values become your setting for this material on this machine.";
/// The card of Worked for an HPGL job, here and as the card of "This
/// counts as: Worked" in the question (ruling X2): an HPGL cut is kept,
/// but it is no setting.
pub const WORKED_HPGL: &str = "Cut through, backing fine. FlatCraft keeps this cut in the journal. It does not become your setting.\nAn HPGL cutter takes its force from its own panel, so FlatCraft cannot know it.";
pub const TOO_DEEP: &str = "Too deep";
pub const TOO_DEEP_CARD: &str = "It cut into the backing or the mat. FlatCraft keeps it as too deep and suggests less force next time.";
pub const MORE_TAP: &str = "More...";
pub const MORE_TAP_CARD: &str = "Opens How did it go? for this cut: for Other, a note, the blade depth you used or a new blade.";
/// The end note's one button for a cut with several blade steps or a
/// force ladder.
pub const RATE_TAP: &str = "Rate...";
pub const RATE_TAP_CARD: &str = "Opens How did it go? for this cut. It has several blade steps or a force ladder, so each one gets its own answer.";
/// The thanks note's button.
pub const CHANGE_TAP: &str = "Change...";
pub const CHANGE_TAP_CARD: &str = "Opens How did it go? with your answer in it, so you can change it or add a note.\nClicked the wrong one? No worries, it happens to everyone.";
/// The end note's text once a one-tap rating is kept.
pub const THANKS: &str = "Thanks! FlatCraft will remember.";
/// [`THANKS`] when the cut worked and is the setting now.
pub const THANKS_SETTING: &str = "Thanks! This is your setting now.";

/// Why a rating note's More..., Rate... or Change... opens nothing: the
/// cut left the journal (removed in the Journal meanwhile).
pub const NOT_IN_JOURNAL: &str =
    "This cut is not in the journal any more, so there is nothing to rate.";
/// Why they open nothing for a cut with no blade step to ask about.
pub const NOTHING_TO_RATE: &str = "This cut has nothing to rate: no blade step cut a design.";

/// The card of "This counts as" (spec Part 9).
pub const COUNTS_AS_HINT: &str = "Too shallow: the blade needs more. Worked: right in the window. Too deep: the blade went into the backing or the mat.\nOther: not about force, so it stays in your log but does not move anything.";
/// The line under a block that went through only in places with a cut
/// backing or mat.
pub const UNEVEN: &str = "Through in some places and into the backing in others: that is uneven pressure (the mat, the blade or a bit of dirt), not the force.";
/// The button that saves and opens the troubleshooter.
pub const TROUBLESHOOT: &str = "It didn't cut right...";
/// The columns of a force ladder's grid.
pub const NOT_THROUGH: &str = "Not through";
pub const THROUGH_FINE: &str = "Through, backing fine";
pub const BACKING_CUT: &str = "Backing cut";
pub const SKIP: &str = "Skip";
/// The footer's buttons.
pub const SAVE: &str = "Save";
pub const CANCEL: &str = "Cancel";
/// Before the reason of answers that could not be kept, in the question
/// and on the end note.
pub const NOT_SAVED: &str = "The answers were not saved: ";
/// The toast after Save.
pub const SAVED: &str = "Saved. FlatCraft will remember.";
/// The toast after Save when a step worked: its values are the setting.
pub const SAVED_SETTING: &str = "Saved. This is your setting now.";
/// Why Save is dimmed while a block is not answered.
pub const ANSWER_FIRST: &str = "Answer the questions of every step first: did it cut through, and is the backing or the mat cut?";
/// Why Save is dimmed while a ladder alone has no rated square.
pub const RATE_A_SQUARE: &str =
    "Rate at least one square of the ladder first, or Cancel and rate it later.";
/// The card of the Job card's button that opens the question.
pub const ASK_HINT: &str = "Asks how this cut went: did it go through, and is the backing or mat cut?\nWhat worked on a job FlatCraft wrote for your plotter becomes your setting. An export or an HPGL job changes no setting: the other app or the cutter's own panel sets the force. Answers stay on this computer. Agents read them, only you rate.";
/// [`ASK_HINT`] with the cut `e` it asks about.
pub fn ask_card(e: &CutEntry) -> String {
    super::groups::with_note(ASK_HINT, &format!(" The cut: {}.", cut_text(e)))
}
/// The card of Save.
pub const SAVE_HINT: &str = "Keeps your answers in the cut log on this computer. A step that worked becomes your setting for this material and machine.\nThat counts for jobs FlatCraft wrote for your plotter. The other steps teach it where the material cuts. An export or an HPGL job changes no setting: the other app or the cutter's own panel sets the force.";
/// The card of Cancel.
pub const CANCEL_HINT: &str = "Closes the question without saving anything. You can rate this cut later: in Prepare, under Cut values in Layout or with Rate... in Jobs.";

const THROUGH_YES_HINT: &str = "Every line went through the material: the pieces come out.";
const THROUGH_PLACES_HINT: &str =
    "Some lines went through, others did not: the pieces hang on in spots.";
const THROUGH_NO_HINT: &str =
    "The blade only scratched the top, or did not touch it: nothing comes out.";
const BACKING_NO_HINT: &str = "The backing sheet (or the mat) is whole: no mark, or only a faint line you see in the light. That is the sweet spot.";
const BACKING_YES_HINT: &str = "The blade went into the backing sheet (or the mat): a cut, or a groove you can feel with a nail.\nThe blade pushed too hard.";
/// Why the second question is dimmed after "No".
const BACKING_WHY_NOT: &str =
    "It did not cut through, so the blade never reached the backing. Nothing to ask here.";
const SOMETHING_ELSE_HINT: &str = "Tick it when the cut went wrong for another reason than force. It does not move your setting or the suggestion.\nFor example the material tore or dragged, or the cut is in the wrong place. It counts as Other and stays in your log.";
const MORE_HINT: &str = "Shows the blade depth you used, \"I just put in a new blade\" and a note.\nLeave it folded when the blade cap was where the job said.";
const DEPTH_HINT: &str = "The number you turned the blade cap to for this cut, when it was not the one the job said.\nFlatCraft keeps it with the cut.";
/// The depth field's card while the depth of the cut is not known.
pub const DEPTH_UNKNOWN: &str = "FlatCraft does not know the blade depth of this cut. Enter the number you turned the blade cap to, if you know it.\nElse leave the field empty.";
const DEPTH_AUTO_WHY: &str = "This blade has no numbered cap (or FlatCraft does not know it), so there is no number to give.";
const NEW_BLADE_HINT: &str = "Tick it when a fresh blade went in for this cut.\nFlatCraft counts the blade's age from now on, like a trip meter: a worn blade cuts shallower.";
const NEW_BLADE_WHY: &str =
    "This cut names no machine of yours, so there is no blade to note. Pick the blade in Machines.";
const NOTE_HINT: &str = "What you want to remember about this cut: the roll, the room, what to change next time. It stays with the cut on this computer.";
const TROUBLESHOOT_HINT: &str = "Saves your answers, then opens the helper for this step in its design.\nIt walks you through the mat, the blade and the material, one check at a time.";
const NOT_THROUGH_HINT: &str = "The square stays in the material: the blade needs more force.";
const THROUGH_FINE_HINT: &str =
    "The square comes out and the backing (or the mat) is whole: this force works.";
const BACKING_CUT_HINT: &str =
    "The square comes out, but the backing (or the mat) is cut or scored: too much force.";
const SKIP_HINT: &str =
    "Not rated: you cannot tell, or did not look. FlatCraft stores nothing for this square.";
const GRID_HINT: &str = "One row per square of the ladder, each cut a little harder. Pick what each square did.\nFlatCraft learns where this material cuts. Squares on Skip are not stored.";

/// The Job card's button for the newest cut nobody rated yet: "Rate the
/// cut of 26 Nov 2026", in the local day.
pub fn rate_label(e: &CutEntry) -> String {
    format!("Rate the cut of {}", day(&e.date))
}

/// The answers of one blade step of the cut.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct BlockState {
    /// The step's index in the cut log entry.
    pub step: u32,
    /// The step's name, above its block when the cut has several.
    pub name: String,
    /// What it cut with: "Cameo 2: speed 5, force 9, 1 pass"; on an
    /// export machine only that the other app set the values.
    pub values: String,
    /// A through cut (no backing sheet): the second question asks about
    /// the mat.
    pub mat: bool,
    pub through: Option<Through>,
    pub backing: Option<Backing>,
    pub something_else: bool,
    /// The blade depth the person used, prefilled with the step's.
    pub blade_depth: Option<u8>,
    /// The depths the step's blade takes; `None`: the blade sets its
    /// depth itself, or is not known here, so there is none to give.
    pub depth_range: Option<[u8; 2]>,
}

/// The grid of one force ladder of the cut.
#[derive(Debug, Clone, PartialEq)]
pub struct LadderGrid {
    /// The index in the cut log entry of the ladder's first run.
    pub run: u32,
    /// "Force ladder on Copy paper, Cameo 2, speed 5, 1 pass, blade 2".
    pub heading: String,
    /// Each square's force and its result; `None`: Skip.
    pub squares: Vec<(u8, Option<CutResult>)>,
}

/// A rated force ladder run as the dialog hands it on: the run's index
/// and each square's force with its answer (`None` is Skip).
pub type LadderAnswers = (u32, Vec<(u8, Option<CutResult>)>);

/// The open question: the cut it is about and the answers so far.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct RatingDialog {
    pub entry: String,
    /// "Cut of 8 Dec 2026 · Copy paper on File Output".
    pub about: String,
    /// One per blade step that cut a design.
    pub blocks: Vec<BlockState>,
    /// One per force ladder.
    pub ladders: Vec<LadderGrid>,
    pub more_open: bool,
    pub note: String,
    pub new_blade: bool,
    /// The cut names a machine of the person's: the new-blade tick can
    /// mark it.
    pub has_machine: bool,
    /// The entry as the Journal loaded it (also one only in an archive):
    /// Save rates it from this copy, never from a read of the journal.
    /// `None` everywhere else: the cut log has the entry.
    pub loaded: Option<Box<CutEntry>>,
    /// The cut is an HPGL job: a worked block is kept but is no setting,
    /// and the card of "This counts as: Worked" says so (ruling X2).
    pub hpgl: bool,
}

/// What a block counts as, live: `None` until it is answered. The tick
/// makes it Other at once; "No" needs no second answer.
pub fn counts_as(b: &BlockState) -> Option<CutResult> {
    if b.something_else {
        return Some(CutResult::Other);
    }
    match b.through? {
        Through::No => Some(classify(Through::No, None, false)),
        through => b.backing.map(|k| classify(through, Some(k), false)),
    }
}

/// The result in a word, with a capital: "Worked", "Too shallow".
pub fn result_name(r: CutResult) -> &'static str {
    match r {
        CutResult::Worked => "Worked",
        CutResult::TooShallow => "Too shallow",
        CutResult::TooDeep => "Too deep",
        CutResult::Other => "Other",
    }
}

/// "This counts as: Worked", or that the block waits for answers.
pub fn counts_as_text(r: Option<CutResult>) -> String {
    match r {
        Some(r) => format!("This counts as: {}", result_name(r)),
        None => "This counts as: not answered yet".to_string(),
    }
}

/// The accessible name of a grid's choice: "Force 6: Not through".
pub fn square_name(force: u8, column: &str) -> String {
    format!("Force {force}: {column}")
}

/// The result a grid column stands for; `None`: Skip.
fn column_result(column: &str) -> Option<CutResult> {
    match column {
        NOT_THROUGH => Some(CutResult::TooShallow),
        THROUGH_FINE => Some(CutResult::Worked),
        BACKING_CUT => Some(CutResult::TooDeep),
        _ => None,
    }
}

/// The first answer as a record keeps it.
fn through_of(answer: &str) -> Option<Through> {
    match answer {
        "yes" => Some(Through::Yes),
        "places" => Some(Through::Places),
        "no" => Some(Through::No),
        _ => None,
    }
}

impl RatingDialog {
    /// The question saves from `e`, the Journal's loaded copy of its
    /// entry ([`RatingDialog::loaded`]).
    #[must_use]
    pub fn with_loaded(mut self, e: &CutEntry) -> Self {
        self.loaded = Some(Box::new(e.clone()));
        self
    }

    /// The question about `entry`, with its earlier answers when it has
    /// some. `None` when the cut cannot be rated ([`CutEntry::rateable`])
    /// or has nothing to ask about.
    pub fn about(entry: &CutEntry, s: &Session) -> Option<Self> {
        entry.rateable().ok()?;
        let data = &s.materials.data;
        let file = material_machine_of(&s.profiles, &entry.plotter_id)
            .and_then(|model| data.machine(&model));
        let machine_word = file.map_or(entry.plotter.as_str(), |f| f.short_name());
        let log = s.cut_log();
        let earlier = |step: u32, origin: RecordOrigin| {
            log.records().iter().find(|r| {
                r.local.entry.as_deref() == Some(entry.id.as_str())
                    && r.local.step == Some(step)
                    && r.record.origin == origin
            })
        };
        let mut blocks = Vec::new();
        let mut ladders = Vec::new();
        for (i, step) in entry.steps.iter().enumerate() {
            let index = i as u32;
            // The entry ended done (`rateable`), so every step did.
            if step.tool != Tool::Blade {
                continue;
            }
            if step.ladder.is_some() {
                let runs = entry.ladder_runs(i);
                if runs.is_empty() {
                    continue;
                }
                let mut squares: Vec<(u8, Option<CutResult>)> =
                    entry.steps[runs].iter().map(|r| (r.force, None)).collect();
                if let Some(r) = earlier(index, RecordOrigin::Ladder) {
                    for c in &r.record.cut {
                        if let Some(q) = squares.iter_mut().find(|q| q.0 == c.force) {
                            q.1 = Some(c.result);
                        }
                    }
                }
                let blade = step
                    .blade_depth
                    .map(|d| format!(", blade {d}"))
                    .unwrap_or_default();
                ladders.push(LadderGrid {
                    run: index,
                    heading: format!(
                        "Force ladder on {}, {machine_word}, speed {}, {}{blade}",
                        step.material,
                        step.speed,
                        passes_word(step.passes)
                    ),
                    squares,
                });
                continue;
            }
            if entry.of_a_ladder(i) {
                continue;
            }
            let intent = step.cut_intent.or_else(|| {
                data.material_ref(&step.material_id)
                    .map(|m| m.facts.cut_intent)
            });
            let depth_range =
                (step.blade.as_deref()).and_then(|b| s.cap_range(entry.machine_id.as_ref(), b));
            let values = if file.is_some() {
                format!(
                    "{machine_word}: speed {}, force {}, {}",
                    step.speed,
                    step.force,
                    passes_word(step.passes)
                )
            } else {
                format!("{machine_word}: the values were set in that app")
            };
            let mut b = BlockState {
                step: index,
                name: step.name.clone(),
                values,
                mat: intent == Some(CutIntent::Through),
                // Only a depth the cut logged: never one FlatCraft made up.
                blade_depth: step.blade_depth.filter(|_| depth_range.is_some()),
                depth_range,
                ..BlockState::default()
            };
            if let Some(r) = earlier(index, RecordOrigin::Send)
                && let Some(c) = r.record.cut.first()
            {
                b.through = through_of(&c.through);
                b.backing = match c.backing.as_str() {
                    "yes" => Some(Backing::Yes),
                    "no" => Some(Backing::No),
                    _ => None,
                };
                b.something_else = c.result == CutResult::Other
                    && classify(b.through.unwrap_or(Through::Yes), b.backing, false)
                        != CutResult::Other;
                if r.record.blade_depth.is_some() && depth_range.is_some() {
                    b.blade_depth = r.record.blade_depth;
                }
            }
            blocks.push(b);
        }
        if blocks.is_empty() && ladders.is_empty() {
            return None;
        }
        let on = entry.machine.as_deref().unwrap_or(&entry.plotter);
        Some(Self {
            entry: entry.id.clone(),
            about: format!(
                "Cut of {} \u{b7} {} on {on}",
                day(&entry.date),
                entry.material
            ),
            blocks,
            ladders,
            more_open: false,
            note: entry
                .rating
                .as_ref()
                .map(|r| r.note.clone())
                .unwrap_or_default(),
            new_blade: false,
            has_machine: entry.machine_id.is_some(),
            loaded: None,
            hpgl: entry.language == CutLanguage::Hpgl,
        })
    }

    /// Why Save cannot run yet: a block not answered, or a ladder alone
    /// with no rated square.
    pub fn blocked(&self) -> Option<&'static str> {
        if self
            .blocks
            .iter()
            .any(|b| b.through.is_none() || counts_as(b).is_none())
        {
            return Some(ANSWER_FIRST);
        }
        let rated = self
            .ladders
            .iter()
            .any(|g| g.squares.iter().any(|q| q.1.is_some()));
        (self.blocks.is_empty() && !rated).then_some(RATE_A_SQUARE)
    }

    /// What Save records.
    fn action(&self) -> Action {
        let blocks = self
            .blocks
            .iter()
            .filter_map(|b| {
                let through = b.through?;
                Some(StepAnswer {
                    step: b.step,
                    through,
                    backing: if through == Through::No {
                        None
                    } else {
                        b.backing
                    },
                    something_else: b.something_else,
                    blade_depth: b.blade_depth.filter(|_| b.depth_range.is_some()),
                })
            })
            .collect();
        let ladders = self
            .ladders
            .iter()
            .filter(|g| g.squares.iter().any(|q| q.1.is_some()))
            .map(|g| (g.run, g.squares.clone()))
            .collect();
        Action::RecordOutcome {
            entry: self.entry.clone(),
            blocks,
            ladders,
            note: self.note.clone(),
            new_blade: self.new_blade,
            loaded: self.loaded.clone(),
        }
    }
}

/// Why `entry` cannot be rated, when it cannot: a calibration cut, a test
/// machine job, a job that did not finish or one that only drew with the
/// pen ([`CutEntry::rateable`]).
pub fn why_not_rated(entry: &CutEntry) -> Option<&'static str> {
    entry.rateable().err()
}

/// The local day of a cut log time, like "26 Nov 2026": the system time
/// zone's offset at the cut's own instant, so summer time is right for
/// that day.
pub fn day(date: &str) -> String {
    super::materials_window::text::day_words(&day_in(date, &jiff::tz::TimeZone::system()))
}

/// The day of a cut log time in time zone `tz`, with the zone's offset at
/// that instant ([`cutlog::day_at`]). A text that is not a time shows its
/// first ten characters.
pub fn day_in(date: &str, tz: &jiff::tz::TimeZone) -> String {
    let offset = date
        .parse::<jiff::Timestamp>()
        .map_or(0, |ts| tz.to_offset(ts).seconds());
    cutlog::day_at(date, offset)
}

/// "26 Nov 2026, Vinyl on File Output (GPGL Cameo 2), force 12, 2 passes",
/// with "offset test series, " or "cross to line up a mat, " after the day for
/// a calibration cut.
pub fn cut_text(e: &CutEntry) -> String {
    let what = if e.is_cross() {
        "cross to line up a mat, "
    } else if e.is_calibration() {
        "offset test series, "
    } else {
        ""
    };
    format!(
        "{}, {what}{} on {}, force {}, {}",
        day(&e.date),
        e.material,
        e.plotter,
        e.force,
        passes_word(e.passes)
    )
}

/// The word of a rated cut, for Jobs and the Job card: the worst
/// result of its design steps (too deep, then too shallow, then other,
/// then worked); "Rated" for a rated force ladder alone, whose squares
/// are tries on purpose.
pub fn rating_word(e: &CutEntry) -> Option<&'static str> {
    let r = e.rating.as_ref()?;
    let rank = |r: CutResult| match r {
        CutResult::TooDeep => 0,
        CutResult::TooShallow => 1,
        CutResult::Other => 2,
        CutResult::Worked => 3,
    };
    Some(
        r.steps
            .iter()
            .filter(|(i, _)| !e.of_a_ladder(*i as usize))
            .map(|(_, r)| *r)
            .min_by_key(|r| rank(*r))
            .map_or("Rated", result_name),
    )
}

/// Each rated step of `e` with its result, and the note: "Kiss cut:
/// worked. Force 8: too shallow. Note: clean edges."
pub fn rating_card(e: &CutEntry) -> String {
    let Some(r) = &e.rating else {
        return String::new();
    };
    let mut parts: Vec<String> = r
        .steps
        .iter()
        .map(|(i, res)| {
            let step = e.steps.get(*i as usize);
            let what = match step {
                Some(st) if st.ladder.is_some() => format!("Force {}", st.force),
                Some(st) => st.name.clone(),
                None => format!("Step {}", i + 1),
            };
            format!(
                "{what}: {}.",
                super::materials_window::text::result_word(*res)
            )
        })
        .collect();
    if !r.note.is_empty() {
        parts.push(format!("Note: {}", r.note));
    }
    crate::ui::groups::kept(&parts.join(" "))
}

/// The Job card's line: "Last time with this material: 26 Nov 2026, force
/// 12, 2 passes - worked: clean edges", or "- not rated yet".
pub fn last_time_text(e: &CutEntry) -> String {
    let word = rating_word(e).map(str::to_lowercase);
    let note = e.rating.as_ref().map(|r| r.note.as_str()).unwrap_or("");
    let outcome = match word {
        Some(w) if note.is_empty() => w,
        Some(w) => format!("{w}: {note}"),
        None => "not rated yet".to_string(),
    };
    format!(
        "Last time with this material: {}, force {}, {} - {outcome}",
        day(&e.date),
        e.force,
        passes_word(e.passes)
    )
}

/// The question about a cut right after its send, when the cut was on a
/// plotter and can be rated: a calibration cut, a pen drawing and an
/// unfinished job are never asked about. It no longer opens by itself:
/// [`toast_rating`] offers the rating on the end note where this gives a
/// question.
///
/// A job FlatCraft did not see end (its machine carries an Eject mark in
/// `machines.toml`, "end not seen" after a send-only link) is not asked
/// about either: the plotter may still cut. A job on a send-only cutter is
/// not asked about either: FlatCraft never sees it end (controller ruling
/// X2, 2026-12-18). Both stay rateable later in Jobs
/// ([`can_rate`]). A job cancelled on the plotter is never rated
/// (`CutEntry::rateable`).
pub fn after_send(entry: &CutEntry, s: &Session) -> Option<RatingDialog> {
    if !cutlog::asks_after(&entry.target) {
        return None;
    }
    // The profile the job was sent with. One that cannot be read now asks,
    // as a machines file that cannot be read does below.
    if s.profiles
        .plotter(&entry.plotter_id)
        .is_ok_and(|p| p.is_send_only())
    {
        return None;
    }
    // A machines file that cannot be read counts as no mark, so the
    // question is asked: the person can always cancel it, while a
    // question never asked is easy to miss.
    let marked = entry.machine_id.as_ref().is_some_and(|id| {
        flatcraft_engine::machines::Machines::read(&s.config_dir)
            .ok()
            .and_then(|all| all.get(id).map(|m| m.eject.is_some()))
            .unwrap_or(false)
    });
    if marked {
        return None;
    }
    RatingDialog::about(entry, s)
}

/// The end note's rating of a USB job the window sent, only where "How did
/// it go?" opened by itself before ([`after_send`]: a USB job, rateable,
/// no Eject mark, not a send-only machine). File Output, export machines,
/// the test machine and send-only HPGL cutters get none (ruling X2); as a
/// second guard an HPGL entry gets none either. A cut with one blade
/// step and no force ladder gets the one-tap buttons for that step, any
/// other "Rate...".
pub fn toast_rating(entry: &CutEntry, s: &Session) -> Option<ToastAction> {
    if entry.language == CutLanguage::Hpgl {
        return None;
    }
    let d = after_send(entry, s)?;
    let step = match (d.blocks.as_slice(), d.ladders.is_empty()) {
        ([one], true) => Some(one.step),
        _ => None,
    };
    Some(ToastAction::Rate {
        entry: entry.id.clone(),
        step,
    })
}

/// The answer a one-tap result stands for. Worked: through Yes, backing
/// No. Too shallow: through No. Too deep: through Yes, backing Yes. Other
/// (no button gives it): through Yes, backing No and "Something else went
/// wrong". The blade depth is the logged one.
pub fn one_tap_answer(step: u32, result: CutResult) -> StepAnswer {
    let (through, backing, something_else) = match result {
        CutResult::Worked => (Through::Yes, Some(Backing::No), false),
        CutResult::TooShallow => (Through::No, None, false),
        CutResult::TooDeep => (Through::Yes, Some(Backing::Yes), false),
        CutResult::Other => (Through::Yes, Some(Backing::No), true),
    };
    StepAnswer {
        step,
        through,
        backing,
        something_else,
        blade_depth: None,
    }
}

/// Whether "Rate..." is offered for `entry` (in Jobs and on the
/// Prepare screen): a cut that can be rated ([`why_not_rated`]: never the
/// test machine) and that nobody rated yet. File Output counts too: the
/// person may cut the file by other means. Only the question right after
/// a send is for plotters alone ([`after_send`]).
pub fn can_rate(entry: &CutEntry) -> bool {
    why_not_rated(entry).is_none() && entry.rating.is_none()
}

/// A line of text that wraps, in `color`.
fn text(ui: &mut Ui, s: &str, color: egui::Color32) -> egui::Response {
    ui.add(egui::Label::new(RichText::new(s).color(color)).wrap())
}

/// A radio button with its card; returns true when it was clicked.
fn radio(ui: &mut Ui, on: bool, label: &str, hint: &str, why_not: Option<&str>) -> bool {
    let r = ui.add_enabled(why_not.is_none(), egui::RadioButton::new(on, label));
    card(&r, label, hint, why_not, false);
    r.clicked()
}

/// The two questions, the tick and "This counts as" of one block.
/// `helper_why` says why "It didn't cut right..." cannot help with this
/// step; it is asked only while the button shows. Returns true when that
/// button was clicked.
fn block(
    ui: &mut Ui,
    t: &Tokens,
    b: &mut BlockState,
    several: bool,
    hpgl: bool,
    save_why: Option<&'static str>,
    helper_why: &dyn Fn(u32) -> Option<&'static str>,
) -> bool {
    if several {
        ui.label(RichText::new(&b.name).color(t.text).strong());
    }
    text(ui, &b.values, t.text_dim);
    ui.add_space(metrics::SPACE_4);
    text(ui, THROUGH_Q, t.text);
    ui.horizontal_wrapped(|ui| {
        for (label, hint, value) in [
            (THROUGH_YES, THROUGH_YES_HINT, Through::Yes),
            (THROUGH_PLACES, THROUGH_PLACES_HINT, Through::Places),
            (THROUGH_NO, THROUGH_NO_HINT, Through::No),
        ] {
            if radio(ui, b.through == Some(value), label, hint, None) {
                b.through = Some(value);
            }
        }
    });
    let not_asked = (b.through == Some(Through::No)).then_some(BACKING_WHY_NOT);
    let question = if b.mat { MAT_Q } else { BACKING_Q };
    let ink = if not_asked.is_some() {
        t.text_dim
    } else {
        t.text
    };
    text(ui, question, ink);
    ui.horizontal_wrapped(|ui| {
        for (label, hint, value) in [
            (BACKING_NO, BACKING_NO_HINT, Backing::No),
            (BACKING_YES, BACKING_YES_HINT, Backing::Yes),
        ] {
            if radio(ui, b.backing == Some(value), label, hint, not_asked) {
                b.backing = Some(value);
            }
        }
    });
    let r = ui.checkbox(&mut b.something_else, SOMETHING_ELSE);
    card(&r, SOMETHING_ELSE, SOMETHING_ELSE_HINT, None, false);
    let counts = counts_as(b);
    let r = text(ui, &counts_as_text(counts), t.text);
    // An HPGL cut that worked is kept, but it is no setting (ruling X2).
    let hint = if hpgl && counts == Some(CutResult::Worked) {
        WORKED_HPGL
    } else {
        COUNTS_AS_HINT
    };
    card(&r, "This counts as", hint, None, false);
    let uneven =
        !b.something_else && b.through == Some(Through::Places) && b.backing == Some(Backing::Yes);
    if !uneven {
        return false;
    }
    text(ui, UNEVEN, t.text_dim);
    let why = save_why.or_else(|| helper_why(b.step));
    let r = ui.add_enabled(why.is_none(), egui::Button::new(TROUBLESHOOT));
    card(&r, TROUBLESHOOT, TROUBLESHOOT_HINT, why, false);
    r.clicked()
}

/// The grid of one force ladder: a row per square, a column per answer.
fn grid(ui: &mut Ui, t: &Tokens, g: &mut LadderGrid) {
    let r = ui.label(RichText::new(&g.heading).color(t.text).strong());
    card(&r, &g.heading, GRID_HINT, None, false);
    let columns = [
        (NOT_THROUGH, NOT_THROUGH_HINT),
        (THROUGH_FINE, THROUGH_FINE_HINT),
        (BACKING_CUT, BACKING_CUT_HINT),
        (SKIP, SKIP_HINT),
    ];
    egui::Grid::new(("rating-ladder", g.run))
        .spacing(egui::vec2(metrics::SPACE_8, metrics::SPACE_2))
        .show(ui, |ui| {
            ui.label("");
            for (col, hint) in columns {
                let r = ui.label(
                    RichText::new(col)
                        .color(t.text_dim)
                        .font(metrics::secondary()),
                );
                card(&r, col, hint, None, false);
            }
            ui.end_row();
            for (force, result) in &mut g.squares {
                ui.label(format!("Force {force}"));
                for (col, hint) in columns {
                    let on = *result == column_result(col);
                    let name = square_name(*force, col);
                    let r = ui
                        .vertical_centered(|ui| ui.add(egui::RadioButton::new(on, "")))
                        .inner;
                    set_name(ui, &r, &name);
                    card(&r, &name, hint, None, false);
                    if r.clicked() {
                        *result = column_result(col);
                    }
                }
                ui.end_row();
            }
        });
}

/// The folded part: the blade depth of each block, the new blade and the
/// note.
fn more(ui: &mut Ui, t: &Tokens, d: &mut RatingDialog) {
    let icon = if d.more_open {
        Icon::ChevronDown
    } else {
        Icon::ChevronRight
    };
    let tex = icons::texture(ui.ctx(), icon, metrics::ICON_COMPACT);
    let image = egui::Image::from_texture(egui::load::SizedTexture::new(
        tex.id(),
        egui::Vec2::splat(metrics::ICON_COMPACT),
    ))
    .tint(t.text_dim);
    let r = ui.add(egui::Button::image_and_text(image, MORE).frame_when_inactive(false));
    set_name(ui, &r, MORE);
    card(&r, MORE, MORE_HINT, None, false);
    if r.clicked() {
        d.more_open = !d.more_open;
    }
    if !d.more_open {
        return;
    }
    let several = d.blocks.len() > 1;
    for b in &mut d.blocks {
        let label = if several {
            format!("{DEPTH_USED} ({})", b.name)
        } else {
            DEPTH_USED.to_string()
        };
        ui.horizontal(|ui| {
            super::settings::painted_label(ui, &label);
            let why = b.depth_range.is_none().then_some(DEPTH_AUTO_WHY);
            let [lo, hi] = b.depth_range.unwrap_or([0, 0]);
            let known = b.blade_depth.is_some();
            let mut v = b.blade_depth.unwrap_or(lo);
            let mut field = egui::DragValue::new(&mut v).range(lo..=hi);
            if !known {
                // Empty until the person gives the number.
                field = field.custom_formatter(|_, _| String::new());
            }
            let r = ui.add_enabled(why.is_none(), field);
            set_name(ui, &r, &label);
            let hint = if known { DEPTH_HINT } else { DEPTH_UNKNOWN };
            card(&r, &label, hint, why, false);
            if r.changed() {
                b.blade_depth = Some(v);
            }
        });
    }
    let why = (!d.has_machine).then_some(NEW_BLADE_WHY);
    let r = ui.add_enabled(
        why.is_none(),
        egui::Checkbox::new(&mut d.new_blade, NEW_BLADE),
    );
    card(&r, NEW_BLADE, NEW_BLADE_HINT, why, false);
    super::settings::painted_label(ui, NOTE);
    let r = ui.add(
        egui::TextEdit::singleline(&mut d.note)
            .hint_text("New roll, cut clean, weed slowly")
            .desired_width(f32::INFINITY),
    );
    set_name(ui, &r, NOTE);
    card(&r, NOTE, NOTE_HINT, None, false);
}

/// Shows the question while it is open. Save records the answers;
/// Cancel, Escape and the × close it and record nothing. `helper_why`
/// says why the helper cannot open for a step of the cut asked about.
pub fn show(
    ctx: &egui::Context,
    slot: &mut Option<RatingDialog>,
    helper_why: &dyn Fn(&RatingDialog, u32) -> Option<&'static str>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(d) = slot else {
        return;
    };
    let dialog = Dialog::new("outcome", Kind::Info, TITLE)
        .body(d.about.clone())
        .primary(SAVE)
        .primary_hint(SAVE_HINT)
        .cancel(CANCEL)
        .cancel_hint(CANCEL_HINT);
    let mut troubleshoot = None;
    let answer = dialog.show_with(ctx, t, |ui| {
        let save_why = d.blocked();
        egui::ScrollArea::vertical()
            .max_height(metrics::RATING_MAX_H)
            .show(ui, |ui| {
                let several = d.blocks.len() > 1;
                let hpgl = d.hpgl;
                // Taken out while they are drawn: the reason is asked of `d`.
                let mut blocks = std::mem::take(&mut d.blocks);
                for b in &mut blocks {
                    ui.add_space(metrics::SPACE_8);
                    let why = |step| helper_why(d, step);
                    if block(ui, t, b, several, hpgl, save_why, &why) {
                        troubleshoot = Some(b.step);
                    }
                }
                d.blocks = blocks;
                for g in &mut d.ladders {
                    ui.add_space(metrics::SPACE_8);
                    grid(ui, t, g);
                }
            });
        ui.add_space(metrics::SPACE_8);
        more(ui, t, d);
        d.blocked().map(str::to_string)
    });
    if let Some(index) = troubleshoot.filter(|_| d.blocked().is_none()) {
        actions.push(d.action());
        actions.push(Action::TroubleshootRated {
            entry: d.entry.clone(),
            index,
            loaded: d.loaded.clone(),
        });
        *slot = None;
        return;
    }
    match answer {
        Some(Answer::Primary) => {
            if d.blocked().is_none() {
                actions.push(d.action());
            }
            *slot = None;
        }
        Some(_) => *slot = None,
        None => {}
    }
}
