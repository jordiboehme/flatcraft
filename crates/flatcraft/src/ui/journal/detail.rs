//! The details beside the Journal's table: for one picked job its file,
//! how it was made, how it ended, its rating, its recipe and its notes.

use egui::{Align, Layout, RichText, Ui, vec2};
use flatcraft_engine::cutlog::{self, CutEntry, JobEnd};
use flatcraft_engine::journal as log_view;

use super::{
    ADD_NOTE, ADD_NOTE_CARD, Do, GONE, HOW_IT_ENDED, JournalState, KEEP, KEEP_CARD, MACHINE, MAT,
    NEW_NOTE, NEW_NOTE_CARD, NO_FILE, NO_NAME_WHY, NO_WORDS_WHY, NONE_PICKED, NONE_PICKED_RAIL,
    NOT_SENT, NOTES, NOTES_CARD, OLD_NOT_RATED, OPEN_FILE, OPEN_FILE_CARD, PLOTTER, RATING, RECIPE,
    RECIPE_CARD, RECIPE_NAME, RECIPE_NAME_CARD, REMOVE_NOTE, REMOVE_NOTE_CARD, REMOVED_WHY, RENAME,
    RENAME_CARD, SAME_NAME_WHY, SENT, SHOW_FILE, SHOW_FILE_CARD, STEP_HEAD_CARDS, STEP_HEADS,
    UNPIN, UNPIN_CARD, UNSAVED_CHANGES, USE, USE_CARD, end_of, many_picked, many_picked_rail,
    note_line_in, remove_note_name, sent_text,
};
use crate::ui::frame::FrameCx;
use crate::ui::groups::card;
use crate::ui::panel::Shown;
use crate::ui::rails::{self, Side, SidePanel, Summary};
use crate::ui::theme::Tokens;
use crate::ui::{FlatCraftApp, jobs, lock, metrics, outcome};

/// The detail's text fields, for the picked entry they were filled for:
/// the recipe name starts as the recipe's name (else the document's), the
/// new note empty. A new pick fills them again; a new read does not.
#[derive(Debug, Clone, Default)]
pub(super) struct Edits {
    pub(super) id: Option<String>,
    pub(super) recipe: String,
    pub(super) note: String,
}

/// A text button of the detail area with its card, dimmed with `why`;
/// returns whether it was clicked.
fn button(ui: &mut Ui, label: &str, hint: &str, why: Option<&str>) -> bool {
    let r = ui.add_enabled(why.is_none(), egui::Button::new(label));
    in_view_on_focus(&r);
    card(&r, label, hint, why, false);
    r.clicked()
}

/// The detail area scrolls: a control that Tab reaches below or above
/// what shows scrolls into view.
fn in_view_on_focus(r: &egui::Response) {
    if r.gained_focus() {
        r.scroll_to_me(None);
    }
}

/// A section's title in the detail area.
fn section(ui: &mut Ui, t: &Tokens, title: &str) -> egui::Response {
    ui.add_space(metrics::SPACE_12);
    ui.label(
        RichText::new(title)
            .font(metrics::section_title())
            .color(t.text),
    )
}

