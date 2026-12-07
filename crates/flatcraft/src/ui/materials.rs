//! The material picker: presets in groups, a hover card per material with
//! its tips and values, the "Start with a test cut" hint for a material
//! never cut, and the Cut stage's mirror reminder for iron-on material.

use crate::ui::metrics;
use egui::{RichText, Ui};
use flatcraft_device::{MatTack, MaterialGroup, MaterialProfile, ProfileStore, presets};
use flatcraft_engine::cutlog::CutLog;
use flatcraft_engine::troubleshoot::Item;

use super::Action;
use super::inspector::blocks::HintButton;
use super::prepare::Snapshot;
use super::theme::Tokens;

/// One entry of the material picker.
#[derive(Debug, Clone, PartialEq)]
pub struct MaterialCard {
    pub id: String,
    pub name: String,
    pub system: bool,
    pub group: MaterialGroup,
    /// The preset with inheritance resolved; `None` when it cannot be read.
    pub profile: Option<MaterialProfile>,
    /// The cut log has a cut with this material.
    pub cut_before: bool,
}

/// The picker entries in picker order: by group, the built-in presets in
/// the order they ship ([`presets::MATERIALS`]), then the person's own by
/// name.
pub fn cards(profiles: &ProfileStore, log: &CutLog) -> Vec<MaterialCard> {
    let rank = |id: &str| {
        presets::MATERIALS
            .iter()
            .position(|(p, _)| *p == id)
            .unwrap_or(usize::MAX)
    };
    let mut out: Vec<MaterialCard> = profiles
        .materials()
        .into_iter()
        .map(|i| {
            let profile = profiles.material(&i.id).ok();
            MaterialCard {
                group: profile.as_ref().map_or(MaterialGroup::Other, |m| m.group),
                cut_before: log.has_cut(&i.id),
                id: i.id,
                name: i.name,
                system: i.system,
                profile,
            }
        })
        .collect();
    out.sort_by(|a, b| {
        let g = |c: &MaterialCard| MaterialGroup::ALL.iter().position(|x| *x == c.group);
        g(a).cmp(&g(b))
            .then(b.system.cmp(&a.system))
            .then(rank(&a.id).cmp(&rank(&b.id)))
            .then(a.name.to_lowercase().cmp(&b.name.to_lowercase()))
    });
    out
}

/// The picker entries, built again only when the presets (their store
/// revision) or the cut log change, not on every frame.
#[derive(Debug, Clone, Default)]
pub struct CardsCache {
    key: Option<(u64, std::sync::Arc<CutLog>)>,
    cards: Vec<MaterialCard>,
    /// How often the entries were built (for tests).
    pub builds: u64,
}

impl CardsCache {
    pub fn get(
        &mut self,
        profiles: &ProfileStore,
        log: &std::sync::Arc<CutLog>,
    ) -> Vec<MaterialCard> {
        let fresh = self
            .key
            .as_ref()
            .is_some_and(|(r, l)| *r == profiles.revision() && std::sync::Arc::ptr_eq(l, log));
        if !fresh {
            self.cards = cards(profiles, log);
            self.builds += 1;
            self.key = Some((profiles.revision(), log.clone()));
        }
        self.cards.clone()
    }
}

/// What a mat tack means for this material, with the term explained.
pub fn tack_text(t: MatTack) -> &'static str {
    match t {
        MatTack::Light => {
            "Mat: light grip. The mat's tack is how sticky it is; a light one lets thin paper go without tearing."
        }
        MatTack::Standard => {
            "Mat: standard grip. The mat's tack is how sticky it is; the standard one holds most materials."
        }
        MatTack::Strong => {
            "Mat: strong grip. The mat's tack is how sticky it is; a strong one keeps stiff sheets from shifting."
        }
    }
}

/// What the backing sheet means for this material.
pub fn backing_text(backing: bool) -> &'static str {
    if backing {
        "It sits on a backing sheet: small loose parts stay on it until you lift them (with transfer tape for vinyl)."
    } else {
        "It has no backing sheet, so small loose parts, like the middle of an O, fall out."
    }
}

/// The sentence on mirroring iron-on material.
pub const MIRROR_TEXT: &str = "Iron-on is cut from the back, so the design is cut mirrored (flipped left to right) and reads right once it is ironed on.";

