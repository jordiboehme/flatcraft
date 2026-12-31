//! The Handwriting section of the object inspector: shown above Lines while
//! one handwriting is selected alone. It holds the words, the hand, the
//! size, the line spacing, the alignment and the neatness, then Apply and Write it
//! again, the notes and Convert to paths.
//!
//! Unlike the other sections nothing here changes the document at once:
//! what a person types is a draft
//! ([`Draft`](super::super::handwriting::Draft)) until Apply wrote it, as
//! writing takes seconds. While it is written, Stop takes the place of the
//! two buttons and the fields wait.
//!
//! With several selected only their hand can be picked
//! ([`several_section`]).

use egui::{Ui, vec2};
use flatcraft_core::document::Tool;
use flatcraft_core::handwriting::{HandRef, Handwriting, LINE_SPACING, SIZE_MM};
use flatcraft_core::numexpr::{Field, Kind};
use flatcraft_core::text::Align;
use flatcraft_engine::handwriting::hands::{self, Whose};
use flatcraft_engine::handwriting::{
    Ask, EMPTY, FOR_A_PEN, Target, VINYL_NEEDS_OFFSET, was_stopped,
};

use super::super::calc::{self, Number};
use super::super::handwriting::cannot_write;
use super::super::handwriting::draft::{Fields, MAX_SHOWN};
use super::super::handwriting::tool::MARKER_CARD;
use super::super::handwriting::{
    AgentWriting, Draft, HandwritingState as State, Of, Running, picked, same, several,
};
use super::super::prepare::{ObjView, PrepareState, Snapshot};
use super::super::settings::set_name;
use super::super::settings_handwriting::Env;
use super::super::theme::Tokens;
use super::super::{Action, groups, metrics, tools};
use super::hand_picker::{self, Pick};
use super::{blocks, job, text};

/// The section's id (its open state is remembered under it).
pub const SECTION: &str = "object.handwriting_section";

/// The section's title.
pub const TITLE: &str = "Handwriting";

/// The accessible name of the section's header: the ribbon's Handwriting
/// button is named "Handwriting" already.
pub const NAME: &str = "Handwriting section";

/// The section's hover card.
pub const SECTION_CARD: &str = "The words FlatCraft writes by hand and how it writes them. Nothing changes on the mat until you press Apply.\nEach Apply is one step to undo.";

/// The labels of the section's rows, in their order.
pub const ROWS: [&str; 6] = [WORDS, HAND, "Size", "Line spacing", "Align", NEATNESS];

/// The label of the field with the words, as in the Text section.
pub use super::text::WORDS;

/// The label of the slider.
pub const NEATNESS: &str = "Neatness";
/// The accessible name of the field beside the slider.
pub const NEATNESS_VALUE: &str = "Neatness value";
/// What the two ends of the slider are.
pub const NEATNESS_ENDS: [&str; 2] = ["wild", "neat"];

/// The buttons.
pub const APPLY: &str = "Apply";
pub const AGAIN: &str = "Write it again";
pub const STOP: &str = "Stop";
/// The accessible name of the button that stops an agent.
pub const STOP_AGENT: &str = "Stop the agent's writing";
pub const CONVERT: &str = text::CONVERT;

/// Next to "Not written yet": forgets the draft.
pub const DISCARD: &str = "Discard changes";
/// The accessible name of Stop in the app bar for the person's own writing.
pub const STOP_OWN: &str = "Stop writing";

/// The rows' cards.
pub const WORDS_CARD: &str = "The words to write. Enter starts a new line, FlatCraft never breaks one for you. Nothing changes on the mat until you press Apply.";
pub const SIZE_CARD: &str = "The height of a capital letter. A new Size makes all letters larger or smaller.\nNew words keep it, so the writing gets longer or shorter. The point where the first line starts stays in place.";
pub const LINE_SPACING_CARD: &str = "How far the lines are apart. 1.0 is two letter heights. The letters stay the same, they only move.";
pub const ALIGN_CARD: &str = "Left, Centre or Right: which side of the lines is at the starting point. It stays in place when the words get longer.";
pub const NEATNESS_CARD: &str = "How careful the hand is. Wild is lively and harder to read, neat is calm and even. A new value writes all lines again.";

/// The label of the row with the hand.
pub const HAND: &str = "Hand";
pub const HAND_CARD: &str = "A hand is a way of writing that a small network learned from one person. Pick one like a font.\nNothing changes before you press Apply, then the hand writes all lines anew, and one Undo brings the old ones back.";
/// The same for a new handwriting, which has no old lines.
pub const HAND_NEW_CARD: &str = "A hand is a way of writing that a small network learned from one person. Pick one like a font.\nNothing is written before you press Apply. The hand you wrote with last is picked at the start.";
/// What the row says when the hand is not in the list.
pub const NOT_ON_THIS_COMPUTER: &str = "{name} (not on this computer)";
pub const NOT_KNOWN_NAME: &str = "Not known";
/// The line under the row then, and what the card says at once.
pub const NOT_HERE: &str = "This hand is not on this computer. The lines keep their look.";
pub const NOT_HERE_CARD: &str = "{name} is not on this computer. The lines keep their look.";
/// What to do then, in the rest of the card.
pub const NOT_HERE_HOW: &str = "For new words pick another hand, or add this one in Settings.";
pub const NOT_KNOWN: &str = "Nobody noted which hand wrote these lines. They keep their look.";
pub const NOT_KNOWN_HOW: &str =
    "No hand on this computer fits them for sure. For new words pick one.";

/// The same for a hand that wrote nothing here yet: it was picked, or a new
/// handwriting began with it.
pub const PICK_GONE: &str = "This hand is not on this computer any more.";
pub const PICK_GONE_CARD: &str = "{name} is not on this computer any more.";
/// `{link}` is the link that forgets it: [`TAKE_BACK`], or [`DISCARD`] with
/// several.
pub const PICK_GONE_HOW: &str =
    "Pick another hand, or add it again in Settings. \"{link}\" forgets it, your words stay.";
/// Under the row: forgets only this hand.
pub const TAKE_BACK: &str = "Take back the hand";
pub const TAKE_BACK_CARD: &str = "Forgets only this hand. Your words and the other settings stay.";

