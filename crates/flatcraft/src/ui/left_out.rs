//! What the person left out on purpose (hidden and skipped objects), as
//! one quiet note per kind in the Plan panel, and several objects outside
//! the cutting area as one red card (#63). The engine and the MCP side
//! keep one warning and one issue per object; only the window groups.

use egui::Ui;
use flatcraft_engine::job::{JobResult, LeftOutKind};
use flatcraft_engine::report::{self, Code, Issue};

use super::Action;
use super::inspector::blocks;
use super::theme::Tokens;
use crate::ui::metrics;

/// How many names a card lists before "and N more".
pub const NAMES_SHOWN: usize = 5;

/// The button that selects the objects of a card, for several.
pub const SELECT_THEM: &str = "Select them";
/// [`SELECT_THEM`] for one object.
pub const SELECT_IT: &str = "Select it";
/// The card of [`SELECT_THEM`] and [`SELECT_IT`].
pub const SELECT_CARD: &str = "Selects these objects in Layout and centres the view on them.";

/// The button that opens one card per object outside the cutting area.
pub const SHOW_EACH: &str = "Show each";
/// The card of [`SHOW_EACH`].
pub const SHOW_EACH_CARD: &str = "Shows one card per object, each with its own fix.";
/// [`SHOW_EACH`] while the cards are open: folds them away again.
pub const HIDE_EACH: &str = "Hide each";
/// The card of [`HIDE_EACH`].
pub const HIDE_EACH_CARD: &str =
    "Hides the card of each object again, so only this one card is left.";

/// The title card of the note on hidden objects.
pub const HIDDEN_CARD: &str = "Hidden objects stay in your project, the knife just skips them. Show them to cut them, or select them to see which ones they are.";
/// The title card of the note on skipped objects.
pub const SKIPPED_CARD: &str = "Skipped objects stay on the mat, but the job leaves them out. Include them again takes them back.";
/// The title card of the card on objects outside the cutting area.
pub const OUTSIDE_CARD: &str = "These objects reach past the cutting area, so the cut cannot start. Move each one onto the mat, or pick a bigger mat.";

/// A name on one line: line breaks and other control characters become
/// spaces.
fn one_line(name: &str) -> String {
    name.chars()
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect()
}

/// Equal names counted, in first-seen order, at most `max` names, joined
/// with ", " and " and ": "Ellipse 1 (330), Rectangle 1 (29) and Star",
/// "A, B, C, D, E and 2 more".
pub fn name_list(names: &[&str], max: usize) -> String {
    let mut counted: Vec<(String, usize)> = Vec::new();
    for name in names {
        let name = one_line(name);
        match counted.iter_mut().find(|(n, _)| *n == name) {
            Some((_, count)) => *count += 1,
            None => counted.push((name, 1)),
        }
    }
    let mut parts: Vec<String> = counted
        .iter()
        .take(max)
        .map(|(name, count)| {
            if *count > 1 {
                format!("{name} ({count})")
            } else {
                name.clone()
            }
        })
        .collect();
    if counted.len() > max {
        parts.push(format!("{} more", counted.len() - max));
    }
    match parts.split_last() {
        None => String::new(),
        Some((last, [])) => last.clone(),
        Some((last, rest)) => format!("{} and {last}", rest.join(", ")),
    }
}

/// "'Ellipse 1' is hidden and will not be cut." / "3 objects are hidden
/// and will not be cut."
pub fn note_text(kind: LeftOutKind, names: &[&str]) -> String {
    let what = match kind {
        LeftOutKind::Hidden => "hidden",
        LeftOutKind::Skipped => "set to skip",
    };
    match names {
        [name] => format!("'{}' is {what} and will not be cut.", one_line(name)),
        _ => format!("{} objects are {what} and will not be cut.", names.len()),
    }
}

/// "4 objects are outside or sticking out of the cutting area."
pub fn outside_text(n: usize) -> String {
    if n == 1 {
        "1 object is outside or sticking out of the cutting area.".to_string()
    } else {
        format!("{n} objects are outside or sticking out of the cutting area.")
    }
}

/// [`SELECT_IT`] or [`SELECT_THEM`], by how many objects.
fn select_label(n: usize) -> &'static str {
    if n == 1 { SELECT_IT } else { SELECT_THEM }
}

/// How many notes [`left_out_notes`] draws for `job`.
pub fn note_count(job: &JobResult) -> usize {
    [LeftOutKind::Hidden, LeftOutKind::Skipped]
        .into_iter()
        .filter(|k| job.left_out.iter().any(|l| l.kind == *k))
        .count()
}

/// Whether the warning at `index` of `job` is said by a note of
/// [`left_out_notes`] instead. The engine lists `left_out` in the order it
/// adds their warnings, so their indexes rise.
pub fn in_a_note(job: &JobResult, index: usize) -> bool {
    job.left_out
        .binary_search_by_key(&index, |l| l.warning)
        .is_ok()
}