/// The hint for a material never cut.
pub const NEVER_CUT_TEXT: &str = "You have not cut it on this computer yet: start with a test cut.";

/// The hover card of a picker entry: the tips, the starting values, the
/// mat, the backing sheet, mirroring for iron-on, and the test cut hint.
pub fn card_text(c: &MaterialCard) -> String {
    let Some(m) = &c.profile else {
        return "This preset cannot be read. Open Settings, Presets to see why and fix it.".into();
    };
    let mut parts = Vec::new();
    if let Some(tips) = m.tips.as_deref().filter(|s| !s.trim().is_empty()) {
        parts.push(tips.trim().to_string());
    }
    let passes = if m.passes == 1 {
        "1 pass".to_string()
    } else {
        format!("{} passes", m.passes)
    };
    let blade = m
        .blade_depth_hint
        .as_deref()
        .map(|h| format!(", {h} (the number you turn the blade to by hand)"))
        .unwrap_or_default();
    parts.push(format!(
        "Starts at speed {}, force {}, {passes}{blade}.",
        m.speed, m.force
    ));
    parts.push(tack_text(m.mat_tack).to_string());
    parts.push(backing_text(m.backing).to_string());
    if flatcraft_engine::troubleshoot::iron_on(m) {
        parts.push(MIRROR_TEXT.to_string());
    }
    if !c.cut_before {
        parts.push(NEVER_CUT_TEXT.to_string());
    }
    parts.join("\n\n")
}

/// The card of a group heading in the picker.
pub fn group_hint(g: MaterialGroup) -> &'static str {
    match g {
        MaterialGroup::Vinyl => {
            "Self-adhesive vinyl on a backing sheet, for decals, signs and labels. You lift the finished design with transfer tape."
        }
        MaterialGroup::IronOn => {
            "Heat transfer vinyl that you iron onto fabric. It is cut from the back, so the design is cut mirrored (flipped left to right)."
        }
        MaterialGroup::PaperAndCard => {
            "Paper, card, kraft, vellum and sticker paper. Most have no backing sheet, so small loose parts fall out."
        }
        MaterialGroup::Other => {
            "Stencil film, window cling, magnet sheets, and your own materials that have no group."
        }
    }
}

/// The card of the picker itself.
pub const PICKER_HINT: &str = "What you cut. It sets the starting speed, force and passes, and the card of each material says which side goes up and which mat to use. Hover a material in the list to read it.";

/// The material picker: a combo grouped by kind of material. Returns the
/// combo and the picked material's id when it differs from the
/// document's. Its card is [`picker_card`]; the row that holds it shows it.
pub fn picker(ui: &mut Ui, snap: &Snapshot, t: &Tokens) -> (egui::Response, Option<String>) {
    let current = &snap.step().material_id;
    let text = snap
        .material
        .as_ref()
        .map_or(current.as_str(), |m| m.name.as_str());
    grouped_combo(
        ui,
        egui::IdSalt::new("Material"),
        current,
        text,
        &snap.material_cards,
        t,
        ui.available_width(),
    )
}

/// The grouped combo itself, for any place that picks a material: group
/// headings with a card each, one entry per material with its card.
/// `id_salt` keeps the popups of two pickers apart. Returns the combo and
/// the picked material's id when it differs from `current`.
pub fn grouped_combo(
    ui: &mut Ui,
    id_salt: egui::IdSalt,
    current: &str,
    text: &str,
    cards: &[MaterialCard],
    t: &Tokens,
    width: f32,
) -> (egui::Response, Option<String>) {
    let mut picked = None;
    let r = egui::ComboBox::from_id_salt(id_salt)
        .selected_text(text)
        .width(width)
        .truncate()
        .height(600.0)
        .show_ui(ui, |ui| {
            for group in MaterialGroup::ALL {
                let mut entries = cards.iter().filter(|c| c.group == group).peekable();
                if entries.peek().is_none() {
                    continue;
                }
                let h = ui.label(
                    RichText::new(group.label())
                        .font(metrics::subsection_title())
                        .color(t.text_dim),
                );
                super::groups::card(&h, group.label(), group_hint(group), None, true);
                for c in entries {
                    let r = ui.selectable_label(c.id == current, &c.name);
                    super::groups::card(&r, &c.name, &card_text(c), None, true);
                    if r.clicked() && c.id != current {
                        picked = Some(c.id.clone());
                    }
                }
            }
        });
    (r.response, picked)
}