/// Several handwritings at once: only their hand can be picked.
pub const SEVERAL_CARD: &str = "Gives all selected handwritings the same hand. To change the words or the size, select one alone.";
pub const SEVERAL_NOTE: &str = "Select one alone to change its words.";
pub const APPLY_SEVERAL_CARD: &str = "Writes the selected handwritings anew with the hand you picked. One Undo brings the old ones back.\nIt takes a few seconds for each line, and nothing changes on the mat before all of it is written.";
pub const DISCARD_SEVERAL_CARD: &str = "Forgets the hand you picked here. Words you typed stay.";
/// Why Apply is dimmed for several.
pub const NOTHING_PICKED: &str = "Nothing changed yet. Pick another hand first.";

/// The buttons' cards.
pub const APPLY_CARD: &str = "Writes what you changed. Only lines with new words are written again, the others keep their strokes.\nIt takes a few seconds for each line, and you can go on working.";
/// The same when the hand or the neatness changes.
pub const APPLY_ALL_CARD: &str = "Writes what you changed. Another hand or another Neatness writes all lines anew.\nIt takes a few seconds for each line, and you can go on working. One Undo brings the old lines back.";
/// The same for a new handwriting.
pub const APPLY_NEW_CARD: &str =
    "Writes your words by hand. It takes a few seconds for each line, and you can go on working.";
pub const AGAIN_CARD: &str = "Writes the same words once more. Every try looks a little different, like a real hand. Undo brings the old one back.";
pub const STOP_CARD: &str = "Stops writing. The old writing comes back, your words stay here.";
/// The same for a new handwriting, which has no old writing.
pub const STOP_NEW_CARD: &str = "Stops writing. Your words stay here.";
pub const STOP_AGENT_CARD: &str = "Stops the agent's writing. Nothing changes on the mat.";
pub const AGENT_CARD: &str = "An AI agent writes by hand in one of your projects. Yours waits until this one is done.\nOne handwriting is written at a time. Stop ends it, and nothing changes on the mat.";
pub const CONVERT_CARD: &str = crate::ui::tools::CONVERT_CARD;

pub const DISCARD_CARD: &str = "Forgets what you changed here and shows the writing as it is.";
/// The same for a new handwriting.
pub const DISCARD_NEW_CARD: &str =
    "Forgets these words and takes the marker off the mat. Nothing was written yet.";
pub const STOP_OWN_CARD: &str =
    "Stops writing. The old writing comes back, and your words wait in the Handwriting section.";
/// The same for a new handwriting.
pub const STOP_OWN_NEW_CARD: &str = "Stops writing. Your words wait in the Handwriting section.";
pub const OWN_CARD: &str = "FlatCraft writes your words by hand. You can go on working. Select the handwriting to see its words.";
/// The same for a new handwriting: only its marker is on the mat.
pub const OWN_NEW_CARD: &str = "FlatCraft writes your words by hand. You can go on working. Click on the empty mat to see its words.";

/// Why something is dimmed.
pub const NOTHING_CHANGED: &str = "Nothing changed yet. Edit the words or a setting first.";
pub const APPLY_FIRST: &str = "Apply your changes first.";
/// Why Write it again is dimmed for a new handwriting.
pub const NOTHING_TO_REPEAT: &str =
    "Nothing is written here yet. Type your words and press Apply first.";
pub const AGENT_WRITES: &str =
    "An agent is writing by hand right now. {button} works again when it is done.";
pub const OTHER_WRITES: &str =
    "FlatCraft is writing another handwriting. {button} works again when it is done.";
pub const MOVES: &str = "FlatCraft moves the lines. {button} works again in a moment.";
/// The accessible name of the progress bar.
pub const PROGRESS: &str = "Writing progress";
pub const STOPPING: &str = "Stopping...";
pub const FIELDS_WAIT: &str = "FlatCraft is writing. Press Stop to change something.";
/// Also for Break apart.
pub const CONVERT_WAITS: &str = "Wait until the writing is done, or press Stop.";

/// The notes.
/// In place of the engine's `STOPPED_FIRST` for a new handwriting.
pub const STOPPED_NEW: &str = "Stopped. Your words are still here.";
pub const LOADING: &str = "Getting the pen ready...";
pub const NOT_WRITTEN: &str = "Not written yet";
pub const TWO_HANDS: &str = "These lines come from different handwriting models. Write it again gives them all the same hand.";
pub const OUTLINE_ONLY: &str =
    "Only its outline is cut. The outline follows when you change the words.";
/// The object itself is cut with a knife; the card says all of it.
pub const PEN_ONLY: &str = "Made for a pen, but its step cuts with a blade. Move it into a step with a pen, or use Offset to cut the words out of vinyl.";
/// The way to a pen, in the card of [`PEN_ONLY`].
pub const PEN_HOW: &str = "\nTo write with a pen, right-click it, then Move to step, New step. Click on the empty mat and set Tool to Pen in the Job card.";
/// [`PEN_ONLY`] while the project has one step: the Tool row of the Job
/// card makes it a pen step.
pub const PEN_ONLY_ONE_STEP: &str = "Made for a pen, but its step cuts with a blade. Click on the empty mat and set Tool to Pen in the Job card, or move it into a new step with a pen. To cut the words out of vinyl, use Offset.";
/// The way to a pen with one step, in the card of [`PEN_ONLY_ONE_STEP`].
pub const PEN_HOW_ONE_STEP: &str = "\nFor a pen, click the empty mat and set Tool to Pen in the Job card. That draws the whole step: to cut other things, move it to a new step first.";
/// More was typed or pasted than the field takes.
pub const PASTE_CUT: &str =
    "The field holds at most 20000 characters. The end of what you added is missing.";
/// The field cannot show all the words of the object.
pub const CUT_SHORT: &str = "The field shows only the first 20000 characters. If you change them and press Apply, the rest is gone. Undo brings it back.";

/// The most characters that name a handwriting in a note.
const FIRST_WORDS: usize = 24;

/// The rows of the Words field.
const WORDS_ROWS: usize = metrics::HANDWRITING_LINES;

/// How wide the progress is in the app bar.
pub const PROGRESS_W: f32 = 64.0;

/// Stop takes no click before the writing ran for so long, in seconds: it
/// belongs to the click on Apply. Longer than a double-click takes.
const STOP_WAITS: f64 = 0.5;

