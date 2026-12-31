//! "It didn't cut right...": the person says what went wrong, and the
//! helper shows what to check, in order, with buttons for what FlatCraft
//! can change. The list is the engine's
//! (`flatcraft_engine::troubleshoot::checklist`), the same that agents get
//! from `job.troubleshoot`; a button runs exactly its fix's registry
//! command with its arguments. Speed, force and passes buttons change the
//! job's overrides, never the material, one undo step each.
//!
//! It opens from the Prepare workspace (under the send button) and from the
//! Help menu, as one of the shared dialogs.

use crate::ui::metrics;
use egui::{RichText, Ui};
use flatcraft_core::document::Tool;
use flatcraft_engine::patterns::peel_page;
use flatcraft_engine::test_project::{TestRoom, room_for};
use flatcraft_engine::troubleshoot::{self, Check, Checklist, Item, LastGood, Symptom};

use super::Action;
use super::dialog::{Dialog, Kind};
use super::groups::{by_sentence, card};
use super::prepare::Snapshot;
use super::theme::Tokens;

/// The text of the button and the Help menu item.
pub const LABEL: &str = "It didn't cut right...";
/// The dialog's title.
pub const TITLE: &str = "It didn't cut right?";
/// The button and the title for a pen step.
pub const LABEL_PEN: &str = "It didn't draw right...";
pub const TITLE_PEN: &str = "It didn't draw right?";
/// The card of the button that opens the helper.
pub const OPEN_HINT: &str = "Helps when a cut went wrong: it lists what to check, in order. Its buttons change only this job.\nTell FlatCraft what went wrong first. Undo takes each change back.";
/// The card of the list's Cut the test: what it does, and where.
pub const TEST_CUT_CARD: &str = "Adds the peel test and sends only that test to your machine.\nA plotter cuts it, File Output writes it as a file. The Simulator plays only whole jobs, so pick another machine first.";
/// The line under the title.
pub const ASK: &str = "What happened? Pick the closest.";
/// The card of Close.
pub const CLOSE_HINT: &str =
    "Closes the helper. What you changed with its buttons stays, and Undo takes it back.";
/// The marker of an item FlatCraft sees as the likely cause.
pub const LIKELY: &str = "Likely the cause";

/// The open helper.
#[derive(Debug, Clone, Default)]
pub struct TroubleshootState {
    pub open: bool,
    pub symptom: Option<Symptom>,
    /// The list shown, and what it was made from.
    cache: Option<(Key, Checklist)>,
    /// Where the peel test of that list can go.
    peel: Option<TestRoom>,
    builds: usize,
}

/// What a checklist was made from: it is made again only when one of
/// these changed. The document's revision stands for its objects and job
/// settings, so nothing big is cloned or compared each frame; the presets
/// are compared because their notes and values change outside the
/// document.
#[derive(Debug, Clone, PartialEq)]
struct Key {
    doc_id: u64,
    doc_rev: u64,
    symptom: Symptom,
    step: u32,
    plotter: Option<flatcraft_device::PlotterProfile>,
    material: Option<flatcraft_materials::MaterialProfile>,
    last_good: Option<LastGood>,
}

impl Key {
    /// True when the snapshot still gives this key (no clone).
    fn matches(&self, snap: &Snapshot, symptom: Symptom) -> bool {
        self.doc_id == snap.doc_id
            && self.doc_rev == snap.doc_rev
            && self.symptom == symptom
            && self.step == snap.active_step.0
            && self.plotter == snap.plotter
            && self.material == snap.material
            && self.last_good == snap.last_good
    }
}

impl TroubleshootState {
    /// Opens the helper with no symptom picked yet.
    pub fn open(&mut self) {
        self.open = true;
        self.symptom = None;
    }

    /// How often the checklist was made (tests).
    pub fn builds(&self) -> usize {
        self.builds
    }

    /// The checklist for the picked symptom on this snapshot's job, made
    /// again only when the document, the presets, the symptom or the last
    /// good cut changed. `None` before a symptom is picked or without a
    /// job input.
    pub fn checklist(&mut self, snap: &Snapshot) -> Option<&Checklist> {
        let symptom = self.symptom?;
        let Some(Ok(input)) = &snap.job_input else {
            self.cache = None;
            return None;
        };
        if !self
            .cache
            .as_ref()
            .is_some_and(|(k, _)| k.matches(snap, symptom))
        {
            // Only on the document's cached cut geometry: a frame never
            // builds it. Until the plan's worker has filled the cache, the
            // last list of this document and symptom stays.
            if input.cut_geometry_if_ready().is_none() {
                return self
                    .cache
                    .as_ref()
                    .filter(|(k, _)| {
                        (k.doc_id, k.symptom, k.step) == (snap.doc_id, symptom, snap.active_step.0)
                    })
                    .map(|(_, c)| c);
            }
            // About the active step, the one the buttons change.
            let input = match &snap.material {
                Some(m) => &input.about(snap.active_step, m),
                None => input,
            };
            let list = troubleshoot::checklist(input, symptom, snap.last_good.as_ref());
            let key = Key {
                doc_id: snap.doc_id,
                doc_rev: snap.doc_rev,
                symptom,
                step: snap.active_step.0,
                plotter: snap.plotter.clone(),
                material: snap.material.clone(),
                last_good: snap.last_good.clone(),
            };
            // The list says whether the mat has room; without it, only a
            // new project may have.
            self.peel = list
                .items
                .iter()
                .find(|i| i.check == Check::TestCut)
                .map(|i| match i.blocked.is_empty() {
                    true => TestRoom::Here,
                    false => room_for(
                        &input.plotter,
                        &input.job,
                        &input.taken_boxes(),
                        peel_page(),
                    ),
                });
            self.builds += 1;
            self.cache = Some((key, list));
        }
        self.cache.as_ref().map(|(_, c)| c)
    }
}