/// The notice after a new material cleared the values set by hand.
/// `cleared` are the names in the order they went back ("force", "passes").
pub fn material_toast(cleared: &[&str], material: &str) -> String {
    let names = match cleared {
        [] => String::new(),
        [a] => (*a).to_string(),
        [init @ .., last] => format!("{} and {last}", init.join(", ")),
    };
    format!(
        "Fresh material, fresh settings: the {names} you set by hand went back to {material}'s values."
    )
}

/// The card of the material picker, with the picked material's card.
pub fn picker_card(snap: &Snapshot) -> String {
    let current = &snap.step().material_id;
    match snap.material_cards.iter().find(|c| &c.id == current) {
        Some(c) => format!("{PICKER_HINT}\n\n{}: {}", c.name, card_text(c)),
        None => PICKER_HINT.to_string(),
    }
}

/// A preset file for the document's material that was skipped at load.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct Skipped {
    pub reason: String,
    /// Skipped because a built-in preset has its id.
    pub shadows_system: bool,
}

/// The Job card line when the person's own preset file for the
/// document's material id was not loaded (see `ProfileStore::diagnostics`):
/// worded after why.
pub fn skipped_text(shadows_system: bool) -> &'static str {
    if shadows_system {
        "Your own preset file with this id is not loaded, because a built-in preset has the id now. The built-in values are used."
    } else {
        "Your own preset file for this material could not be read, so it is not used."
    }
}

/// Shows [`skipped_text`] with the reason on its card.
pub fn skipped_note(ui: &mut Ui, snap: &Snapshot, t: &Tokens) {
    let Some(skipped) = &snap.material_skipped else {
        return;
    };
    let reason = &skipped.reason;
    ui.add_space(metrics::SPACE_4);
    let text = skipped_text(skipped.shadows_system);
    let r = ui.add(egui::Label::new(RichText::new(text).color(t.danger)).wrap());
    super::groups::card(
        &r,
        "Preset file not loaded",
        &format!("{reason}. Settings, Materials lists the file and why."),
        None,
        false,
    );
}

/// The test cut hint's heading.
pub const TEST_CUT_TITLE: &str = "Start with a test cut";
/// The id of the test cut hint, for hiding it (`Preferences.hidden_tips`).
pub const TEST_CUT_TIP: &str = "job.test_cut";
/// The test cut hint's button (and the troubleshooter's test cut item's).
pub const TEST_CUT_BUTTON: &str = "Cut the test";
/// The card of [`TEST_CUT_BUTTON`].
pub const TEST_CUT_CARD: &str = "Puts the peel test on a free spot of the mat, away from your design, and cuts only that: two 20 mm squares, one with a triangle and one with a circle inside. Peel it, look, then send the rest. Your design is not cut yet.";

/// The card of the test cut hint. What a good test cut looks like
/// depends on the backing sheet: on one, the blade must not go through it.
pub fn test_cut_text(material: &str, backing: bool) -> String {
    let good = if backing {
        "a good cut lets both squares peel off the backing cleanly while the triangle and the circle stay behind, and the backing shows only a light line, not a cut through it. If the backing is cut through, lower the force"
    } else {
        "a good cut goes all the way through: both squares come free and the triangle and the circle drop out. If a corner still hangs on, raise the force a little or cut again"
    };
    format!(
        "You have not cut {material} on this computer yet, so these are starting values, not your values. Cut the peel test first and look at it: {good}. A test cut is cheaper than a ruined sheet."
    )
}

/// Why the test cut button is dimmed: the engine's refusal of the peel
/// test on a full mat, word for word.
pub const NO_ROOM: &str = "There is no free spot for the peel test: it needs 53 x 28 mm with 5 mm around it. Move your design closer together, or pick a larger mat.";

/// The id that folds the test cut card of `material` to its one-line
/// hint (in `Preferences.hidden_tips`, like a hidden tip): set by the
/// card's X and by the first Send.
pub fn test_cut_fold_id(material: &str) -> String {
    format!("{TEST_CUT_TIP}.folded/{material}")
}

/// Folds the test cut card of `material` to its one-line hint.
pub fn fold_test_cut(ctx: &egui::Context, material: &str) {
    let id = test_cut_fold_id(material);
    if !super::inspector::blocks::tip_hidden(ctx, &id) {
        super::inspector::blocks::hide_tip(ctx, &id);
    }
}