/// "Writing line 2 of 3", counting only the lines that are written.
pub fn writing_note(line: usize, lines: usize) -> String {
    match lines {
        1 => "Writing one line".into(),
        _ => format!("Writing line {line} of {lines}"),
    }
}

/// What an agent does: "An agent is writing by hand, line 2".
pub fn agent_note(agent: &AgentWriting) -> String {
    match (agent.stopping(), agent.line()) {
        (true, _) => STOPPING.into(),
        (_, 0) => "An agent is writing by hand".into(),
        (_, line) => format!("An agent is writing by hand, line {line}"),
    }
}

/// "Line 2 may be hard to read. Write it again for another try.", with the
/// models in it when they differ.
fn hard_note(h: &Handwriting, models: bool) -> Option<String> {
    let lines = h.lines.iter().zip(1..).filter(|(l, _)| l.hard_to_read);
    let numbers: Vec<String> = lines.map(|(_, n)| n.to_string()).collect();
    let which = match numbers.as_slice() {
        [] => return models.then(|| TWO_HANDS.into()),
        [one] => format!("Line {one}"),
        [first @ .., last] => format!("Lines {} and {last}", first.join(", ")),
    };
    let models = match models {
        true => ", and the lines come from different models",
        false => "",
    };
    Some(format!(
        "{which} may be hard to read{models}. Write it again for another try."
    ))
}

/// Whether the object itself is cut, in a step with a knife.
pub fn cut_by_knife(o: &ObjView, snap: &Snapshot) -> bool {
    let knife = |step: u32| {
        let mut steps = snap.steps.iter();
        steps.any(|s| s.id == step && s.tool == Tool::Blade)
    };
    o.is_cut() && knife(o.step)
}

/// How many notes show at once. The next one comes when the first is
/// solved.
const NOTES: usize = 2;

/// The notes on `o`, in their order. Those about the writing it has are no
/// help while something `differs`.
pub fn notes(snap: &Snapshot, o: &ObjView, differs: bool) -> Vec<String> {
    let Some(h) = &o.handwriting else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if !differs {
        out.extend(hard_note(h, hands::is_mixed(h, &snap.hands)));
    }
    let outline = o.greyed_by.and_then(|id| snap.object(id));
    if cut_by_knife(o, snap) {
        let note = if job::several(snap) {
            PEN_ONLY
        } else {
            PEN_ONLY_ONE_STEP
        };
        out.push(note.into());
    } else if outline.is_some_and(|line| cut_by_knife(line, snap)) {
        out.push(OUTLINE_ONLY.into());
    }
    out
}

/// "8 mm · 2 lines".
pub fn summary(f: &Fields) -> String {
    let lines = f.words.split('\n').count();
    let size = tools::trim_number((f.size_mm * 10.0).round() / 10.0);
    let word = if lines == 1 { "line" } else { "lines" };
    format!("{size} mm · {lines} {word}")
}

/// The section, for the handwriting that is selected alone or the new one
/// of the draft. Draws nothing without one.
pub(in crate::ui) fn section(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    hands: &mut Env<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let state = &mut st.handwriting;
    let o = picked(snap);
    let of = match o {
        Some(o) => Of::Object(o.id),
        None => match state.waiting(snap) {
            Some(d) => d.of,
            None => return,
        },
    };
    if state.to_words == Some(of) {
        blocks::set_open(ui.ctx(), SECTION, true);
    }
    let writes = state.writes(snap, of);
    let draft = state.draft_of(snap, of);
    let fields = Fields::of(o, snap.handwriting_defaults).with(&draft);
    // A fresh marker has nothing to write or to discard yet.
    let differs = !writes && draft.has_changes() && draft.ask(o, &snap.hands).is_some();
    let linked = o.and_then(|o| o.link_group);
    let card = if linked.is_some_and(|g| snap.group_size(g) > 1) {
        crate::ui::groups::with_note(SECTION_CARD, &format!(" {}", text::LINKED_CARD))
    } else if o.is_none() {
        MARKER_CARD.to_string()
    } else {
        SECTION_CARD.to_string()
    };
    let live = if differs { NOT_WRITTEN } else { "" };
    let folded = if differs {
        format!("{} · {NOT_WRITTEN}", summary(&fields))
    } else {
        summary(&fields)
    };
    blocks::section_live_named(ui, SECTION, TITLE, NAME, &card, &folded, live, true, |ui| {
        body(ui, state, snap, hands, o, draft, fields, writes, t, actions)
    });
    // With one step the Tool row of the job comes next, without a header.
    if o.is_none() && !job::several(snap) {
        blocks::rule(ui);
    }
}