/// A cell of the step table.
enum Cell {
    Text(String),
    /// "-": the cutter's panel set it, FlatCraft sent none ([`NOT_SENT`]).
    NotSent,
    /// A value with its own card.
    Sent(String, &'static str),
    /// A material with no name in the journal or the database: the id
    /// only in the card.
    Unknown(String),
}

/// The names the material database gives to the picked job's material ids.
pub(super) type Names = std::collections::HashMap<String, String>;

/// Card of an HPGL job's Speed value.
pub const VS_CARD: &str = "The VS speed this job sent, in the cutter's own unit.";
/// Shown for a step whose material has no name anywhere.
pub const UNKNOWN_MATERIAL: &str = "Unknown material";

/// The database names of the picked job's steps that have none of their
/// own, by material id.
fn material_names(app: &FlatCraftApp) -> Names {
    let w = &app.ui.journal;
    let mut names = Names::new();
    let picked = w.picked();
    let [id] = picked.as_slice() else {
        return names;
    };
    let Some(e) = w.loaded(id) else {
        return names;
    };
    let ids: Vec<String> = log_view::logged_steps(e)
        .into_iter()
        .filter(|st| st.material.is_empty() && !st.material_id.is_empty())
        .map(|st| st.material_id)
        .collect();
    if ids.is_empty() {
        return names;
    }
    let s = lock(&app.session);
    for id in ids {
        if let Some(m) = s.materials.data.material_ref(&id) {
            names.insert(id, m.display_name());
        }
    }
    names
}

/// The cells of a logged step, in the order of [`STEP_HEADS`]. An HPGL
/// job shows what it sent: the VS as the speed (else "-"), and "-" for
/// the force; never the material's values.
fn step_cells(e: &CutEntry, st: &cutlog::LoggedStep, names: &Names) -> [Cell; 7] {
    let hpgl = e.language == cutlog::CutLanguage::Hpgl;
    let speed = match (hpgl, e.hpgl_speed) {
        (true, Some(vs)) => Cell::Sent(vs.to_string(), VS_CARD),
        (true, None) => Cell::NotSent,
        (false, _) => Cell::Text(st.speed.to_string()),
    };
    let force = match (hpgl, st.ladder) {
        (true, _) => Cell::NotSent,
        (false, Some(l)) => {
            let top = l.forces().last().copied().unwrap_or(l.start_force);
            Cell::Text(format!("Force ladder {} to {top}", l.start_force))
        }
        (false, None) => Cell::Text(st.force.to_string()),
    };
    [
        Cell::Text(st.name.clone()),
        Cell::Text(
            match st.tool {
                flatcraft_core::document::Tool::Blade => "Blade",
                flatcraft_core::document::Tool::Pen => "Pen",
            }
            .into(),
        ),
        if !st.material.is_empty() {
            Cell::Text(st.material.clone())
        } else if let Some(name) = names.get(&st.material_id) {
            Cell::Text(name.clone())
        } else if st.material_id.is_empty() {
            // Nothing to name and no id to show: an empty cell, no card.
            Cell::Text(String::new())
        } else {
            Cell::Unknown(st.material_id.clone())
        },
        // No blade depth: "-" like the other cells without a value.
        Cell::Text(
            st.blade_depth
                .map_or_else(|| "-".to_string(), |d| d.to_string()),
        ),
        speed,
        force,
        Cell::Text(st.passes.to_string()),
    ]
}

/// The step table of `e`, turned on its side for the narrow detail area:
/// one line per head ([`STEP_HEADS`]), one column per step, a force
/// ladder once with its forces. It scrolls sideways when the steps do
/// not fit.
fn step_table(ui: &mut Ui, t: &Tokens, e: &CutEntry, names: &Names) {
    let steps: Vec<[Cell; 7]> = log_view::logged_steps(e)
        .iter()
        .map(|st| step_cells(e, st, names))
        .collect();
    egui::Grid::new("flatcraft-journal-steps")
        .num_columns(steps.len() + 1)
        .spacing(vec2(metrics::SPACE_12, metrics::SPACE_4))
        .show(ui, |ui| {
            for (i, (head, hint)) in STEP_HEADS.iter().zip(STEP_HEAD_CARDS).enumerate() {
                let r = ui.label(RichText::new(*head).color(t.text_dim));
                card(&r, head, hint, None, false);
                for cells in &steps {
                    match &cells[i] {
                        Cell::Text(s) => {
                            let text = RichText::new(s).color(t.text);
                            ui.label(if i == 0 { text.strong() } else { text });
                        }
                        Cell::Sent(s, why) => {
                            let r = ui.label(RichText::new(s).color(t.text));
                            card(&r, head, why, None, false);
                        }
                        Cell::Unknown(id) => {
                            let r = ui.label(RichText::new(UNKNOWN_MATERIAL).color(t.text_dim));
                            let why =
                                format!("FlatCraft has no name for this material (id: {id}).");
                            card(&r, UNKNOWN_MATERIAL, &why, None, false);
                        }
                        Cell::NotSent => {
                            let r = ui.label(RichText::new("-").color(t.text_dim));
                            card(&r, head, NOT_SENT, None, false);
                        }
                    }
                }
                ui.end_row();
            }
        });
}

/// `e` was logged by FlatCraft 0.1.0: it has no end, which 0.1.0 wrote
/// only for a send that finished, so it shows Done but cannot be rated.
fn logged_by_0_1_0(e: &CutEntry) -> bool {
    e.end.is_none() && outcome::why_not_rated(e) == Some(cutlog::NOT_DONE_NOT_RATED)
}

/// Why `e` is not rated, for its "Not rated": [`OLD_NOT_RATED`] for a
/// 0.1.0 job, else [`outcome::why_not_rated`].
pub(super) fn not_rated_why(e: &CutEntry) -> Option<&'static str> {
    if logged_by_0_1_0(e) {
        Some(OLD_NOT_RATED)
    } else {
        outcome::why_not_rated(e)
    }
}

