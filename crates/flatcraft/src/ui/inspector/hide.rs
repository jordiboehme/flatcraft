//! Hiding hints a person does not need: which hint card gets an X, what
//! the note afterwards says, and where the choice is kept. Advice and the
//! kinds switched off everywhere live in `Preferences.hidden_tips`, hidden
//! hints of a design in the project (`document.ignore_issue`). What stops
//! a cut, is left out of it or is asked at the machine has no X.

use flatcraft_core::document::{Document, HiddenIssue, ObjectId};
use flatcraft_engine::report::{Code, Fix, Issue, Severity};
use flatcraft_engine::session::Origin;
use serde_json::json;

use super::super::toasts::{Toast, ToastAction};
use super::super::{FlatCraftApp, lock, person_text};
use super::KNOWN_TIPS;
use super::blocks;

/// The name of the X of a hint about the design.
pub const HIDE_HERE: &str = "Hide in this project";
/// Its card for a hint whose kind Settings can switch off.
pub const HIDE_KIND_CARD: &str = "Hides this hint for these objects in this project. Settings can turn this kind of hint off everywhere.";
/// Its card for a warning.
pub const HIDE_WARNING_CARD: &str = "Hides this warning for these objects in this project. Another object with the same problem shows it again.";
/// Its card for every other hint.
pub const HIDE_HINT_CARD: &str = "Hides this hint for these objects in this project. Another object with the same problem shows it again.";
/// Its card for the hint about a whole group.
pub const HIDE_GROUP_CARD: &str = "Hides this hint for the whole group in this project, also for objects you add later. Settings can turn this kind of hint off everywhere.";
/// The same for a kind without a box in Settings.
pub const HIDE_GROUP_ONLY_CARD: &str =
    "Hides this hint for the whole group in this project, also for objects you add later.";
/// The note after the X of a tip.
pub const NOTE_TIP: &str = "Hidden. You can bring it back in Settings.";
/// The note after the X of a hint good to know.
pub const NOTE_KIND: &str = "Hidden in this project. Settings can turn it off everywhere.";
/// The note after the X of any other hint of the design.
pub const NOTE_HERE: &str = "Hidden in this project.";
/// The card of the note's Undo.
pub const UNDO_HIDE_CARD: &str = "Brings back just this hint. Nothing else changes.";
/// The button of the line that counts the hidden hints.
pub const SHOW_AGAIN: &str = "Show again";
/// Its card.
pub const SHOW_AGAIN_CARD: &str = "Shows every hint you hid in this project again, ignored pairs and groups too. Kinds you switched off in Settings stay off.";
/// The card of the line.
pub const HIDDEN_LINE_CARD: &str = "Hints you hid in this project about the selected objects. They are still true, they just stay quiet. Nothing that stops a cut can be hidden.";

/// "1 hidden hint", "2 hidden hints".
pub fn hidden_line(n: usize) -> String {
    match n {
        1 => "1 hidden hint".into(),
        n => format!("{n} hidden hints"),
    }
}

/// The id in `Preferences.hidden_tips` that switches a kind of hint off.
pub fn kind_tip(code: Code) -> String {
    format!("hint.{}", code.as_str())
}

/// The X of a hint about the design: its card and the note afterwards.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ProjectX {
    pub card: &'static str,
    pub note: &'static str,
}

/// One hint about the design, as hidden with its X.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HintRef {
    pub code: Code,
    pub ids: Vec<u64>,
    /// Set for the hint about a whole group ([`group_of`]).
    pub group: Option<u64>,
}

/// The X `issue` gets; `None`: it gets none.
pub fn project_x(issue: &Issue) -> Option<ProjectX> {
    if issue.hidden || !issue.can_hide() {
        return None;
    }
    let kind = issue.severity == Severity::Info && issue.code.good_to_know();
    let note = if kind { NOTE_KIND } else { NOTE_HERE };
    let card = match issue.severity {
        _ if group_of(issue).is_some() && kind => HIDE_GROUP_CARD,
        _ if group_of(issue).is_some() => HIDE_GROUP_ONLY_CARD,
        _ if kind => HIDE_KIND_CARD,
        Severity::Info => HIDE_HINT_CARD,
        _ => HIDE_WARNING_CARD,
    };
    Some(ProjectX { card, note })
}

/// Whether the fix `f` only hides its hint.
pub fn hides(f: &Fix) -> bool {
    matches!(
        f.command.as_str(),
        "document.ignore_issue" | GROUP_HINT_COMMAND
    )
}

/// The group a hint about a whole group is hidden for: its X then holds
/// whatever the group's objects do later.
pub fn group_of(issue: &Issue) -> Option<u64> {
    let fix = issue
        .fixes
        .iter()
        .find(|f| f.command == GROUP_HINT_COMMAND)?;
    fix.args.get("group_id")?.as_u64()
}

const GROUP_HINT_COMMAND: &str = "document.ignore_group_hint";

/// The kinds of hint switched off everywhere.
pub fn off_kinds(ctx: &egui::Context) -> Vec<Code> {
    Code::ALL
        .into_iter()
        .filter(|c| c.good_to_know() && blocks::tip_hidden(ctx, &kind_tip(*c)))
        .collect()
}