/// The words of the button and the title, for the tool of the active step.
pub fn words(snap: &Snapshot) -> (&'static str, &'static str) {
    if super::cut::draws(snap) {
        (LABEL_PEN, TITLE_PEN)
    } else {
        (LABEL, TITLE)
    }
}

/// The most characters of a step's name in the title: two lines, clear of
/// the close button.
const MAX_NAME: usize = 40;

/// The dialog's title: with several steps it names the one the list is
/// about, "It didn't cut right? - Kiss cut", and steps of the same name by
/// their place in the job, "Kiss cut (2 of 3)".
pub fn title(snap: &Snapshot) -> String {
    let (_, title) = words(snap);
    let steps = &snap.steps;
    let at = steps.iter().position(|s| s.id == snap.active_step.0);
    let Some(i) = at.filter(|_| steps.len() > 1) else {
        return title.to_string();
    };
    let name = &steps[i].name;
    let shown = match name.char_indices().nth(MAX_NAME) {
        Some((end, _)) => format!("{}...", name[..end].trim_end()),
        None => name.clone(),
    };
    if steps.iter().filter(|s| &s.name == name).count() == 1 {
        format!("{title} - {shown}")
    } else {
        format!("{title} - {shown} ({} of {})", i + 1, steps.len())
    }
}

/// Draws the open helper and collects what its buttons ask for.
pub fn show(
    ctx: &egui::Context,
    st: &mut TroubleshootState,
    snap: &Snapshot,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    if !st.open {
        return;
    }
    let dialog = Dialog::new("troubleshoot", Kind::Info, title(snap))
        .body(ASK)
        .cancel("Close")
        .cancel_hint(CLOSE_HINT);
    let mut close = false;
    let answer = dialog.show(ctx, t, |ui| {
        ui.add_space(metrics::SPACE_4);
        ui.horizontal_wrapped(|ui| {
            let tool = snap.step().tool;
            for s in Symptom::ALL {
                let label = s.label_for(tool);
                let r = ui.add(egui::Button::new(label).selected(st.symptom == Some(s)));
                card(&r, label, s.description_for(tool), None, false);
                if r.clicked() {
                    st.symptom = Some(s);
                }
            }
        });
        if st.symptom.is_none() {
            return;
        }
        ui.add_space(metrics::SPACE_8);
        // One height for the list, whatever is picked: the dialog keeps
        // its size and place, so another pick never moves the buttons.
        let height = (ui.ctx().content_rect().height() * 0.55).clamp(160.0, 520.0);
        ui.allocate_ui(egui::vec2(ui.available_width(), height), |ui| {
            ui.set_min_height(height);
            ui.set_max_height(height);
            if let Some(Err(e)) = &snap.job_input {
                ui.add(egui::Label::new(super::person_text(e)).wrap());
                return;
            }
            let doc_id = snap.doc_id;
            let material = snap.step().material_id.clone();
            let several = snap.several_steps();
            // Made first, so the room belongs to this list.
            st.checklist(snap);
            let peel = st.peel.unwrap_or(TestRoom::Here);
            let Some(list) = st.checklist(snap) else {
                return;
            };
            ui.add(egui::Label::new(RichText::new(&list.lead).color(t.text_dim)).wrap());
            ui.add_space(metrics::SPACE_4);
            ui.spacing_mut().scroll = egui::style::ScrollStyle::solid();
            egui::ScrollArea::vertical()
                .id_salt(("flatcraft-troubleshoot-list", list.symptom.as_str()))
                .auto_shrink([false, false])
                .show(ui, |ui| {
                    // A button of one step is none of another's: a click that
                    // began before another step showed counts for nothing.
                    ui.push_id(list.settings.step, |ui| {
                        let about = (doc_id, material.as_str(), peel, several);
                        for (n, it) in list.items.iter().enumerate() {
                            if n > 0 {
                                ui.add_space(metrics::SPACE_8);
                            }
                            close |= item_row(ui, n + 1, it, list, about, t, actions);
                        }
                    });
                });
        });
    });
    if answer.is_some() || close {
        st.open = false;
    }
}