/// The rating of `e`: each rated step and the note, else "Not rated"
/// with why, and Rate... when it can be rated. A removed job and one
/// FlatCraft 0.1.0 logged keep Rate... visible, dimmed.
fn rating_ui(ui: &mut Ui, t: &Tokens, e: &CutEntry, removed: bool, out: &mut Vec<Do>) {
    if let Some(r) = &e.rating {
        for (i, res) in &r.steps {
            let name = match e.steps.get(*i as usize) {
                Some(st) if st.ladder.is_some() => format!("Force {}", st.force),
                Some(st) => st.name.clone(),
                None => format!("Step {}", i + 1),
            };
            ui.label(format!("{name}: {}", outcome::result_name(*res)));
        }
        if !r.note.is_empty() {
            ui.add(egui::Label::new(format!("Note: {}", r.note)).wrap());
        }
        return;
    }
    let old = logged_by_0_1_0(e);
    let r = ui.label(RichText::new(jobs::NOT_RATED).color(t.text_dim));
    if let Some(why) = not_rated_why(e) {
        card(&r, jobs::NOT_RATED, why, None, false);
    }
    if outcome::can_rate(e) || old {
        let why = if removed {
            Some(REMOVED_WHY)
        } else if old {
            Some(OLD_NOT_RATED)
        } else {
            None
        };
        if button(ui, jobs::RATE, jobs::RATE_HINT, why) {
            out.push(Do::Rate(e.id.clone()));
        }
    }
}

/// A one-line text field named `name` with its card, dimmed with `why`,
/// as wide as the detail area; at most `limit` characters.
fn detail_field(
    ui: &mut Ui,
    value: &mut String,
    name: &str,
    hint: &str,
    limit: usize,
    why: Option<&str>,
) {
    let r = ui.add_enabled(
        why.is_none(),
        egui::TextEdit::singleline(value)
            .hint_text(name)
            .char_limit(limit)
            .desired_width(ui.available_width()),
    );
    in_view_on_focus(&r);
    crate::ui::settings::set_name(ui, &r, name);
    card(&r, name, hint, why, false);
}