#[allow(clippy::too_many_arguments)]
fn body(
    ui: &mut Ui,
    state: &mut State,
    snap: &Snapshot,
    hands: &mut Env<'_>,
    o: Option<&ObjView>,
    mut draft: Draft,
    fields: Fields,
    writes: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    state.shows_fields(snap, draft.of);
    let before = draft.clone();
    blocks::labels(ui, &ROWS);
    let wait = writes.then_some(FIELDS_WAIT);
    let salt = |field: &'static str| {
        (
            "flatcraft-handwriting",
            snap.doc_id,
            salt_of(draft.of),
            field,
        )
    };
    let own = Fields::of(o, snap.handwriting_defaults);
    let this = (snap.doc_id, draft.of);

    let to_words = state.to_words.take_if(|w| *w == draft.of).is_some();
    let (words, cut) = words_row(ui, salt(WORDS), &fields.words, wait, to_words);
    if cut {
        state.too_long = Some(this);
    } else if words.is_some() {
        state.too_long = None;
    }
    if let Some(words) = words {
        draft.words = (words != own.words).then_some(words);
    }

    let whose = draft.whose(o, &snap.hands);
    let its_own = Draft::new(draft.doc_id, draft.of).whose(o, &snap.hands);
    let row = HandRow {
        whose: Some(&whose),
        picked: draft.hand.is_some().then_some(TAKE_BACK),
        new: o.is_none(),
        wait,
    };
    if let Some(hand) = hand_row(ui, snap, hands, &row, t, actions) {
        // The one it has already is no change. A new one has none, and the
        // one used last may be another one soon.
        let same = matches!(&its_own, Whose::Here(own) if own.id == hand.id);
        draft.hand = (o.is_none() || !same).then_some(hand);
    }
    // The list does not have the way back.
    let here = |w: &Whose| matches!(w, Whose::Here(_));
    let stuck = !here(&whose) || (o.is_some() && !here(&its_own));
    if row.picked.is_some() && stuck && !writes {
        blocks::actions_row(ui, "", TAKE_BACK_CARD, |ui| {
            let r = ui.link(TAKE_BACK);
            set_name(ui, &r, TAKE_BACK);
            groups::card(&r, TAKE_BACK, TAKE_BACK_CARD, None, false);
            if r.clicked() {
                draft.hand = None;
            }
        });
    }

    let size = Number::new(
        Field::length()
            .positive()
            .range(*SIZE_MM.start(), *SIZE_MM.end()),
    )
    .decimals(0, 1)
    .unit("mm");
    let typed = number_row(
        ui,
        salt("size"),
        "Size",
        SIZE_CARD,
        fields.size_mm,
        size,
        wait,
    );
    // The object says its size with one decimal too.
    let tenths = |v: f64| (v * 10.0).round() / 10.0;
    if let Some(v) = typed.done.map(tenths) {
        draft.size_mm = (v != own.size_mm).then_some(v);
    }
    let pending = typed.pending.map(tenths);

    let spacing = Number::new(
        Field::plain()
            .positive()
            .range(*LINE_SPACING.start(), *LINE_SPACING.end()),
    )
    .decimals(1, 2);
    let typed = number_row(
        ui,
        salt("lines"),
        "Line spacing",
        LINE_SPACING_CARD,
        fields.line_spacing,
        spacing,
        wait,
    );
    if let Some(v) = typed.done {
        draft.line_spacing = (v != own.line_spacing).then_some(v);
    }
    let pending_spacing = typed.pending;

    let kinds = [Align::Left, Align::Centre, Align::Right];
    let picked = text::choice_row(
        ui,
        "Align",
        ALIGN_CARD,
        "handwriting-align",
        &kinds.map(|a| (a, text::align_name(a).to_string())),
        &[],
        Some(fields.align),
        wait,
    );
    if let Some(a) = picked {
        draft.align = (a != own.align).then_some(a);
    }

    let typed = neatness_row(ui, salt(NEATNESS), fields.neatness, wait, t);
    if let Some(v) = typed.done {
        draft.neatness = (v != own.neatness).then_some(v);
    }

    if draft != before {
        // The reason was that of the last try.
        draft.failed = None;
        state.drafts.keep(draft.clone(), o.map(|o| &o.geometry));
        ui.ctx().request_repaint();
    }
    // A number that is still typed counts already for the buttons.
    let mut typing = draft.clone();
    typing.size_mm = pending.or(typing.size_mm);
    typing.line_spacing = pending_spacing.or(typing.line_spacing);
    typing.neatness = typed.pending.or(typing.neatness);

    buttons(ui, state, snap, o, &draft, &typing, writes, actions);
    let differs = !writes && typing.has_changes() && typing.ask(o, &snap.hands).is_some();
    if differs {
        ui.add_space(metrics::SPACE_8);
        discard(ui, state, &draft);
    }
    let dim = t.text_dim;
    progress_or_agent(ui, state, writes, t, actions);
    let mut shown: Vec<(String, egui::Color32)> = Vec::new();
    // Why Apply is dimmed, for all who do not rest the mouse on it.
    let refused = match typing.ask(o, &snap.hands).filter(|_| differs) {
        Some(ask) => refused(state, snap, o, &ask),
        None => None,
    };
    if state.stops(snap, draft.of) {
        shown.push((STOPPING.into(), dim));
    }
    if let Some(why) = refused.filter(|why| draft.failed.as_ref() != Some(why)) {
        shown.push((why, t.warn_text));
    }
    if let Some(why) = &draft.failed {
        // A stop is what the person wanted, no warning.
        shown.push(match (was_stopped(why), o) {
            (true, None) => (STOPPED_NEW.into(), dim),
            (true, Some(_)) => (why.clone(), dim),
            (false, _) => (why.clone(), t.warn_text),
        });
    }
    if state.too_long == Some(this) {
        shown.push((PASTE_CUT.into(), t.warn_text));
    }
    if fields.cut_short && draft.words.is_none() {
        shown.push((CUT_SHORT.into(), dim));
    }
    if let Some(o) = o.filter(|_| !writes) {
        let notes = notes(snap, o, differs);
        shown.extend(notes.into_iter().map(|n| (n, dim)));
    }
    for (i, (text, colour)) in shown.iter().take(NOTES).enumerate() {
        if i > 0 {
            ui.add_space(metrics::SPACE_4);
        }
        let r = blocks::note(ui, text, *colour);
        if let Some(card) = pen_note_card(text) {
            groups::card(&r, TITLE, &card, None, false);
        }
    }
    let Some(o) = o else { return };
    convert_row(ui, snap, o, writes, differs, actions);
}

/// The card of the note `note` when it says that a pen is needed.
pub fn pen_note_card(note: &str) -> Option<String> {
    let how = match note {
        PEN_ONLY => PEN_HOW,
        PEN_ONLY_ONE_STEP => PEN_HOW_ONE_STEP,
        _ => return None,
    };
    Some(format!("{FOR_A_PEN}{how} {VINYL_NEEDS_OFFSET}"))
}

/// What is written now: here, or by an agent.
fn progress_or_agent(
    ui: &mut Ui,
    state: &State,
    writes: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    if writes {
        progress(ui, state, t);
    } else if let Some(agent) = &state.agent {
        let end = if agent.stopping() { "" } else { "." };
        blocks::note(ui, &format!("{}{end}", agent_note(agent)), t.text_dim);
        blocks::actions_row(ui, "", SECTION_CARD, |ui| {
            stop_agent(ui, agent, actions);
        });
    }
}

/// What the Hand row shows.
struct HandRow<'a> {
    /// `None` is "Mixed".
    whose: Option<&'a Whose>,
    /// It wrote nothing here yet; the link that forgets it.
    picked: Option<&'static str>,
    /// For a new handwriting.
    new: bool,
    /// Why nothing can be picked now.
    wait: Option<&'a str>,
}

