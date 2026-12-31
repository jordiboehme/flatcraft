//! Writing by hand: `object.handwriting`, `object.set_handwriting`, and the
//! `handwriting` block of `document.state`.
//!
//! The network needs seconds for each line, so whoever shares the session
//! runs both through [`crate::unlocked::execute`], which writes without the
//! session lock. `Command::run` writes too, for a caller that owns its
//! session (tests).

use flatcraft_core::document::{Object, ObjectId};
use flatcraft_core::handwriting::Handwriting;
use serde::Deserialize;
use serde_json::{Value, json};

use super::command;
use super::text::{AlignParam, PointParam};
use crate::handwriting::hands::{self, Hands, Whose};
use crate::handwriting::write::{CHANGE, NEW, begin, hard_lines, write};
use crate::handwriting::{Ask, Target, size_now};
use crate::session::{CommandError, Origin, Session};

/// True for the commands that write by hand.
pub(crate) fn writes(id: &str) -> bool {
    id == NEW || id == CHANGE
}

/// What a command asks for, before the hand it names is looked up.
#[derive(Debug, Clone)]
pub(crate) struct Asked {
    ask: Ask,
    hand: Option<String>,
}

impl Asked {
    /// With the hand of the list it names.
    pub(crate) fn of(self, s: &Session) -> Result<Ask, CommandError> {
        let mut ask = self.ask;
        if let Some(name) = &self.hand {
            let hand = s.hands().named(name);
            ask.hand = Some(hand.map_err(CommandError::InvalidParams)?);
        }
        Ok(ask)
    }
}

/// What the command `id` ([`writes`]) asks for with `params`, its ranges
/// checked as [`Session::execute`] checks them.
pub(crate) fn ask(id: &str, params: Value) -> Result<Asked, CommandError> {
    if let Some(schema) = super::meta::schema_of(id)
        && let Some(why) = super::meta::out_of_range(&schema, &params)
    {
        return Err(CommandError::InvalidParams(why));
    }
    Ok(match id {
        NEW => super::parse::<WriteParams>(params)?.into(),
        _ => super::parse::<ChangeParams>(params)?.into(),
    })
}

/// The hands of `document.state`, the built-in one first.
pub(crate) fn hands_json(hands: &Hands) -> Value {
    let last = &hands.last().hand.id;
    let all = hands
        .iter()
        .map(|h| json!({ "id": h.hand.id, "name": h.hand.name, "last": h.hand.id == *last }));
    all.collect()
}

/// The `handwriting` block of `document.state`.
pub(crate) fn handwriting_json(o: &Object, h: &Handwriting, hands: &Hands) -> Value {
    let words: Vec<&str> = h.lines.iter().map(|l| &*l.words).collect();
    let mut models: Vec<&str> = Vec::new();
    for l in &h.lines {
        if !l.model.is_empty() && !models.contains(&&*l.model) {
            models.push(&l.model);
        }
    }
    let hand = match hands::of(h, hands) {
        Whose::Here(hand) => json!({ "id": hand.id, "name": hand.name, "here": true }),
        Whose::NotHere(name) => {
            let id = h.hand.as_ref().map(|h| &h.id);
            json!({ "id": id, "name": name, "here": false })
        }
        Whose::NotKnown => Value::Null,
    };
    json!({
        "hand": hand,
        "lines": words,
        "size_mm": size_now(o),
        "line_spacing": h.line_spacing,
        "align": h.align,
        "neatness": h.neatness,
        "models": models,
        "hard_to_read": hard_lines(h),
    })
}

/// All steps in a row, inside the command that runs.
fn run_ask(s: &mut Session, asked: Asked, origin: Origin) -> Result<Value, CommandError> {
    s.refresh_prefs_now();
    let job = begin(s, s.doc().id(), asked.of(s)?)?;
    let turn = match job.new_lines().is_empty() {
        true => None,
        false => Some(s.handwriter.take(origin)?),
    };
    let written = write(&job, turn.as_ref(), &|_, _| (), &|| Ok(()))?;
    // Another window may have removed the hand.
    s.refresh_prefs_now();
    job.still_fits(s)?;
    job.land(s, &written)
}