/// True once a real send with `material` folded its test cut card.
pub fn test_cut_was_folded(ctx: &egui::Context, material: &str) -> bool {
    super::inspector::blocks::tip_hidden(ctx, &test_cut_fold_id(material))
}

/// The one-line hint the test cut card folds to.
pub fn test_cut_line(material: &str) -> String {
    format!("First time on {material}?")
}

/// The card of that line's link: the button's own.
pub const TEST_CUT_LINE_CARD: &str = TEST_CUT_CARD;

/// "Start with a test cut" in the Job panel's Machine and material
/// section and in the Cut panel, for a material the cut log has never
/// seen, while the document has something on the mat. The full card shows
/// once per material; its X or the first Send folds it to one line with
/// the same button, and that line's X hides the tip for good (Settings
/// shows it again). The button is Cut the test ([`Action::CutTheTest`]);
/// it is dimmed, with the reason, when the mat has no room for the peel
/// test.
pub fn test_cut_hint(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let Some(tc) = &snap.test_cut else {
        return;
    };
    // An empty document has nothing to test the cut for yet.
    if snap.objects.is_empty() {
        return;
    }
    let ctx = ui.ctx().clone();
    if super::inspector::blocks::tip_hidden(&ctx, TEST_CUT_TIP) {
        return;
    }
    let name = snap
        .material
        .as_ref()
        .map_or(snap.step().material_id.as_str(), |m| m.name.as_str());
    let fold = test_cut_fold_id(&snap.step().material_id);
    let why = (!tc.room).then_some(NO_ROOM);
    let backing = snap.material.as_ref().is_none_or(|m| m.backing);
    if super::inspector::blocks::tip_hidden(&ctx, &fold) {
        if test_cut_folded(ui, name, backing, why, t) {
            actions.push(Action::CutTheTest {
                doc_id: snap.doc_id,
            });
        }
        return;
    }
    let text = test_cut_text(name, backing);
    ui.add_space(metrics::SPACE_4);
    let issue = format!("You have not cut {name} yet. Cut the peel test first, then the design.");
    let button = super::inspector::blocks::HintButton {
        label: TEST_CUT_BUTTON,
        card: TEST_CUT_CARD,
        why,
    };
    let clicked = super::inspector::blocks::hint_card(
        ui,
        t,
        Some(&fold),
        Some((TEST_CUT_TITLE, &text)),
        &issue,
        &[button],
    );
    if clicked == Some(0) {
        actions.push(Action::CutTheTest {
            doc_id: snap.doc_id,
        });
    }
}

/// The folded test cut hint: one dimmed line with the button as a link
/// and an X that hides the tip for good. Returns whether the link was
/// clicked.
fn test_cut_folded(ui: &mut Ui, name: &str, backing: bool, why: Option<&str>, t: &Tokens) -> bool {
    use super::inspector::blocks;
    ui.add_space(metrics::SPACE_4);
    let mut clicked = false;
    ui.horizontal(|ui| {
        // The short name keeps the line short in a narrow panel; the card
        // has the whole name.
        let line = test_cut_line(super::inspector::blocks::short_name(name));
        let r = ui.label(
            RichText::new(&line)
                .font(metrics::secondary())
                .color(t.text_dim),
        );
        super::groups::card(
            &r,
            TEST_CUT_TITLE,
            &test_cut_text(name, backing),
            None,
            false,
        );
        let link = ui.add_enabled(
            why.is_none(),
            egui::Button::new(
                RichText::new(TEST_CUT_BUTTON)
                    .font(metrics::secondary())
                    .color(t.prepare_ink),
            )
            .frame(false),
        );
        super::settings::set_name(ui, &link, TEST_CUT_BUTTON);
        super::groups::card(&link, TEST_CUT_BUTTON, TEST_CUT_LINE_CARD, why, false);
        clicked = link.clicked();
        ui.with_layout(egui::Layout::right_to_left(egui::Align::Center), |ui| {
            if blocks::hide_tip_button(ui, t) {
                blocks::hide_tip(ui.ctx(), TEST_CUT_TIP);
            }
        });
    });
    clicked
}