/// One quiet note per kind of object the job leaves out by the person's
/// own choice, hidden first, then skipped: how many, their names, "Select
/// them" and the fix. Returns whether it drew any.
pub fn left_out_notes(
    ui: &mut Ui,
    job: &JobResult,
    doc_id: u64,
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> bool {
    let mut drew = false;
    for kind in [LeftOutKind::Hidden, LeftOutKind::Skipped] {
        let objects: Vec<_> = job.left_out.iter().filter(|l| l.kind == kind).collect();
        if objects.is_empty() {
            continue;
        }
        if drew {
            ui.add_space(metrics::SPACE_4);
        }
        drew = true;
        let names: Vec<&str> = objects.iter().map(|l| l.name.as_str()).collect();
        let ids: Vec<u64> = objects.iter().map(|l| l.id.0).collect();
        let (code, card, fix) = match kind {
            LeftOutKind::Hidden => (Code::Hidden, HIDDEN_CARD, report::show_fix(&ids)),
            LeftOutKind::Skipped => (Code::Skipped, SKIPPED_CARD, report::cut_fix(&ids)),
        };
        let detail = (names.len() > 1).then(|| name_list(&names, NAMES_SHOWN));
        let fix_action = super::report::fix_action(doc_id, &fix);
        let fix_card = super::groups::by_sentence(&fix.description);
        let mut buttons = vec![blocks::HintButton {
            label: select_label(ids.len()),
            card: SELECT_CARD,
            why: None,
        }];
        if fix_action.is_some() {
            buttons.push(blocks::HintButton {
                label: &fix.label,
                card: &fix_card,
                why: None,
            });
        }
        let clicked = ui
            .push_id(("left-out-note", kind == LeftOutKind::Hidden), |ui| {
                blocks::tone_card(
                    ui,
                    t,
                    None,
                    Some((code.title(), card)),
                    &note_text(kind, &names),
                    &[],
                    detail.as_deref(),
                    blocks::Tone::Info,
                    &buttons,
                )
            })
            .inner;
        match clicked {
            Some(0) => actions.push(Action::ShowMe { doc_id, ids }),
            Some(_) => actions.extend(fix_action),
            None => {}
        }
    }
    drew
}

/// Where the open state of the "Show each" cards of `doc_id` lives.
fn each_id(doc_id: u64) -> egui::Id {
    egui::Id::unique(("flatcraft-cut-outside-each", doc_id))
}

/// Whether the "Show each" cards of `doc_id` are open.
pub fn each_open(ctx: &egui::Context, doc_id: u64) -> bool {
    ctx.data(|d| d.get_temp::<bool>(each_id(doc_id)).unwrap_or(false))
}

/// Several objects outside the cutting area as one red card: how many,
/// their names, "Select them" and "Show each", which opens the card of
/// each object (with its own fix) under it. `name_of` names an object by
/// its id.
pub fn outside_card(
    ui: &mut Ui,
    issues: &[&Issue],
    name_of: &dyn Fn(u64) -> Option<String>,
    doc_id: u64,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let ids: Vec<u64> = issues
        .iter()
        .flat_map(|i| i.object_ids.iter().copied())
        .collect();
    let names: Vec<String> = ids.iter().filter_map(|id| name_of(*id)).collect();
    let names: Vec<&str> = names.iter().map(String::as_str).collect();
    let detail = (!names.is_empty()).then(|| name_list(&names, NAMES_SHOWN));
    let open = each_open(ui.ctx(), doc_id);
    let buttons = [
        blocks::HintButton {
            label: select_label(ids.len()),
            card: SELECT_CARD,
            why: None,
        },
        if open {
            blocks::HintButton {
                label: HIDE_EACH,
                card: HIDE_EACH_CARD,
                why: None,
            }
        } else {
            blocks::HintButton {
                label: SHOW_EACH,
                card: SHOW_EACH_CARD,
                why: None,
            }
        },
    ];
    let clicked = blocks::tone_card(
        ui,
        t,
        None,
        Some((Code::OutsideArea.title(), OUTSIDE_CARD)),
        &outside_text(issues.len()),
        &[],
        detail.as_deref(),
        blocks::Tone::Danger,
        &buttons,
    );
    match clicked {
        Some(0) => actions.push(Action::ShowMe { doc_id, ids }),
        Some(_) => ui.ctx().data_mut(|d| {
            d.insert_temp(each_id(doc_id), !open);
        }),
        None => {}
    }
    if open {
        ui.add_space(metrics::SPACE_4);
        ui.push_id("cut-outside-each", |ui| {
            super::cut::issue_cards(ui, issues, doc_id, t, actions);
        });
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn name_list_counts_equal_names() {
        let mut names = vec!["Ellipse 1"; 330];
        names.extend(["Rectangle 1"; 29]);
        names.push("Star");
        assert_eq!(
            name_list(&names, NAMES_SHOWN),
            "Ellipse 1 (330), Rectangle 1 (29) and Star"
        );
        assert_eq!(name_list(&["Star"], NAMES_SHOWN), "Star");
        assert_eq!(name_list(&["A", "B"], NAMES_SHOWN), "A and B");
        assert_eq!(name_list(&[], NAMES_SHOWN), "");
        assert_eq!(name_list(&["two\nlines"], NAMES_SHOWN), "two lines");
    }

    #[test]
    fn name_list_stops_after_max() {
        let names = ["A", "B", "C", "D", "E", "F", "G"];
        assert_eq!(name_list(&names, 5), "A, B, C, D, E and 2 more");
        assert_eq!(name_list(&names[..5], 5), "A, B, C, D and E");
        assert_eq!(name_list(&names[..6], 5), "A, B, C, D, E and 1 more");
    }

    #[test]
    fn note_text_reads_for_one_and_many() {
        assert_eq!(
            note_text(LeftOutKind::Hidden, &["Ellipse 1"]),
            "'Ellipse 1' is hidden and will not be cut."
        );
        assert_eq!(
            note_text(LeftOutKind::Hidden, &["a", "b", "c"]),
            "3 objects are hidden and will not be cut."
        );
        assert_eq!(
            note_text(LeftOutKind::Skipped, &["Star"]),
            "'Star' is set to skip and will not be cut."
        );
        assert_eq!(
            note_text(LeftOutKind::Skipped, &["a", "b", "c"]),
            "3 objects are set to skip and will not be cut."
        );
        assert_eq!(
            outside_text(4),
            "4 objects are outside or sticking out of the cutting area."
        );
        assert_eq!(
            outside_text(1),
            "1 object is outside or sticking out of the cutting area."
        );
    }
}