/// The Hand row. Gives the hand that was picked.
fn hand_row(
    ui: &mut Ui,
    snap: &Snapshot,
    env: &mut Env<'_>,
    row: &HandRow<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> Option<HandRef> {
    let wait = row.wait;
    let here = match row.whose {
        Some(Whose::Here(hand)) => Some(hand),
        _ => None,
    };
    let (label, lost) = match row.whose {
        None => ("Mixed".into(), None),
        Some(Whose::Here(hand)) => (hand.name.clone(), None),
        Some(Whose::NotHere(name)) => (
            NOT_ON_THIS_COMPUTER.replace("{name}", name),
            Some(match row.picked {
                Some(link) => (
                    PICK_GONE,
                    PICK_GONE_CARD.replace("{name}", name),
                    PICK_GONE_HOW.replace("{link}", link),
                ),
                None => (
                    NOT_HERE,
                    NOT_HERE_CARD.replace("{name}", name),
                    NOT_HERE_HOW.into(),
                ),
            }),
        ),
        Some(Whose::NotKnown) => (
            NOT_KNOWN_NAME.into(),
            Some((NOT_KNOWN, NOT_KNOWN.into(), NOT_KNOWN_HOW.into())),
        ),
    };
    let about = if row.new { HAND_NEW_CARD } else { HAND_CARD };
    let card = match &lost {
        // The button may cut the name.
        Some((_, says, how)) => {
            let card = crate::ui::groups::with_more(about, how);
            crate::ui::groups::with_note(&card, &format!("\n\n{says}"))
        }
        None => about.into(),
    };
    let mut picked = None;
    blocks::row_dimmed(ui, HAND, &card, wait, None, |ui| {
        ui.add_enabled_ui(wait.is_none(), |ui| {
            let (r, pick) = hand_picker::show(ui, &snap.hands, env, &label, here);
            picked = pick;
            r
        })
        .inner
    });
    if let Some((note, ..)) = lost {
        // The button may be too narrow for all of it.
        blocks::note(ui, note, t.text_dim);
        ui.add_space(metrics::SPACE_4);
    }
    match picked? {
        Pick::Hand(hand) => Some(hand),
        Pick::Add => {
            actions.push(Action::ShowHands);
            None
        }
    }
}

/// The section while several handwritings are selected and nothing else:
/// they get one hand together, in one undo step.
pub(in crate::ui) fn several_section(
    ui: &mut Ui,
    st: &mut PrepareState,
    snap: &Snapshot,
    env: &mut Env<'_>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let state = &mut st.handwriting;
    // Linked copies are one handwriting.
    let mut all: Vec<&ObjView> = Vec::new();
    for o in several(snap) {
        let of = Of::Object(o.id);
        if !all.iter().any(|x| same(snap, Of::Object(x.id), of)) {
            all.push(o);
        }
    }
    let writes = all.iter().any(|o| state.writes(snap, Of::Object(o.id)));
    let differs = !writes && !hand_asks(state, snap, &all).is_empty();
    let count = format!("{} handwritings", snap.selection.len());
    let live = if differs { NOT_WRITTEN } else { "" };
    let folded = match differs {
        true => format!("{count} · {NOT_WRITTEN}"),
        false => count,
    };
    let card = SEVERAL_CARD;
    blocks::section_live_named(ui, SECTION, TITLE, NAME, card, &folded, live, true, |ui| {
        several_body(ui, state, snap, env, &all, writes, t, actions);
    });
}

/// What Apply asks for: the picked hand of each one that has another.
fn hand_asks<'a>(state: &State, snap: &Snapshot, all: &[&'a ObjView]) -> Vec<(&'a ObjView, Ask)> {
    let ask = |o: &&'a ObjView| {
        let hand = state.draft_of(snap, Of::Object(o.id)).hand?;
        let target = Target::Change(flatcraft_core::document::ObjectId(o.id));
        let ask = Ask {
            hand: Some(hand),
            ..Ask::new(target)
        };
        Some((*o, ask))
    };
    all.iter().filter_map(ask).collect()
}

#[allow(clippy::too_many_arguments)]
fn several_body(
    ui: &mut Ui,
    state: &mut State,
    snap: &Snapshot,
    env: &mut Env<'_>,
    all: &[&ObjView],
    writes: bool,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    for o in all {
        state.shows_fields(snap, Of::Object(o.id));
    }
    blocks::labels(ui, &[HAND]);
    let whose = |o: &&ObjView| {
        let draft = state.draft_of(snap, Of::Object(o.id));
        draft.whose(Some(o), &snap.hands)
    };
    let mut every = all.iter().map(whose);
    let first = every.next();
    let common = first.filter(|first| every.all(|w| w == *first));
    let wait = writes.then_some(FIELDS_WAIT);
    let picked = |o: &&ObjView| state.draft_of(snap, Of::Object(o.id)).hand.is_some();
    let row = HandRow {
        whose: common.as_ref(),
        // One without a pick has it as its own: its lines are from it.
        picked: all.iter().all(picked).then_some(DISCARD),
        new: false,
        wait,
    };
    if let Some(hand) = hand_row(ui, snap, env, &row, t, actions) {
        for o in all {
            let mut draft = state.draft_of(snap, Of::Object(o.id));
            let own = Draft::new(draft.doc_id, draft.of).whose(Some(o), &snap.hands);
            let its_own = matches!(own, Whose::Here(own) if own.id == hand.id);
            draft.hand = (!its_own).then(|| hand.clone());
            draft.failed = None;
            state.drafts.keep(draft, Some(&o.geometry));
        }
        ui.ctx().request_repaint();
    }
    blocks::note(ui, SEVERAL_NOTE, t.text_dim);
    ui.add_space(metrics::SPACE_4);

    let asks = hand_asks(state, snap, all);
    let wrong = wrong_ones(state, snap, &asks);
    if writes {
        blocks::actions_row(ui, "", SEVERAL_CARD, |ui| {
            stop_own(ui, state, STOP, STOP_CARD, actions);
        });
    } else {
        let mut why = asks.is_empty().then(|| NOTHING_PICKED.to_string());
        why = why.or_else(|| wrong.first().map(|(_, named)| named.clone()));
        for (o, ask) in &asks {
            why = why.or_else(|| why_not(state, snap, Some(o), ask, APPLY));
        }
        blocks::actions_row(ui, "", SEVERAL_CARD, |ui| {
            let r = ui.add_enabled(why.is_none(), egui::Button::new(APPLY));
            set_name(ui, &r, APPLY);
            groups::card(&r, APPLY, APPLY_SEVERAL_CARD, why.as_deref(), false);
            if r.clicked() && !repeats(ui) {
                let asks = asks.iter().map(|(_, ask)| ask.clone()).collect();
                let doc_id = snap.doc_id;
                actions.push(Action::WriteByHand { doc_id, asks });
            }
        });
    }
    if !writes && !asks.is_empty() {
        ui.add_space(metrics::SPACE_8);
        blocks::actions_row(ui, "", SEVERAL_CARD, |ui| {
            let r = ui.link(DISCARD);
            set_name(ui, &r, DISCARD);
            groups::card(&r, DISCARD, DISCARD_SEVERAL_CARD, None, false);
            if r.clicked() {
                for o in all {
                    let of = Of::Object(o.id);
                    state.drafts.change(snap.doc_id, of, |d| {
                        d.hand = None;
                        d.failed = None;
                    });
                }
                ui.ctx().request_repaint();
            }
        });
    }
    progress_or_agent(ui, state, writes, t, actions);
    if writes {
        return;
    }
    let mut shown: Vec<(String, egui::Color32)> = Vec::new();
    let mut add = |note: String, ink| {
        if !shown.iter().any(|(there, _)| *there == note) {
            shown.push((note, ink));
        }
    };
    if (all.iter()).any(|o| state.stops(snap, Of::Object(o.id))) {
        add(STOPPING.into(), t.text_dim);
    }
    for (_, named) in &wrong {
        add(named.clone(), t.warn_text);
    }
    for o in all {
        let failed = state.draft_of(snap, Of::Object(o.id)).failed;
        // What is still wrong is told above, with a name.
        let told = |failed: &String| wrong.iter().any(|(why, _)| why == failed);
        if let Some(why) = failed.filter(|failed| !told(failed)) {
            let ink = match was_stopped(&why) {
                true => t.text_dim,
                false => t.warn_text,
            };
            add(why, ink);
        }
    }
    for (i, (note, ink)) in shown.iter().take(NOTES).enumerate() {
        if i > 0 {
            ui.add_space(metrics::SPACE_4);
        }
        blocks::note(ui, note, *ink);
    }
}