/// Whether `issue` is of a kind in `off`. Only a hint that is good to
/// know: one that turned into a warning or an error shows.
pub fn is_off(off: &[Code], issue: &Issue) -> bool {
    issue.severity == Severity::Info && off.contains(&issue.code)
}

/// Whether this version knows the id `id` of `Preferences.hidden_tips`.
/// One from a newer or older version stays in the file and hides nothing.
pub fn known(id: &str) -> bool {
    KNOWN_TIPS.iter().any(|tip| {
        id == *tip
            || id
                .strip_prefix(tip)
                .is_some_and(|rest| rest.starts_with(".folded/"))
    }) || Code::ALL
        .into_iter()
        .any(|c| c.good_to_know() && id == kind_tip(c))
}

/// Whether the X of `hint` still holds in `doc`.
fn still_hidden(doc: &Document, hint: &HintRef) -> bool {
    let code = hint.code.as_str();
    match (hint.group, hint.ids.as_slice()) {
        (Some(group), _) => doc.ignored_groups.contains(&ObjectId(group)),
        (None, &[a, b]) if hint.code.about_a_pair() => doc.is_ignored(code, a, b),
        (None, ids) => {
            let entry = HiddenIssue::new(code, ids.iter().map(|id| ObjectId(*id)));
            doc.hidden_issues.contains(&entry)
        }
    }
}

impl FlatCraftApp {
    /// Stores the tips hidden with an X since the last frame and says so
    /// with an Undo. Settings, open with changes, keeps its changes and
    /// shows the tip as hidden too.
    pub(crate) fn hide_tips(&mut self, ids: std::collections::BTreeSet<String>) {
        self.ui.settings.tips_stored(&ids, true);
        let stored = lock(&self.session).update_prefs(|p| p.hidden_tips.extend(ids.clone()));
        if let Err(e) = stored {
            self.toast(Toast::error(format!("Cannot store the hidden tip: {e}")));
            return;
        }
        // A folded card is no hidden tip: it says nothing.
        for id in KNOWN_TIPS.iter().filter(|id| ids.contains(**id)) {
            self.note(NOTE_TIP, ToastAction::ShowTip { id });
        }
    }

    /// The Undo of a tip's note.
    pub(crate) fn show_tip(&mut self, ctx: &egui::Context, id: &str) {
        blocks::show_tip(ctx, id);
        let ids = std::collections::BTreeSet::from([id.to_string()]);
        self.ui.settings.tips_stored(&ids, false);
        let stored = lock(&self.session).update_prefs(|p| {
            p.hidden_tips.remove(id);
        });
        if let Err(e) = stored {
            self.toast(Toast::error(format!("Cannot show the tip again: {e}")));
        }
    }

    /// The X of a hint about the design: hidden in the project, gone from
    /// the panel at once, with a note that can take it back.
    pub(crate) fn hide_hint(&mut self, doc_id: u64, hint: HintRef, note: &str) {
        if !self.set_hint(doc_id, &hint, true) {
            return;
        }
        self.note(note, ToastAction::ShowHint { doc_id, hint });
    }

    /// The Undo of that note: this hint only, in its project, whatever
    /// happened since. Objects deleted meanwhile took their part of it
    /// with them, and a group that is gone took all of its hint. A hint
    /// that is not hidden any more (Undo in the app bar, "Show again")
    /// is left alone: a step for nothing would take Redo away.
    pub(crate) fn show_hint(&mut self, doc_id: u64, mut hint: HintRef) {
        {
            let s = lock(&self.session);
            let Ok(i) = s.doc_index(doc_id) else {
                return;
            };
            let doc = &s.docs[i].document;
            hint.ids.retain(|id| doc.get(ObjectId(*id)).is_some());
            if !still_hidden(doc, &hint) {
                return;
            }
        }
        self.set_hint(doc_id, &hint, false);
    }

    fn set_hint(&mut self, doc_id: u64, hint: &HintRef, hide: bool) -> bool {
        let (command, params) = match hint.group {
            Some(group) => (
                GROUP_HINT_COMMAND,
                json!({ "group_id": group, "ignore": hide }),
            ),
            None => (
                "document.ignore_issue",
                json!({ "code": hint.code.as_str(), "object_ids": hint.ids, "ignore": hide }),
            ),
        };
        let done = lock(&self.session).execute_in(doc_id, command, params, Origin::User);
        match done {
            Ok(_) => {
                let hints = &mut self.ui.prepare.object_hints;
                hints.mark(doc_id, Some((hint.code, &hint.ids)), hide);
                true
            }
            Err(e) => {
                self.toast(Toast::error(person_text(&e)));
                false
            }
        }
    }

    /// "Show again": every hint hidden in the project.
    pub(crate) fn show_hidden_hints(&mut self, doc_id: u64) {
        let done = lock(&self.session).execute_in(
            doc_id,
            "document.show_hidden_issues",
            json!({}),
            Origin::User,
        );
        match done {
            Ok(_) => self.ui.prepare.object_hints.mark(doc_id, None, false),
            Err(e) => self.toast(Toast::error(person_text(&e))),
        }
    }

    /// The note after an X, with its Undo; an older one of the same hint
    /// goes.
    fn note(&mut self, text: &str, undo: ToastAction) {
        self.ui.toasts.retain(|t| t.action.as_ref() != Some(&undo));
        self.toast(Toast::info(text).with_action(undo));
    }
}
