//! The details beside the Journal's table: for one picked job its file,
//! how it was made, how it ended, its rating, its recipe and its notes.

use std::path::PathBuf;

use egui::{Align, Layout, RichText, Ui, vec2};
use flatcraft_engine::cutlog::{self, CutEntry, JobEnd, Target};
use flatcraft_engine::journal as log_view;

use super::{
    ADD_NOTE, ADD_NOTE_CARD, AGAIN_FROM, AGAIN_FROM_CARD, DESIGNS, Do, EARLIER_GONE,
    EARLIER_REMOVED_CARD, EARLIER_UNREAD, Earlier, GONE, HOW_IT_ENDED, JOINED_NO_FILE,
    JournalState, KEEP, KEEP_CARD, MACHINE, MAT, NEW_NOTE, NEW_NOTE_CARD, NO_FILE, NO_FILE_SAVED,
    NO_NAME_WHY, NO_WORDS_WHY, NONE_PICKED, NONE_PICKED_RAIL, NOT_SENT, NOTES, NOTES_CARD,
    OLD_NOT_RATED, OPEN_FILE, OPEN_FILE_CARD, OPEN_SAVED_FILE_CARD, PLOTTER, RATING, RECIPE,
    RECIPE_CARD, RECIPE_HERE_OWN, RECIPE_NAME, RECIPE_NAME_CARD, REMOVE_NOTE, REMOVE_NOTE_CARD,
    REMOVED_WHY, RENAME, RENAME_CARD, SAME_NAME_WHY, SAVED_FROM, SAVED_ON, SAVED_TO, SENT,
    SHOW_FILE, SHOW_FILE_CARD, SHOW_SAVED_FILE_CARD, STEP_HEAD_CARDS, STEP_HEADS, UNPIN,
    UNPIN_CARD, UNSAVED_CHANGES, UNSAVED_CHANGES_SAVED, USE, USE_CARD, USE_GONE, USE_HERE,
    USE_HERE_EMPTY, USE_HERE_OWN, USE_JOINED, USE_NO_FILE, USE_NO_FILE_SAVED, USE_SAVED_CARD,
    end_of, list_when, many_picked, many_picked_rail, note_line_in, remove_note_name, sent_text,
    use_here_card,
};
use crate::ui::files::show_in_label;
use crate::ui::frame::FrameCx;
use crate::ui::groups::card;
use crate::ui::home;
use crate::ui::jobs::again::FILE_LOOKING;
use crate::ui::jobs::panel::design_lines;
use crate::ui::panel::Shown;
use crate::ui::rails::{self, Side, SidePanel, Summary};
use crate::ui::theme::Tokens;
use crate::ui::toasts::SHOW_SAVED_CARD;
use crate::ui::{FlatCraftApp, display_name, jobs, lock, metrics, outcome};

/// The detail's text fields, for the picked entry they were filled for:
/// the recipe name starts as the recipe's name (else the document's), the
/// new note as far as it was written before. A new pick fills them again; a
/// new read does not.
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

/// The files of a job that was saved as one, in a section of their own so
/// they are not taken for the project file above: the folder they went to,
/// their names and the button that shows the first.
fn saved_files_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &JournalState,
    files: &[PathBuf],
    out: &mut Vec<Do>,
) {
    let Some(first) = files.first() else { return };
    section(ui, t, SAVED_TO);
    // One save writes into one folder, so it is said once.
    if let Some(folder) = first.parent() {
        let home = std::env::home_dir();
        let shown = fit_middle(ui, &home::short_folder(first, home.as_deref()));
        let r = ui.add(
            egui::Label::new(RichText::new(shown).color(t.text_dim))
                .selectable(false)
                .sense(egui::Sense::hover()),
        );
        let whole = crate::ui::groups::kept(&folder.display().to_string());
        card(&r, SAVED_TO, &whole, None, false);
    }
    // The names are whole: their numbers say which file is which.
    for file in files {
        let name = display_name(file);
        let r = ui.add(
            egui::Label::new(RichText::new(&name).color(t.text))
                .selectable(true)
                .wrap(),
        );
        card(
            &r,
            &name,
            &crate::ui::groups::kept(&file.display().to_string()),
            None,
            false,
        );
    }
    let why = match st.files.there(first) {
        Some(true) => None,
        Some(false) => Some(GONE),
        None => Some(FILE_LOOKING),
    };
    ui.add_space(metrics::SPACE_4);
    if button(ui, show_in_label(), SHOW_SAVED_CARD, why) {
        out.push(Do::Reveal(first.clone()));
    }
}