/// Why some of `asks` cannot be written: the reason, and the same with the
/// first words of the handwriting it is about. What is wrong with all of
/// them needs no name.
fn wrong_ones(
    state: &mut State,
    snap: &Snapshot,
    asks: &[(&ObjView, Ask)],
) -> Vec<(String, String)> {
    let mut wrong = Vec::new();
    for (o, ask) in asks {
        if let Some(why) = refused(state, snap, Some(o), ask) {
            wrong.push((*o, why));
        }
    }
    let first = wrong.first().map(|(_, why)| why.clone());
    let all = asks.len() > 1
        && wrong.len() == asks.len()
        && wrong.iter().all(|(_, why)| Some(why) == first.as_ref());
    let named = |(o, why): (&ObjView, String)| {
        let words = o.handwriting.as_ref().map(first_words);
        match words.filter(|_| !all) {
            Some(words) => (why.clone(), format!("\"{words}\": {why}")),
            None => (why.clone(), why),
        }
    };
    wrong.into_iter().map(named).collect()
}

/// The first words of `h`, enough to know it by.
fn first_words(h: &Handwriting) -> String {
    let mut lines = h.lines.iter().map(|l| l.words.trim());
    let line = lines.find(|l| !l.is_empty()).unwrap_or_default();
    match line.char_indices().nth(FIRST_WORDS) {
        Some((end, _)) => {
            let cut = &line[..end];
            // Not in the middle of a word, when there are several.
            let whole = cut.rfind(' ').filter(|_| !line[end..].starts_with(' '));
            format!(
                "{}...",
                cut[..whole.unwrap_or(end)].trim_end_matches(|c: char| !c.is_alphanumeric())
            )
        }
        None => line.to_owned(),
    }
}

/// Throws away what was typed.
fn discard(ui: &mut Ui, state: &mut State, draft: &Draft) {
    blocks::actions_row(ui, "", SECTION_CARD, |ui| {
        let r = ui.link(DISCARD);
        set_name(ui, &r, DISCARD);
        let card = match draft.of {
            Of::New { .. } => DISCARD_NEW_CARD,
            Of::Object(_) => DISCARD_CARD,
        };
        groups::card(&r, DISCARD, card, None, false);
        // A number that is still typed is left first, then all of it goes.
        if calc::click(ui, &r) {
            state.drafts.discard(draft.doc_id, draft.of);
            state.too_long = None;
            ui.ctx().request_repaint();
        }
    });
}

/// A key that is held down: it belongs to its first press.
fn held(ui: &Ui) -> bool {
    let held = |e: &egui::Event| {
        matches!(
            e,
            egui::Event::Key {
                key: egui::Key::Enter | egui::Key::Space,
                pressed: true,
                repeat: true,
                ..
            }
        )
    };
    ui.input(|i| i.events.iter().any(held))
}

/// The rest of a double-click or a held key: it belongs to what the first
/// click did.
fn repeats(ui: &Ui) -> bool {
    let button = egui::PointerButton::Primary;
    let clicks = ui.input(|i| {
        i.pointer.button_double_clicked(button) || i.pointer.button_triple_clicked(button)
    });
    clicks || held(ui)
}

/// The button that stops the person's own writing.
fn stop_own(
    ui: &mut Ui,
    state: &State,
    name: &str,
    card: &str,
    actions: &mut Vec<Action>,
) -> egui::Response {
    let r = ui.button(STOP);
    set_name(ui, &r, name);
    groups::card(&r, name, card, None, false);
    // Not `repeats`: somebody who clicks fast wants it to stop.
    if r.clicked() && !held(ui) && state.runs_for(ui.ctx()) >= STOP_WAITS {
        actions.push(Action::StopWriting);
    }
    r
}