/// The key of [`TestCutCache`]: the document, its revision, and the
/// plotter and material the room is measured with.
type RoomKey = (
    u64,
    u64,
    Option<flatcraft_device::PlotterProfile>,
    Option<MaterialProfile>,
);

/// Whether the mat has room for the peel test's page, measured once per
/// document revision, plotter and material: finding the spot builds a job
/// input (a copy of the document), which is too much for every frame.
#[derive(Debug, Clone, Default)]
pub struct TestCutCache {
    key: Option<RoomKey>,
    room: bool,
    /// How often the room was measured (for tests).
    pub builds: u64,
}

impl TestCutCache {
    /// The cached answer for this key, or `measure`'s new one.
    pub fn room(
        &mut self,
        doc_id: u64,
        revision: u64,
        plotter: &Option<flatcraft_device::PlotterProfile>,
        material: &Option<MaterialProfile>,
        measure: impl FnOnce() -> bool,
    ) -> bool {
        let fresh = self.key.as_ref().is_some_and(|(d, r, p, m)| {
            *d == doc_id && *r == revision && p == plotter && m == material
        });
        if !fresh {
            self.room = measure();
            self.builds += 1;
            self.key = Some((doc_id, revision, plotter.clone(), material.clone()));
        }
        self.room
    }
}

/// Whether the Job card offers a test cut (see [`test_cut_hint`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TestCut {
    /// The mat has a free spot for the peel test's page.
    pub room: bool,
}

/// The reminder's heading.
pub const MIRROR_TITLE: &str = "Mirror for iron-on";
/// The reminder's button: the troubleshooter's mirror fix under a name of
/// its own, so the two never read alike when both are open.
pub const MIRROR_BUTTON: &str = "Mirror the layout";

/// The Cut stage's reminder when the step shown is cut from iron-on
/// material and its design is not (all) mirrored: the troubleshooter's
/// mirror item with its fix, for the objects of that step only. It never
/// blocks the send button. A pen step draws, so it never gets one.
/// `planned` is the input of the Cut workspace's plan when it is the
/// step's input now: the step's objects in its material, as a send cuts
/// them, with the cut geometry its worker built.
pub fn iron_on_reminder(
    ui: &mut Ui,
    snap: &Snapshot,
    planned: Option<&flatcraft_engine::job::JobInput>,
    t: &Tokens,
    actions: &mut Vec<Action>,
) {
    let Some(Ok(now)) = &snap.step_input else {
        return;
    };
    let pen = snap.step().tool == flatcraft_core::document::Tool::Pen;
    // Worked out once per document state and step, and only on the cut
    // geometry the plan's worker built: a frame never builds it. Until
    // the plan is there, the last answer for this document and step
    // stays, so the card does not blink.
    let id = egui::Id::unique("flatcraft-iron-on-reminder");
    let active = snap.active_step.0;
    let key = (snap.doc_id, snap.doc_rev, snap.profiles_rev, active);
    type Memo = ((u64, u64, u64, u32), Option<Item>);
    let memo: Option<Memo> = ui.ctx().data(|d| d.get_temp(id));
    let ready = planned.filter(|p| p.cut_geometry_if_ready().is_some());
    let item = match memo {
        Some((k, item)) if k == key => item,
        // Not iron-on: no reminder, and nothing to build for it.
        _ if pen || !flatcraft_engine::troubleshoot::iron_on(&now.material) => None,
        old => {
            if let Some(input) = ready {
                let item = flatcraft_engine::troubleshoot::iron_on_reminder(input);
                ui.ctx()
                    .data_mut(|d| d.insert_temp(id, (key, item.clone())));
                item
            } else {
                // The last answer of this document and step, while every
                // object it names (and its Mirror button would change)
                // still exists.
                old.filter(|(k, _)| k.0 == snap.doc_id && k.3 == active)
                    .and_then(|(_, item)| item)
                    .filter(|item| names_only_objects_of(item, snap))
            }
        }
    };
    let Some(item) = item else {
        return;
    };
    show_reminder(ui, &item, snap.doc_id, t, actions);
}