/// The Recipe section of `e`: the name field, then Keep as a recipe, or
/// Make it again, Rename and Stop keeping it. All dimmed for a removed
/// job; Make it again also when the file is gone or there was none
/// (`file_why`).
fn recipe_ui(
    ui: &mut Ui,
    e: &CutEntry,
    removed: bool,
    file_why: Option<&str>,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let gone = removed.then_some(REMOVED_WHY);
    detail_field(
        ui,
        &mut edits.recipe,
        RECIPE_NAME,
        RECIPE_NAME_CARD,
        flatcraft_engine::session::MAX_RECIPE_NAME_CHARS,
        gone,
    );
    let typed = edits.recipe.trim().to_string();
    let no_name = typed.is_empty().then_some(NO_NAME_WHY);
    ui.add_space(metrics::SPACE_4);
    ui.horizontal_wrapped(|ui| match &e.recipe {
        None => {
            if button(ui, KEEP, KEEP_CARD, gone.or(no_name)) {
                out.push(Do::Pin {
                    id: e.id.clone(),
                    name: typed.clone(),
                });
            }
        }
        Some(current) => {
            if button(
                ui,
                crate::ui::recipes::MAKE_AGAIN,
                crate::ui::recipes::MAKE_AGAIN_CARD,
                gone.or(file_why),
            ) {
                out.push(Do::MakeAgain(e.id.clone()));
            }
            let same = (typed == *current).then_some(SAME_NAME_WHY);
            if button(ui, RENAME, RENAME_CARD, gone.or(no_name).or(same)) {
                out.push(Do::Pin {
                    id: e.id.clone(),
                    name: typed.clone(),
                });
            }
            if button(ui, UNPIN, UNPIN_CARD, gone) {
                out.push(Do::Unpin(e.id.clone()));
            }
        }
    });
}

/// The Notes section of `e`: one line per note, oldest first, each with
/// its Remove; then the new note's field and Add a note. All dimmed for a
/// removed job; Add a note also at the most notes a job takes.
fn notes_ui(
    ui: &mut Ui,
    t: &Tokens,
    e: &CutEntry,
    removed: bool,
    tz: &jiff::tz::TimeZone,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let gone = removed.then_some(REMOVED_WHY);
    ui.add_space(metrics::SPACE_12);
    let r = ui.label(
        RichText::new(NOTES)
            .font(metrics::section_title())
            .color(t.text),
    );
    card(&r, NOTES, NOTES_CARD, None, false);
    for (i, n) in e.notes.iter().enumerate() {
        let row = ui.horizontal_top(|ui| {
            // The note wraps in what is left beside its trash button,
            // which stands at the right.
            let text_w =
                (ui.available_width() - metrics::ICON_BUTTON - ui.spacing().item_spacing.x)
                    .max(metrics::LABEL_MIN);
            ui.allocate_ui_with_layout(vec2(text_w, 0.0), Layout::top_down(Align::Min), |ui| {
                ui.set_width(text_w);
                let line = note_line_in(n, tz);
                let r = ui.add(egui::Label::new(RichText::new(&line).color(t.text)).wrap());
                card(&r, NOTES, NOTES_CARD, None, false);
            });
            let b = ui
                .with_layout(Layout::right_to_left(Align::Min), |ui| {
                    crate::ui::small_icon_button(
                        ui,
                        crate::ui::icons::Icon::Delete,
                        crate::ui::IconLook::Boxed,
                        REMOVE_NOTE,
                        REMOVE_NOTE_CARD,
                        gone,
                    )
                })
                .inner;
            crate::ui::settings::set_name(ui, &b, &remove_note_name(i + 1));
            b
        });
        let b = row.inner;
        // Tab to the trash shows the whole note it removes, not only the
        // button at its top.
        if b.gained_focus() {
            ui.scroll_to_rect(row.response.rect, None);
        }
        if b.clicked() {
            out.push(Do::RemoveNote {
                id: e.id.clone(),
                note: n.note.clone(),
            });
        }
    }
    ui.add_space(metrics::SPACE_4);
    detail_field(
        ui,
        &mut edits.note,
        NEW_NOTE,
        NEW_NOTE_CARD,
        flatcraft_engine::session::MAX_NOTE_CHARS,
        gone,
    );
    ui.add_space(metrics::SPACE_4);
    let empty = edits.note.trim().is_empty().then_some(NO_WORDS_WHY);
    let full = (e.notes.len() >= flatcraft_engine::session::MAX_NOTES_PER_JOB)
        .then_some(flatcraft_engine::session::TOO_MANY_NOTES);
    if button(ui, ADD_NOTE, ADD_NOTE_CARD, gone.or(full).or(empty)) {
        out.push(Do::AddNote {
            id: e.id.clone(),
            text: edits.note.clone(),
        });
    }
}