/// The person's own writing in the app bar, from right to left, while the
/// section does not show it. `other` is its project when another one is
/// shown. Gives the places of its parts.
pub fn own_writing(
    ui: &mut Ui,
    state: &State,
    other: Option<&str>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> Vec<egui::Rect> {
    let Some(run) = state.elsewhere() else {
        return Vec::new();
    };
    let (stop_card, card) = match run.object {
        Some(_) => (STOP_OWN_CARD, OWN_CARD),
        None => (STOP_OWN_NEW_CARD, OWN_NEW_CARD),
    };
    let stop = stop_own(ui, state, STOP_OWN, stop_card, actions);
    ui.add_space(metrics::SPACE_4);
    let bar = progress_bar(ui, &run, PROGRESS_W, t);
    ui.add_space(metrics::SPACE_4);
    let text = line_note(&run);
    let note = ui.label(egui::RichText::new(text.as_str()).color(t.text_dim));
    let card = match other {
        Some(name) => crate::ui::groups::with_note(card, &format!(" It is in the project {name}.")),
        None => card.to_owned(),
    };
    groups::card(&note, &text, &card, None, false);
    vec![stop.rect, bar.rect, note.rect]
}

/// What tells the edits of two drafts apart.
fn salt_of(of: Of) -> Option<u64> {
    match of {
        Of::New { .. } => None,
        Of::Object(id) => Some(id),
    }
}

/// Apply and Write it again; Stop while it writes.
#[allow(clippy::too_many_arguments)]
fn buttons(
    ui: &mut Ui,
    state: &mut State,
    snap: &Snapshot,
    o: Option<&ObjView>,
    draft: &Draft,
    typing: &Draft,
    writes: bool,
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    if writes {
        blocks::actions_row(ui, "", SECTION_CARD, |ui| {
            let card = if o.is_some() {
                STOP_CARD
            } else {
                STOP_NEW_CARD
            };
            stop_own(ui, state, STOP, card, actions);
        });
        return;
    }
    let changes = typing.ask(o, &snap.hands);
    let apply_why = match &changes {
        None => Some(NOTHING_CHANGED.to_string()),
        Some(ask) => why_not(state, snap, o, ask, APPLY),
    };
    let all_lines = typing.hand.is_some() || typing.neatness.is_some();
    let apply_card = match (o, all_lines) {
        (None, _) => APPLY_NEW_CARD,
        (Some(_), true) => APPLY_ALL_CARD,
        (Some(_), false) => APPLY_CARD,
    };
    let again = o.map(|o| Ask {
        again: true,
        ..Ask::new(Target::Change(flatcraft_core::document::ObjectId(o.id)))
    });
    let again_why = match (&changes, &again) {
        (None, Some(ask)) => why_not(state, snap, o, ask, AGAIN),
        (_, None) => Some(NOTHING_TO_REPEAT.to_string()),
        _ => Some(APPLY_FIRST.to_string()),
    };
    blocks::actions_row(ui, "", SECTION_CARD, |ui| {
        for (name, card, why, ask) in [
            (APPLY, apply_card, apply_why, draft.ask(o, &snap.hands)),
            (AGAIN, AGAIN_CARD, again_why, again),
        ] {
            let r = ui.add_enabled(why.is_none(), egui::Button::new(name));
            set_name(ui, &r, name);
            groups::card(&r, name, card, why.as_deref(), false);
            // A number that is still typed counts first.
            if !(r.clicked() && repeats(ui))
                && calc::click(ui, &r)
                && let Some(ask) = ask
            {
                let asks = vec![ask];
                actions.push(Action::WriteByHand { doc_id, asks });
            }
        }
    });
}

/// What is wrong with `ask` itself, or that there is no model for it. Not
/// that it has to wait for somebody, and not that the words are missing:
/// they are about to be typed.
fn refused(state: &mut State, snap: &Snapshot, o: Option<&ObjView>, ask: &Ask) -> Option<String> {
    match state.check(snap, o, ask) {
        Ok(hand) => hand.and_then(|hand| cannot_write(snap, &hand).map(str::to_owned)),
        Err(why) => (why != EMPTY).then_some(why),
    }
}

/// Why `ask` cannot be written now, for the button `button`.
fn why_not(
    state: &mut State,
    snap: &Snapshot,
    o: Option<&ObjView>,
    ask: &Ask,
    button: &str,
) -> Option<String> {
    let hand = match state.check(snap, o, ask) {
        Ok(hand) => hand,
        Err(why) => return Some(why),
    };
    if state.worker.stopping() {
        return Some(STOPPING.into());
    }
    if let Some(run) = state.worker.running() {
        let why = if run.new_lines { OTHER_WRITES } else { MOVES };
        return Some(why.replace("{button}", button));
    }
    // Without new lines it needs neither a model nor its turn.
    let hand = hand?;
    let model = cannot_write(snap, &hand);
    let agent = || state.agent.is_some().then_some(AGENT_WRITES);
    let why = model.or_else(agent)?;
    Some(why.replace("{button}", button))
}

/// How far the writing is.
fn progress(ui: &mut Ui, state: &State, t: &Tokens) {
    let Some(run) = state.worker.running() else {
        return;
    };
    blocks::note(ui, &line_note(&run), t.text_dim);
    ui.add_space(metrics::SPACE_4);
    progress_bar(ui, &run, ui.available_width(), t);
    ui.add_space(metrics::SPACE_4);
}

/// The line at work, or that the model loads.
fn line_note(run: &Running<'_>) -> String {
    match run.loading {
        true => LOADING.into(),
        false => writing_note(run.new_line, run.new_count),
    }
}

fn progress_bar(ui: &mut Ui, run: &Running<'_>, width: f32, t: &Tokens) -> egui::Response {
    let bar = egui::ProgressBar::new(run.progress as f32)
        .desired_width(width)
        .desired_height(metrics::SPACE_4)
        .fill(t.accent_layout);
    let r = ui.add(bar);
    set_name(ui, &r, PROGRESS);
    r
}

/// The button that stops an agent, here and in the app bar.
pub fn stop_agent(ui: &mut Ui, agent: &AgentWriting, actions: &mut Vec<Action>) -> egui::Response {
    let stopping = agent.stopping();
    let r = ui.add_enabled(!stopping, egui::Button::new(STOP));
    set_name(ui, &r, STOP_AGENT);
    let why = stopping.then_some(STOPPING);
    groups::card(&r, STOP, STOP_AGENT_CARD, why, false);
    if r.clicked() {
        actions.push(Action::StopAgentWriting);
    }
    r
}

fn convert_row(
    ui: &mut Ui,
    snap: &Snapshot,
    o: &ObjView,
    writes: bool,
    differs: bool,
    actions: &mut Vec<Action>,
) {
    let ids = [o.id];
    let act = tools::Act::ConvertToPaths;
    let why = writes
        .then_some(CONVERT_WAITS)
        .or(differs.then_some(APPLY_FIRST))
        .or_else(|| super::super::auto_group::auto_refusal_for(snap, act, &ids))
        .or_else(|| {
            let projected = o.projection.is_some();
            projected.then_some(flatcraft_engine::projection::TO_PATHS)
        });
    blocks::actions_row(ui, "", SECTION_CARD, |ui| {
        let r = ui.add_enabled(why.is_none(), egui::Button::new(CONVERT));
        set_name(ui, &r, CONVERT);
        groups::card(&r, CONVERT, CONVERT_CARD, why, false);
        if r.clicked() && why.is_none() {
            actions.push(tools::convert_to_paths_action(snap.doc_id, &ids));
        }
    });
}

/// What a row with a number gave this frame.
struct Typed {
    /// The value that counts from now on.
    done: Option<f64>,
    /// One that is typed and would count when the field is left.
    pending: Option<f64>,
}

type Salt = (&'static str, u64, Option<u64>, &'static str);

fn number_row(
    ui: &mut Ui,
    salt: Salt,
    label: &str,
    card: &str,
    value: f64,
    spec: Number<'_>,
    why: Option<&str>,
) -> Typed {
    let mut v = value;
    let mut out = Typed {
        done: None,
        pending: None,
    };
    let kind = if spec.unit.is_empty() {
        Kind::Plain
    } else {
        Kind::Length
    };
    blocks::row_dimmed(ui, label, &calc::with_hint(card, kind), why, None, |ui| {
        let unit = match spec.unit {
            "" => 0.0,
            unit => text::unit_width(ui, unit) + ui.spacing().item_spacing.x,
        };
        let spec = spec.width(ui.available_width() - unit);
        let (r, typed) = calc::number(ui, salt, why.is_none(), &mut v, &spec);
        out.done = typed.then_some(v);
        out.pending = calc::typed(ui.ctx(), r.id, &spec).and_then(Result::ok);
        r
    });
    out
}

/// The Neatness row: a slider from wild to neat with its number, 0 to 100.
fn neatness_row(ui: &mut Ui, salt: Salt, value: f64, why: Option<&str>, t: &Tokens) -> Typed {
    let percent = (value * 100.0).round() as i32;
    let mut v = percent;
    let mut out = Typed {
        done: None,
        pending: None,
    };
    let share = |v: i32| f64::from(v) / 100.0;
    let card = calc::with_hint(NEATNESS_CARD, Kind::Plain);
    let mut track = egui::Rect::NOTHING;
    blocks::row_dimmed(ui, NEATNESS, &card, why, None, |ui| {
        let digits = text::unit_width(ui, "100") + 2.0 * metrics::FIELD_MARGIN.x;
        ui.spacing_mut().slider_width =
            (ui.available_width() - digits - metrics::SPACE_8).max(metrics::CONTROL);
        let spec = Number::new(Field::plain().integer()).width(digits);
        let (slider, field, changed) =
            calc::slider(ui, salt, why.is_none(), &mut v, 0..=100, &spec);
        set_name(ui, &field, NEATNESS_VALUE);
        groups::card(&field, NEATNESS, &card, why, false);
        out.done = (changed && v != percent).then(|| share(v));
        out.pending = calc::typed(ui.ctx(), field.id, &spec)
            .and_then(Result::ok)
            .map(share);
        track = slider.rect;
        slider
    });
    // What its two ends are, right under them.
    let font = metrics::small();
    let h = metrics::line_height(ui, &font);
    let (line, _) = ui.allocate_exact_size(vec2(ui.available_width(), h), egui::Sense::hover());
    let [wild, neat] = NEATNESS_ENDS;
    let [wild, neat] = [wild, neat].map(|word| {
        ui.painter()
            .layout_no_wrap(word.to_owned(), font.clone(), t.text_dim)
    });
    // In a very narrow panel they would lie on each other.
    if ends_fit(track.width(), [wild.size().x, neat.size().x]) {
        let end = egui::pos2(track.right() - neat.size().x, line.top());
        let start = egui::pos2(track.left(), line.top());
        ui.painter().galley(start, wild, t.text_dim);
        ui.painter().galley(end, neat, t.text_dim);
    }
    ui.add_space(metrics::SPACE_4);
    out
}

/// Whether the words under the two ends of the slider, so wide, have room
/// next to each other under a track of this width.
pub fn ends_fit(track: f32, ends: [f32; 2]) -> bool {
    ends[0] + metrics::SPACE_4 + ends[1] <= track
}

/// The field with the words; what it holds when that changed, and whether
/// the end of what was typed or pasted did not fit. With `to_words` it gets the keys, the cursor after the last word.
fn words_row(
    ui: &mut Ui,
    salt: Salt,
    words: &str,
    why: Option<&str>,
    to_words: bool,
) -> (Option<String>, bool) {
    let before = words.chars().count();
    let mut words = words.to_owned();
    let field = text::WordsField {
        id: egui::Id::unique(salt),
        label: WORDS,
        name: WORDS,
        card: WORDS_CARD,
        rows: WORDS_ROWS,
        max_chars: MAX_SHOWN,
        why,
    };
    let picked = egui::TextEdit::load_state(ui.ctx(), field.id)
        .and_then(|s| s.cursor.char_range())
        .map_or(0, |c| {
            let range = c.as_sorted_char_range();
            range.end.0 - range.start.0
        });
    let r = text::words_field(ui, &field, &mut words);
    let added = |e: &egui::Event| match e {
        egui::Event::Paste(s) | egui::Event::Text(s) => s.chars().count(),
        egui::Event::Ime(egui::ImeEvent::Commit(s)) => s.chars().count(),
        _ => 0,
    };
    let added: usize = ui.input(|i| i.events.iter().map(added).sum());
    let cut = r.has_focus() && added > 0 && before.saturating_sub(picked) + added > MAX_SHOWN;
    if to_words && why.is_none() {
        let mut state = egui::TextEdit::load_state(ui.ctx(), r.id).unwrap_or_default();
        let end = egui::text::CCursor::new(words.chars().count());
        let end = egui::text::CCursorRange::one(end);
        state.cursor.set_char_range(Some(end));
        state.store(ui.ctx(), r.id);
        r.request_focus();
        r.scroll_to_me(None);
    }
    (r.changed().then_some(words), cut)
}