/// True if every object `item` names, in "Show me" and in its fixes'
/// `ids`, is in the snapshot's document.
fn names_only_objects_of(item: &Item, snap: &Snapshot) -> bool {
    let exists = |id: u64| snap.objects.iter().any(|o| o.id == id);
    let in_args = item.fixes.iter().flat_map(|f| {
        f.args
            .get("ids")
            .and_then(serde_json::Value::as_array)
            .into_iter()
            .flatten()
            .filter_map(serde_json::Value::as_u64)
            .collect::<Vec<_>>()
    });
    item.object_ids.iter().copied().chain(in_args).all(exists)
}

/// The reminder as a hint card: its title, the message, the mirror
/// button, and the same button dimmed with its reason where the fix is
/// blocked.
fn show_reminder(ui: &mut Ui, item: &Item, doc_id: u64, t: &Tokens, actions: &mut Vec<Action>) {
    // The registry's own id: a fix names a real command.
    let fixes: Vec<Action> = item
        .fixes
        .iter()
        .filter_map(|fix| {
            let command = flatcraft_engine::registry::get(&fix.command)?;
            Some(Action::run(doc_id, command.id(), fix.args.clone()))
        })
        .collect();
    let mut buttons: Vec<HintButton> = item
        .fixes
        .iter()
        .filter(|fix| flatcraft_engine::registry::get(&fix.command).is_some())
        .map(|fix| HintButton {
            label: MIRROR_BUTTON,
            card: &fix.description,
            why: None,
        })
        .collect();
    buttons.extend(item.blocked.iter().map(|bl| HintButton {
        label: MIRROR_BUTTON,
        card: &item.hint,
        why: Some(&bl.reason),
    }));
    ui.add_space(metrics::SPACE_4);
    if let Some(i) = super::inspector::blocks::hint_card(
        ui,
        t,
        None,
        Some((MIRROR_TITLE, &item.hint)),
        &item.message,
        &buttons,
    ) && let Some(action) = fixes.get(i)
    {
        actions.push(action.clone());
    }
    ui.add_space(metrics::SPACE_4);
}

/// The left-out card's heading.
pub const LEFT_OUT_TITLE: &str = "Test cut done";
/// The left-out card's button.
pub const LEFT_OUT_BUTTON: &str = "Put it back";
/// The card of that button.
pub const LEFT_OUT_BUTTON_CARD: &str =
    "Puts the test back into the job, so the next Send cuts it too.";

/// The left-out card's text for the test `name`.
pub fn left_out_text(name: &str) -> String {
    format!(
        "'{name}' was cut on its own, so Send leaves it out and cuts the rest. Put it back to cut it with the next Send."
    )
}

/// The left-out card's text for the tests `names` (at least one): the
/// spec's text for one, and for more the first name and how many more
/// ("'Peel test' and 2 more tests were cut on their own, ...").
pub fn left_out_text_of(names: &[String]) -> String {
    match names {
        [] => String::new(),
        [one] => left_out_text(one),
        [a, b] => left_out_many(&format!("'{a}' and '{b}'")),
        [first, rest @ ..] => left_out_many(&format!("'{first}' and {} more tests", rest.len())),
    }
}

/// [`left_out_text_of`] for several tests, named by `who`.
fn left_out_many(who: &str) -> String {
    format!(
        "{who} were cut on their own, so Send leaves them out and cuts the rest. Put them back to cut them with the next Send."
    )
}

/// The Cut panel's card while a test was cut on its own with Cut selected
/// only (`Object::cut_alone`): Send leaves it out, and Put it back
/// (`job.put_back`) brings every such test back into the next Send. It
/// names the first of them and says how many more there are.
pub fn left_out_card(ui: &mut Ui, snap: &Snapshot, t: &Tokens, actions: &mut Vec<Action>) {
    let names: Vec<String> = snap
        .objects
        .iter()
        .filter(|o| o.cut_alone)
        .map(|o| o.name.clone())
        .collect();
    if names.is_empty() {
        return;
    }
    let text = left_out_text_of(&names);
    let button = HintButton {
        label: LEFT_OUT_BUTTON,
        card: LEFT_OUT_BUTTON_CARD,
        why: None,
    };
    ui.add_space(metrics::SPACE_4);
    let clicked = super::inspector::blocks::tone_card(
        ui,
        t,
        None,
        Some((LEFT_OUT_TITLE, &text)),
        &text,
        &[],
        None,
        super::inspector::blocks::Tone::Info,
        &[button],
    );
    if clicked == Some(0) {
        actions.push(Action::PutBack {
            doc_id: snap.doc_id,
        });
    }
}