/// `text` on one line of the panel, shortened in the middle with "..." when
/// it does not fit. The end keeps more: the nearest folders say the most.
fn fit_middle(ui: &Ui, text: &str) -> String {
    let room = ui.available_width();
    let fits = |t: &str| {
        let font = egui::TextStyle::Body.resolve(ui.style());
        let ink = egui::Color32::PLACEHOLDER;
        let line = ui.painter().layout_no_wrap(t.to_string(), font, ink);
        line.size().x <= room
    };
    if fits(text) {
        return text.to_string();
    }
    let chars: Vec<char> = text.chars().collect();
    for keep in (2..chars.len()).rev() {
        let head = keep / 3;
        let start: String = chars[..head].iter().collect();
        let end: String = chars[chars.len() - (keep - head)..].iter().collect();
        let short = format!("{start}...{end}");
        if fits(&short) {
            return short;
        }
    }
    "...".to_string()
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
    let [id] = w.picked() else {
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
        let why = crate::ui::groups::by_sentence(why);
        card(&r, jobs::NOT_RATED, &why, None, false);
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
/// as wide as the detail area; at most `limit` characters. It is a field of
/// its own for every `job`, so its undo brings back no words of another.
fn detail_field(
    ui: &mut Ui,
    job: &str,
    value: &mut String,
    name: &str,
    hint: &str,
    limit: usize,
    why: Option<&str>,
) {
    let r = ui.add_enabled(
        why.is_none(),
        egui::TextEdit::singleline(value)
            .id_salt((name, job))
            .hint_text(name)
            .char_limit(limit)
            .desired_width(ui.available_width()),
    );
    in_view_on_focus(&r);
    crate::ui::settings::set_name(ui, &r, name);
    card(&r, name, hint, why, false);
}

/// The Recipe section of `e`: the name field, then Keep as a recipe, or
/// Rename and Stop keeping it. All dimmed for a removed job. (Make it again
/// stands at the top, see [`use_ui`].)
fn recipe_ui(ui: &mut Ui, e: &CutEntry, removed: bool, edits: &mut Edits, out: &mut Vec<Do>) {
    let gone = removed.then_some(REMOVED_WHY);
    detail_field(
        ui,
        &e.id,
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
        &e.id,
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

/// What the details need beyond the picked entry, worked out before they
/// are drawn. A button that changes a document waits for a job of it, with
/// the Plan panel's reasons (a job runs, or waits at its check, in line or
/// for a folder): see `FlatCraftApp::doc_job_holds_now`.
#[derive(Default)]
pub(super) struct DetailFacts {
    pub(super) names: Names,
    /// Why Use these settings and Make it again wait: a job of the picked
    /// job's own design, when it is open.
    pub(super) held: Option<&'static str>,
    /// The picked job's own design is open, and whether it is the active
    /// one.
    pub(super) own: Option<bool>,
    /// The open design: its document and its name.
    pub(super) doc: u64,
    pub(super) design: String,
    /// It has no object.
    pub(super) empty: bool,
    /// Why Use on the open design waits: a job of the open design.
    pub(super) here_held: Option<&'static str>,
}

/// The [`DetailFacts`] of the picked job. Never call it while holding the
/// session lock.
pub(super) fn detail_facts(app: &FlatCraftApp) -> DetailFacts {
    let st = &app.ui.journal;
    let picked = st.one_picked();
    let Some(e) = picked.and_then(|id| st.loaded(&id)) else {
        return DetailFacts::default();
    };
    let (doc, empty) = {
        let s = lock(&app.session);
        (s.doc().id(), s.doc().document.objects.is_empty())
    };
    let own = e.path.as_deref().and_then(|p| app.open_doc_of(p));
    DetailFacts {
        names: material_names(app),
        held: app.make_again_held(e),
        own: own.map(|(_, active)| active),
        doc,
        design: app.doc_name(doc),
        empty,
        here_held: app.doc_job_holds_now(doc),
    }
}

/// The name of the design of `e`, as Jobs shows it: "Unsaved design"
/// without a file.
pub(crate) fn design_name(e: &CutEntry) -> String {
    flatcraft_engine::journal::design_name(e)
}

/// The name of `e` on the rail and in its row: its recipe's, else its
/// design's.
pub(super) fn job_name(e: &CutEntry) -> String {
    e.recipe.clone().unwrap_or_else(|| design_name(e))
}

/// The line "Run again from" of a repeated job: a link to the `earlier`
/// one, or that the journal does not have it any more.
fn earlier_ui(
    ui: &mut Ui,
    t: &Tokens,
    earlier: Earlier<'_>,
    tz: &jiff::tz::TimeZone,
    out: &mut Vec<Do>,
) {
    let (of, mark, hint) = match earlier {
        Earlier::Here(of) => (of, "", AGAIN_FROM_CARD),
        Earlier::Removed(of) => (of, " (removed)", EARLIER_REMOVED_CARD),
        Earlier::Gone { unread } => {
            let line = if unread { EARLIER_UNREAD } else { EARLIER_GONE };
            ui.add(egui::Label::new(RichText::new(line).color(t.text_dim)).wrap());
            return;
        }
    };
    let text = format!("{}, {}{mark}", design_name(of), list_when(&of.date, tz));
    let mut text = RichText::new(text).color(t.journal_ink);
    // Underlined under the mouse and with the focus: a text without a frame
    // shows neither by itself.
    let was = ui.ctx().read_response(ui.next_auto_id());
    if was.is_some_and(|r| r.hovered() || r.has_focus()) {
        text = text.underline();
    }
    let r = ui.add(egui::Button::new(text).frame(false).wrap());
    in_view_on_focus(&r);
    card(&r, AGAIN_FROM, hint, None, false);
    if r.clicked() {
        out.push(Do::GoTo(of.id.clone()));
    }
}

/// The Details panel's rail: the picked job's recipe or document, how
/// many jobs are picked, or that none is.
pub fn summary(cx: &FrameCx<'_>) -> Summary {
    let st = &cx.app.ui.journal;
    let text = match st.picked() {
        [] => NONE_PICKED_RAIL.to_string(),
        [id] => st
            .loaded(id)
            .map_or_else(|| NONE_PICKED_RAIL.to_string(), job_name),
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
    let facts = detail_facts(cx.app);
    let tz = jiff::tz::TimeZone::system();
    let st = &mut cx.app.ui.journal;
    st.detail = Some(ui.available_rect_before_wrap());
    let mut edits = std::mem::take(&mut st.edits);
    let mut asked = Vec::new();
    detail_ui(ui, &t, st, &facts, &tz, &mut edits, &mut asked);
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

/// The two buttons that put the settings of `e` back: on its own design
/// ("Make it again" for a recipe, as on Home), and on the open one. `file_why` is why its file cannot be opened.
fn use_ui(
    ui: &mut Ui,
    st: &JournalState,
    e: &CutEntry,
    file_why: Option<&'static str>,
    facts: &DetailFacts,
    out: &mut Vec<Do>,
) {
    let gone = st.is_removed(&e.id).then_some(REMOVED_WHY);
    let file_why = match file_why {
        Some(NO_FILE) => Some(USE_NO_FILE),
        Some(JOINED_NO_FILE) => Some(USE_JOINED),
        Some(NO_FILE_SAVED) => Some(USE_NO_FILE_SAVED),
        Some(GONE) => Some(USE_GONE),
        why => why,
    };
    ui.horizontal_wrapped(|ui| {
        use crate::ui::recipes::{MAKE_AGAIN, MAKE_AGAIN_CARD};
        let (label, text, own, act) = match &e.recipe {
            Some(_) => (
                MAKE_AGAIN,
                MAKE_AGAIN_CARD,
                RECIPE_HERE_OWN,
                Do::MakeAgain(e.id.clone()),
            ),
            None => {
                let card = match e.is_saved_file() {
                    true => USE_SAVED_CARD,
                    false => USE_CARD,
                };
                (USE, card, USE_HERE_OWN, Do::Use(e.id.clone()))
            }
        };
        if button(ui, label, text, gone.or(file_why).or(facts.held)) {
            out.push(act);
        }
        let plan = st.use_why.as_ref().filter(|(key, _)| key.0 == e.id);
        let why = gone
            .or((facts.own == Some(true)).then_some(own))
            .or(facts.empty.then_some(USE_HERE_EMPTY))
            .or(facts.here_held)
            .or(plan.and_then(|(_, why)| why.as_deref()));
        // Another design is another button: a press that began while one
        // was open never counts for the next.
        ui.push_id(facts.doc, |ui| {
            if button(ui, USE_HERE, &use_here_card(&facts.design), why) {
                out.push(Do::UseHere(e.id.clone()));
            }
        });
    });
}

/// The detail area: with one job picked, its file, the two ways to use its
/// settings, how it was made, how it ended, its rating, its recipe and
/// notes.
pub(super) fn detail_ui(
    ui: &mut Ui,
    t: &Tokens,
    st: &JournalState,
    facts: &DetailFacts,
    tz: &jiff::tz::TimeZone,
    edits: &mut Edits,
    out: &mut Vec<Do>,
) {
    let dim = |ui: &mut Ui, s: &str| {
        ui.add(egui::Label::new(RichText::new(s).color(t.text_dim)).wrap());
    };
    let id = match st.picked() {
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
                    RichText::new(design_name(e))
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
            // A job that was saved as a file was never sent.
            let (show_card, open_card, no_file) = match e.is_saved_file() {
                true => (SHOW_SAVED_FILE_CARD, OPEN_SAVED_FILE_CARD, NO_FILE_SAVED),
                false => (SHOW_FILE_CARD, OPEN_FILE_CARD, NO_FILE),
            };
            let why = match &e.path {
                None if !e.designs.is_empty() => Some(JOINED_NO_FILE),
                None => Some(no_file),
                Some(file) => match st.files.there(file) {
                    Some(true) => None,
                    Some(false) => Some(GONE),
                    None => Some(FILE_LOOKING),
                },
            };
            ui.add_space(metrics::SPACE_4);
            ui.horizontal_wrapped(|ui| {
                if button(ui, SHOW_FILE, show_card, why)
                    && let Some(p) = &e.path
                {
                    out.push(Do::Reveal(p.clone()));
                }
                if button(ui, OPEN_FILE, open_card, why)
                    && let Some(p) = &e.path
                {
                    out.push(Do::OpenFile(p.clone()));
                }
            });
            // A design that is open needs no file: its tab comes to the
            // front.
            let file_why = why.filter(|_| facts.own.is_none());
            use_ui(ui, st, e, file_why, facts, out);
            if e.unsaved_changes {
                ui.add_space(metrics::SPACE_8);
                crate::ui::inspector::blocks::tone_card(
                    ui,
                    t,
                    None,
                    None,
                    if e.is_saved_file() {
                        UNSAVED_CHANGES_SAVED
                    } else {
                        UNSAVED_CHANGES
                    },
                    &[],
                    None,
                    crate::ui::inspector::blocks::Tone::Info,
                    &[],
                );
            }
            if let Target::Saved { files } = &e.target {
                saved_files_ui(ui, t, st, files, out);
            }
            ui.add_space(metrics::SPACE_12);
            egui::Grid::new("flatcraft-journal-facts")
                .num_columns(2)
                .spacing(vec2(metrics::SPACE_12, metrics::SPACE_4))
                .show(ui, |ui| {
                    for (what, value) in [
                        (
                            if e.is_saved_file() { SAVED_ON } else { SENT },
                            sent_text(&e.date, tz),
                        ),
                        (PLOTTER, e.plotter.clone()),
                        (MACHINE, log_view::machine_name(e).to_string()),
                        (MAT, e.mat.clone()),
                    ] {
                        ui.label(RichText::new(what).color(t.text_dim));
                        ui.add(egui::Label::new(RichText::new(value).color(t.text)).wrap());
                        ui.end_row();
                    }
                    if !e.designs.is_empty() {
                        let designs = design_lines(&e.designs).join("\n");
                        ui.label(RichText::new(DESIGNS).color(t.text_dim));
                        ui.add(egui::Label::new(RichText::new(designs).color(t.text)).wrap());
                        ui.end_row();
                    }
                    if let Some(earlier) = st.earlier(e) {
                        let from = if e.is_saved_file() {
                            SAVED_FROM
                        } else {
                            AGAIN_FROM
                        };
                        ui.label(RichText::new(from).color(t.text_dim));
                        earlier_ui(ui, t, earlier, tz, out);
                        ui.end_row();
                    }
                });
            ui.add_space(metrics::SPACE_12);
            egui::ScrollArea::horizontal()
                .id_salt("flatcraft-journal-step-table")
                .show(ui, |ui| step_table(ui, t, e, &facts.names));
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
            recipe_ui(ui, e, removed, edits, out);
            notes_ui(ui, t, e, removed, tz, edits, out);
        });
}