// ---------------------------------------------------------------- object.handwriting

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct WriteParams {
    /// The lines to write, at most 40 with at most 200 characters each. An empty line keeps its place.
    pub lines: Vec<String>,
    /// The starting point on the mat, mm: the left end, middle or right end of the first line's baseline, by align.
    pub at: PointParam,
    /// The height of a capital letter in mm, 1 to 500. Default: the last handwriting's size, else 8.
    pub size_mm: Option<f64>,
    /// The distance of the lines, 0.5 to 3; at 1 it is two letter heights. Default: the last handwriting's, else 1.
    #[schemars(range(min = 0.5, max = 3.0))]
    pub line_spacing: Option<f64>,
    /// How the lines line up at `at`: left, centre or right. Default: the last handwriting's, else left.
    #[schemars(with = "Option<AlignParam>")]
    pub align: Option<AlignParam>,
    /// How careful the hand is, from 0 (wild) to 1 (neat). Default: the last handwriting's, else 0.5.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub neatness: Option<f64>,
    /// The hand that writes, by its name or id, as document.state lists them under hands. Default: the one the person used last.
    pub hand: Option<String>,
}

impl From<WriteParams> for Asked {
    fn from(p: WriteParams) -> Self {
        let ask = Ask {
            lines: Some(p.lines),
            size_mm: p.size_mm,
            line_spacing: p.line_spacing,
            align: p.align.map(Into::into),
            neatness: p.neatness,
            ..Ask::new(Target::New {
                at: [p.at.x, p.at.y],
            })
        };
        Self { ask, hand: p.hand }
    }
}

fn run_write(s: &mut Session, p: WriteParams, origin: Origin) -> Result<Value, CommandError> {
    run_ask(s, p.into(), origin)
}

command!(
    ObjectHandwriting,
    id: "object.handwriting",
    title: "Write by hand",
    mutates: true,
    params: WriteParams,
    run: run_write,
    description: "Writes words by hand: strokes for a pen, as a person would write them, no two letters quite the same. A small neural network on this computer writes them, which takes about 3 seconds for a short line, longer for a long one; other commands work meanwhile. One handwriting is written at a time. Made for cards, envelopes and gift tags. The strokes are open lines, drawn once along their middle, so they are for a pen; to cut the words out of vinyl, give them an outline with object.offset, which follows when the words change. Parameters: lines (the words, one text for each line, at most 40 lines with at most 200 characters each; lines are never broken for you, an empty line keeps its place), at ({x, y} in mm, required: the starting point, the left end, middle or right end of the first line's baseline by align; the origin is the 0,0 of the grid printed on the mat, x right, y down), size_mm (the height of a capital letter, 1 to 500), line_spacing (0.5 to 3; at 1 the lines are two letter heights apart), align (left, centre or right) and neatness (0 is wild and harder to read, 1 is neat), and hand (whose handwriting it is: the name or id of one that document.state lists under hands; left out, the one the person used last. The person adds, renames and removes hands in Settings, no command does). Any other setting left out is the one used last in this session, else 8 mm, 1, left and 0.5. Latin letters with their accents, digits and common signs can be written. The new object is named after its first line with words, selected and in the active step. Change it with object.set_handwriting. Refused, and nothing is changed: no words (\"Type at least one character.\"), other characters (\"These characters cannot be written by hand yet: ...\"), too many lines or characters, a size out of range, while something else is written by hand (\"An agent is writing by hand right now. Try again when it is done.\" or \"FlatCraft is writing something else by hand. Try again when it is done.\"), a hand that is not there (the refusal lists the names) or a name that several have (it lists their ids), when the model is not there or damaged, when the person removed the hand meanwhile, when it was stopped (\"Stopped. Nothing was written.\"; cancelling the call stops it), and when the project was closed meanwhile. Returns {id, size_mm, written: [line] (the lines that were written), hard_to_read: [line] (lines that may be hard to read: try them again with object.set_handwriting and again)}; line numbers count from 1, empty lines included.",
);