/// Why the detail's buttons that change a document wait for a job of
/// it, with the Plan panel's reasons (a job runs, or waits at its check,
/// in line or for a folder): see `FlatCraftApp::doc_job_holds_now`.
#[derive(Debug, Clone, Copy, Default)]
pub(super) struct Held {
    /// For Use these settings: a job of the open document.
    pub(super) use_why: Option<&'static str>,
    /// For Make it again: a job of the picked recipe's file, when it is
    /// open.
    pub(super) make_why: Option<&'static str>,
}

/// What the details need beyond the picked entry, worked out before they
/// are drawn.
pub(super) struct DetailFacts {
    pub(super) names: Names,
    pub(super) held: Held,
}

/// The [`DetailFacts`] of the picked job. Never call it while holding the
/// session lock.
pub(super) fn detail_facts(app: &FlatCraftApp) -> DetailFacts {
    let names = material_names(app);
    // A job of the open document (Use these settings) or of the picked
    // recipe's open file (Make it again) waits or runs: the Plan panel's
    // reasons.
    let doc = lock(&app.session).doc().id();
    let held = Held {
        use_why: app.doc_job_holds_now(doc),
        make_why: app.ui.journal.one_picked().and_then(|id| {
            app.ui
                .journal
                .loaded(&id)
                .and_then(|e| app.make_again_held(e))
        }),
    };
    DetailFacts { names, held }
}

/// The name of `e` on the rail: its recipe's, else its document's as Jobs
/// shows it ("Unsaved design" without a file).
fn rail_name(e: &CutEntry) -> String {
    e.recipe
        .clone()
        .unwrap_or_else(|| jobs::person_name(&e.document, e.path.is_some()))
}

/// The Details panel's rail: the picked job's recipe or document, how
/// many jobs are picked, or that none is.
pub fn summary(cx: &FrameCx<'_>) -> Summary {
    let st = &cx.app.ui.journal;
    let text = match st.picked().as_slice() {
        [] => NONE_PICKED_RAIL.to_string(),
        [id] => st
            .loaded(id)
            .map_or_else(|| NONE_PICKED_RAIL.to_string(), rail_name),
        many => many_picked_rail(many.len()),
    };
    Summary {
        parts: vec![text],
        dot: None,
        filter: None,
    }
}

/// Draws the Details panel: the header with its chevron, then the
/// details of the picked job.
pub fn content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let t = cx.app.tokens;
    let title = SidePanel::Journal.title();
    let fold = rails::header(ui, SidePanel::Journal, Side::Right, title);
    ui.add_space(metrics::SPACE_8);
    let DetailFacts { names, held } = detail_facts(cx.app);
    let tz = jiff::tz::TimeZone::system();
    let st = &mut cx.app.ui.journal;
    st.detail = Some(ui.available_rect_before_wrap());
    let mut edits = std::mem::take(&mut st.edits);
    let mut asked = Vec::new();
    detail_ui(ui, &t, st, held, &tz, &names, &mut edits, &mut asked);
    st.edits = edits;
    st.asked.extend(asked);
    if fold {
        cx.app
            .ui
            .prepare
            .panels
            .set_collapsed(SidePanel::Journal, true);
    }
}

/// Called after the panel or its rail is drawn: no details show while it
/// is folded.
pub fn shown(app: &mut FlatCraftApp, shown: Shown) {
    if shown.panel.is_none() {
        app.ui.journal.detail = None;
    }
}