/// One item: number and title, the message (its card has the hint), the
/// marker when it is the likely cause, then its buttons (the force item
/// also goes to Materials with the job's `material` picked, which closes
/// the helper). Returns true when "Show me" (it leaves for Layout) or Cut
/// the test (it goes to Prepare to send the test) was clicked, so the helper
/// closes.
fn item_row(
    ui: &mut Ui,
    number: usize,
    it: &Item,
    list: &Checklist,
    (doc_id, material, peel, several): (u64, &str, TestRoom, bool),
    t: &Tokens,
    actions: &mut Vec<Action>,
) -> bool {
    let mut leave = false;
    let title = format!("{number}. {}", it.title);
    let r = ui.label(RichText::new(&title).font(metrics::section_title()));
    card(&r, &it.title, &by_sentence(&it.hint), None, false);
    if it.likely {
        ui.horizontal(|ui| {
            let (dot, _) = ui.allocate_exact_size(
                egui::vec2(
                    metrics::MARKER_W,
                    metrics::line_height(ui, &metrics::body()),
                ),
                egui::Sense::hover(),
            );
            ui.painter().circle_filled(dot.center(), 3.5, t.warn);
            ui.label(RichText::new(LIKELY).color(t.warn_text));
        });
    }
    let r = ui.add(egui::Label::new(it.message.as_str()).wrap());
    card(&r, &it.title, &by_sentence(&it.hint), None, false);
    if it.check == Check::LastGood
        && let Some(g) = &list.last_good
    {
        ui.label(
            RichText::new(format!("Cut on {}", super::outcome::day(&g.date))).color(t.text_dim),
        );
    }
    // What Materials knows about force is for cutting.
    let opens_materials = it.check == Check::Force && list.settings.tool == Tool::Blade;
    let buttons = !it.fixes.is_empty()
        || !it.blocked.is_empty()
        || !it.object_ids.is_empty()
        || opens_materials;
    if !buttons {
        return false;
    }
    ui.horizontal_wrapped(|ui| {
        // The test cut item's fix adds the peel test; in the window its
        // button is Cut the test, which also sends it, like the test cut
        // card's, or Test in a new project without room.
        if it.check == Check::TestCut {
            let b = super::materials::peel_button(peel, TEST_CUT_CARD);
            let r = ui.add_enabled(b.why.is_none(), egui::Button::new(b.label));
            card(&r, b.label, b.card, b.why, false);
            if r.clicked() {
                actions.push(super::materials::peel_action(peel, doc_id));
                leave = true;
            }
            return;
        }
        for fix in &it.fixes {
            // The registry's own id: a fix names a real command.
            let Some(command) = flatcraft_engine::registry::get(&fix.command) else {
                continue;
            };
            let r = ui.button(fix.label.as_str());
            card(&r, &fix.label, &by_sentence(&fix.description), None, false);
            if r.clicked() {
                actions.push(Action::run(doc_id, command.id(), fix.args.clone()));
            }
        }
        for b in &it.blocked {
            let r = ui.add_enabled(false, egui::Button::new(b.label.as_str()));
            card(
                &r,
                &b.label,
                &blocked_card(it.check, &b.label, several),
                Some(&b.reason),
                false,
            );
        }
        if opens_materials {
            use super::materials_window::text::{TROUBLESHOOT_OPEN, TROUBLESHOOT_OPEN_HINT};
            let r = ui.button(TROUBLESHOOT_OPEN);
            card(&r, TROUBLESHOOT_OPEN, TROUBLESHOOT_OPEN_HINT, None, false);
            if r.clicked() {
                actions.push(Action::OpenMaterials {
                    select: Some(material.to_string()),
                });
            }
        }
        if !it.object_ids.is_empty() {
            let r = ui.button("Show me");
            card(&r, "Show me", super::report::SHOW_ME_HINT, None, false);
            if r.clicked() {
                actions.push(Action::ShowMe {
                    doc_id,
                    ids: it.object_ids.clone(),
                });
                leave = true;
            }
        }
    });
    leave
}

/// What a dimmed button would do, under the reason it cannot.
fn blocked_card(check: Check, label: &str, several: bool) -> String {
    let text: String = match check {
        Check::Mirror if label == "Mirror back" => {
            "Mirrors the whole layout back as one group, so it reads right on material that is not iron-on.".into()
        }
        Check::Mirror if label == "Mirror the whole layout" => {
            "Sets the cut's Mirror to Whole layout, so the cut is flipped. The design on the canvas stays as it is.\nIt is for material cut from the back.".into()
        }
        Check::Mirror => {
            "Mirrors the objects you mirrored by hand back, so only the cut flips them.".into()
        }
        Check::CutOrder => {
            "Sets the strategy of this document to Outlines last, so every outline is cut after its holes and inner pieces.".into()
        }
        Check::LastGood => {
            "Sets this job's speed, force and passes to those of your last good cut.".into()
        }
        _ => "Changes this job's setting. Only this job changes, not the material.".into(),
    };
    match (several, check) {
        (true, Check::Mirror) | (false, _) => text,
        (true, _) => troubleshoot::of_this_step(&text),
    }
}