// ---------------------------------------------------------------- object.set_handwriting

#[derive(Debug, Deserialize, schemars::JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct ChangeParams {
    /// The handwriting to change.
    pub id: u64,
    /// All its lines as they should be, at most 40 with at most 200 characters each. Only lines with new words are written.
    pub lines: Option<Vec<String>>,
    /// The height of a capital letter in mm, 1 to 500. Left out, the letters keep the height they have.
    pub size_mm: Option<f64>,
    /// The distance of the lines, 0.5 to 3; at 1 it is two letter heights.
    #[schemars(range(min = 0.5, max = 3.0))]
    pub line_spacing: Option<f64>,
    /// How the lines line up at the starting point: left, centre or right.
    #[schemars(with = "Option<AlignParam>")]
    pub align: Option<AlignParam>,
    /// How careful the hand is, from 0 (wild) to 1 (neat). Another value writes all lines anew.
    #[schemars(range(min = 0.0, max = 1.0))]
    pub neatness: Option<f64>,
    /// The hand that writes, by its name or id, as document.state lists them under hands. Another one than it has writes all lines anew.
    pub hand: Option<String>,
    /// Write all lines anew, also with the same words: another try (default false).
    #[serde(default)]
    pub again: bool,
}

impl From<ChangeParams> for Asked {
    fn from(p: ChangeParams) -> Self {
        let ask = Ask {
            lines: p.lines,
            size_mm: p.size_mm,
            line_spacing: p.line_spacing,
            align: p.align.map(Into::into),
            neatness: p.neatness,
            again: p.again,
            ..Ask::new(Target::Change(ObjectId(p.id)))
        };
        Self { ask, hand: p.hand }
    }
}

fn run_change(s: &mut Session, p: ChangeParams, origin: Origin) -> Result<Value, CommandError> {
    run_ask(s, p.into(), origin)
}

command!(
    ObjectSetHandwriting,
    id: "object.set_handwriting",
    title: "Change handwriting",
    mutates: true,
    params: ChangeParams,
    run: run_change,
    description: "Changes a handwriting made with object.handwriting, with its linked copies, in one undo step. Only new lines and lines with other words are written, about 3 seconds for a short line, longer for a long one; the others keep their strokes. Another neatness, another hand, or again: true, writes all lines anew. size_mm, line_spacing and align alone write nothing, so they are instant and need no model. Parameters: id (required), and any of lines (all lines as they should be, not only the changed ones), size_mm, line_spacing, align, neatness, hand (all as in object.handwriting) and again (true: the same words once more, another try). What is left out stays as it is, also the hand: new words get the one it has. When that one is not on this computer or not known (hand in document.state), whatever writes lines is refused until you name another (\"Add it in Settings, or pick another hand.\"), and size_mm, line_spacing and align still work. A call without any change changes nothing. The letters keep the height they have, also after a resize: longer words or more lines make the object larger, fewer make it smaller, so check that it still fits on the mat. The starting point stays in place (on the first line's baseline, its left end, middle or right end by align), so lines that are kept do not move unless a line above them comes or goes. size_mm gives the letters another height, from the same starting point; the size it has, as document.state shows it, is no change. An object stretched in one direction is written without the stretch, in the height its letters have. Other commands work while it is written, and one handwriting is written at a time. The object may be moved, turned or resized meanwhile: the new writing takes the starting point, the turn and the letter height it has then. Refused, and nothing is changed: when the object was deleted or its words were changed or written again meanwhile (also by undo), when it was stopped (\"Stopped. The old writing stays.\"; cancelling the call stops it), when the project was closed, an object that is no handwriting, and everything object.handwriting refuses. A projection of a handwriting (see object.project) follows its original: given the projection, the command changes the original (and so the projection too) and returns the original's id. An outline made with object.offset, to cut the words out of vinyl, follows the new words. Returns {id, size_mm (the letter height now), written: [line], hard_to_read: [line]}; line numbers count from 1, empty lines included.",
);