/// The detail area: with one job picked, its file, how it was made, how
/// it ended, its rating, its recipe and notes, and Use these settings.
/// `held`: a job of the document holds Use these settings or Make
/// it again.
#[expect(
    clippy::too_many_arguments,
    reason = "the detail's parts; the text fields are lent apart from the Journal's state"
)]
pub(super) fn detail_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &JournalState,
    held: Held,
    tz: &jiff::tz::TimeZone,
    names: &Names,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let dim = |ui: &mut Ui, s: &str| {
        ui.add(egui::Label::new(RichText::new(s).color(t.text_dim)).wrap());
    };
    let picked = st.picked();
    let id = match picked.as_slice() {
        [] => return dim(ui, NONE_PICKED),
        [id] => id,
        many => return dim(ui, &many_picked(many.len())),
    };
    let Some(e) = st.loaded(id) else { return };
    let removed = st.is_removed(id);
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-journal-detail")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            ui.add(
                egui::Label::new(
                    RichText::new(&e.document)
                        .font(metrics::heading())
                        .color(t.text),
                )
                .wrap(),
            );
            if let Some(path) = &e.path {
                ui.add(
                    egui::Label::new(RichText::new(path.display().to_string()).color(t.text_dim))
                        .selectable(true)
                        .wrap(),
                );
            }
            let there = st
                .there
                .as_ref()
                .is_some_and(|(at, there)| at == id && *there);
            let why = match &e.path {
                None => Some(NO_FILE),
                Some(_) if !there => Some(GONE),
                Some(_) => None,
            };
            let file_why = why;
            ui.add_space(metrics::SPACE_4);
            ui.horizontal_wrapped(|ui| {
                if button(ui, SHOW_FILE, SHOW_FILE_CARD, why)
                    && let Some(p) = &e.path
                {
                    out.push(Do::Reveal(p.clone()));
                }
                if button(ui, OPEN_FILE, OPEN_FILE_CARD, why)
                    && let Some(p) = &e.path
                {
                    out.push(Do::OpenFile(p.clone()));
                }
            });
            if e.unsaved_changes {
                ui.add_space(metrics::SPACE_8);
                crate::ui::inspector::blocks::tone_card(
                    ui,
                    t,
                    None,
                    None,
                    UNSAVED_CHANGES,
                    &[],
                    None,
                    crate::ui::inspector::blocks::Tone::Info,
                    &[],
                );
            }
            ui.add_space(metrics::SPACE_12);
            egui::Grid::new("flatcraft-journal-facts")
                .num_columns(2)
                .spacing(vec2(metrics::SPACE_12, metrics::SPACE_4))
                .show(ui, |ui| {
                    for (what, value) in [
                        (SENT, sent_text(&e.date, tz)),
                        (PLOTTER, e.plotter.clone()),
                        (MACHINE, log_view::machine_name(e).to_string()),
                        (MAT, e.mat.clone()),
                    ] {
                        ui.label(RichText::new(what).color(t.text_dim));
                        ui.add(egui::Label::new(RichText::new(value).color(t.text)).wrap());
                        ui.end_row();
                    }
                });
            ui.add_space(metrics::SPACE_12);
            egui::ScrollArea::horizontal()
                .id_salt("flatcraft-journal-step-table")
                .show(ui, |ui| step_table(ui, t, e, names));
            section(ui, t, HOW_IT_ENDED);
            let (word, ink, what) = end_of(e, t);
            let r = ui.label(RichText::new(word).color(ink));
            if let Some(what) = what {
                card(&r, word, &what, None, false);
            }
            // The reason of a failure shows here too, not only on hover.
            if let Some(JobEnd::Failed { reason }) = &e.end {
                ui.add(egui::Label::new(RichText::new(reason).color(t.text_dim)).wrap());
            }
            section(ui, t, RATING);
            rating_ui(ui, t, e, removed, out);
            let r = section(ui, t, RECIPE);
            card(&r, RECIPE, RECIPE_CARD, None, false);
            recipe_ui(ui, e, removed, file_why.or(held.make_why), edits, out);
            notes_ui(ui, t, e, removed, tz, edits, out);
            ui.add_space(metrics::SPACE_16);
            let why = if removed {
                Some(REMOVED_WHY)
            } else if let Some(why) = held.use_why {
                Some(why)
            } else {
                st.use_why
                    .as_ref()
                    .filter(|(key, _)| key.0 == *id)
                    .and_then(|(_, why)| why.as_deref())
            };
            if button(ui, USE, USE_CARD, why) {
                out.push(Do::Use(id.clone()));
            }
        });
}
