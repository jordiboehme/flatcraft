//! The Material card on the left of Prepare: the material of the step you
//! work on, the values the job is sent with, your setting and FlatCraft's
//! suggestion (the lines of the Job card), the last good cut of it on the
//! machine the job goes to, the force ladder, and the way to Materials.
//!
//! It shows no number as sent that is not sent, and every number is of the
//! machine and the preset the job goes to ([`Snapshot::goes`]). Nothing is
//! edited here: the bar has the fields. A click counts for what the person
//! saw when they pressed ([`super::press`]), as in Materials.

use egui::{RichText, Ui};
use flatcraft_core::document::{Step, Tool};
use flatcraft_device::Protocol;
use flatcraft_engine::cutlog::{CutEntry, CutLanguage};
use flatcraft_engine::destination::Goes;
use flatcraft_engine::machines::Machine;
use flatcraft_engine::materials as engine_materials;
use flatcraft_engine::test_project::{MatTest, TestRoom};
use flatcraft_materials::MaterialProfile;
use flatcraft_materials::setting::SettingState;
use flatcraft_materials::suggest::Suggestion;

use super::frame::FrameCx;
use super::inspector::{blocks, job};
use super::jobs::tree::Swatch;
use super::materials::{self, LadderPages, TestCutCache};
use super::materials_window::text;
use super::prepare::Snapshot;
use super::press::{Aim, Presses, Spot};
use super::rails::{self, Side, SidePanel, Summary};
use super::tools::Setting;
use super::{Action, FlatCraftApp, cut, cut_bar, groups, lock, metrics, outcome, person_text};

/// The panel's title.
pub const TITLE: &str = "Material";

/// The canvas its edge never takes when it is dragged wide.
const CANVAS_W: f32 = 360.0;
/// The room beside the card that its edge never takes: the Plan panel, the
/// Machines panel and the canvas. So Send stays where it is.
pub const LEAVES: f32 = metrics::RIGHT_PANEL_W + metrics::MACHINES_PANEL_W + CANVAS_W;

/// What the card says without a material.
pub const PICK_FIRST: &str = "Pick a material in the toolbar first.";
/// The last good cut's line without one, and its card.
pub const NO_GOOD: &str = "No good cut on this machine yet.";
pub const NO_GOOD_CARD: &str =
    "Rate a cut as Worked and it shows here. A force ladder is the quick way to find the force.";
/// The title of the last good cut's card.
pub const GOOD_TITLE: &str = "Last good cut";
/// The card of Passes on a pen step.
pub const PEN_ONE_PASS: &str = "A pen draws every line once, whatever Passes says in the toolbar.";

/// "Last good cut: 10 Dec 2026, speed 3, force 18, 1 pass". A cut on an HPGL
/// machine got no force, and a speed only from its preset: the day and the
/// passes only.
pub fn good_line(e: &CutEntry) -> String {
    let day = text::day_words(&outcome::day(&e.date));
    let passes = job::passes_word(e.passes);
    match e.language {
        CutLanguage::Hpgl => format!("Last good cut: {day}, {passes}"),
        CutLanguage::Gpgl => format!(
            "Last good cut: {day}, speed {}, force {}, {passes}",
            e.speed, e.force
        ),
    }
}

/// The card of the last good cut's line.
pub fn good_card(e: &CutEntry) -> String {
    format!(
        "Your newest cut of this material on this machine that you rated Worked: \"{}\".",
        e.document
    )
}

// ---------------------------------------------------------------- state

/// What the ladder's page and the reason against it were worked out from.
#[derive(Debug, Clone, PartialEq)]
struct LadderKey {
    doc_id: u64,
    doc_rev: u64,
    profiles: u64,
    materials: u64,
    goes: Goes,
    /// The machine with its blade.
    machine: Option<Machine>,
    material: String,
}

/// The ladder of one [`LadderKey`].
#[derive(Debug, Clone)]
struct Ladder {
    /// Why the engine adds none.
    why: Option<String>,
    page: Option<kurbo::Vec2>,
}

/// What a click on the card works on or takes values from.
#[derive(Debug, Clone, PartialEq)]
struct Seen {
    doc_id: u64,
    /// The active step with its values set by hand.
    step: Step,
    goes: Goes,
    material: MaterialProfile,
    setting: SettingState,
    suggestion: Option<Suggestion>,
    /// Where the ladder goes, and why it cannot.
    ladder: (TestRoom, Option<String>),
}

/// The card between frames.
#[derive(Debug, Clone, Default)]
pub struct CardState {
    pages: LadderPages,
    rooms: TestCutCache,
    ladder: Option<(LadderKey, Ladder)>,
    ladder_builds: u64,
    aim: Aim<Seen>,
    presses: Presses<()>,
}

impl CardState {
    /// How often the ladder and its room were worked out (tests: not on
    /// every frame).
    #[doc(hidden)]
    pub fn builds(&self) -> (u64, u64) {
        (self.ladder_builds, self.rooms.builds)
    }
}

/// Where a force ladder of `m` can go, and why it cannot. Works it out again
/// only when something it reads changed.
fn ladder(
    app: &mut FlatCraftApp,
    snap: &Snapshot,
    m: &MaterialProfile,
) -> (TestRoom, Option<String>) {
    let no = |why: &str| (TestRoom::Here, Some(why.to_string()));
    if cut_bar::export_reason(snap).is_some() {
        return no(engine_materials::LADDER_NEEDS_MACHINE);
    }
    if snap.step().tool == Tool::Pen {
        return no(job::PEN_VALUES_WHY);
    }
    let key = LadderKey {
        doc_id: snap.doc_id,
        doc_rev: snap.doc_rev,
        profiles: snap.profiles_rev,
        materials: snap.materials_rev,
        goes: snap.goes.clone(),
        machine: snap.choice.machine.clone(),
        material: m.id.clone(),
    };
    let card = &mut app.ui.cut.material_card;
    let found = match card.ladder.take() {
        Some((k, found)) if k == key => found,
        _ => {
            card.ladder_builds += 1;
            let s = lock(&app.session);
            let on = key.goes.machine.as_ref();
            let why = engine_materials::ladder_plotter(&s, on).err();
            Ladder {
                page: match why {
                    Some(_) => None,
                    None => card.pages.get(&s, &m.id, on, false),
                },
                why: why.map(|e| person_text(&e)),
            }
        }
    };
    // Boxes of shapes that are still built may be old.
    let settled = !app.ui.prepare.cache.building_for(snap.doc_id);
    let room = match &found.why {
        Some(_) => TestRoom::Here,
        None => card.rooms.rooms(snap, [found.page, None], settled)[0],
    };
    let why = found.why.clone();
    card.ladder = Some((key, found));
    (room, why)
}

/// What a click on the ladder's button does.
fn ladder_action(snap: &Snapshot, m: &MaterialProfile, room: TestRoom) -> Action {
    let doc_id = snap.doc_id;
    let test = MatTest::Ladder {
        material: m.id.clone(),
        machine: snap.goes.machine.clone(),
        narrow: false,
    };
    match room {
        TestRoom::NewProject => Action::TestInNewProject { doc_id, test },
        _ => Action::CutTheLadder { doc_id, test },
    }
}

// ---------------------------------------------------------------- drawing

/// The rail: "Felt · speed 3 · force 18", without a value that is not sent.
pub fn summary(cx: &FrameCx<'_>) -> Summary {
    let mut parts = Vec::new();
    if let Some(snap) = cx.snap {
        let step = snap.step();
        parts.push(match &snap.material {
            Some(m) => m.name.clone(),
            None if snap.plotter.is_none() && !step.material_name.is_empty() => {
                step.material_name.clone()
            }
            None => text::NONE_PICKED_RAIL.to_string(),
        });
        if let Some([speed, force, _]) = job::values_sent(snap) {
            let sent = [("speed", speed), ("force", force)];
            let sent = sent.into_iter().filter(|(_, v)| v != "-");
            parts.extend(sent.map(|(name, v)| format!("{name} {v}")));
        }
    } else {
        debug_assert!(false, "this rail draws only with a snapshot");
    }
    Summary {
        parts,
        dot: None,
        filter: None,
    }
}

/// The open card.
pub fn content(ui: &mut Ui, cx: &mut FrameCx<'_>) {
    let Some(snap) = cx.snap else {
        debug_assert!(false, "this panel draws only with a snapshot");
        return;
    };
    blocks::panel_spacing(ui);
    let kind = SidePanel::Material;
    let fold = rails::header(ui, kind, Side::Left, TITLE);
    ui.add_space(metrics::SPACE_8);
    match &snap.material {
        Some(m) => with_material(ui, cx, snap, m),
        None => {
            let why = match snap.plotter {
                Some(_) => PICK_FIRST,
                None => cut::NO_PLOTTER,
            };
            blocks::note(ui, why, cx.app.tokens.text_dim);
        }
    }
    if fold {
        cx.app.ui.prepare.panels.set_collapsed(kind, true);
    }
}

fn with_material(ui: &mut Ui, cx: &mut FrameCx<'_>, snap: &Snapshot, m: &MaterialProfile) {
    let ladder = ladder(cx.app, snap, m);
    let now = Seen {
        doc_id: snap.doc_id,
        step: snap.step().clone(),
        goes: snap.goes.clone(),
        material: m.clone(),
        setting: snap.setting.clone(),
        suggestion: snap.suggestion.clone(),
        ladder,
    };
    let card = &mut cx.app.ui.cut.material_card;
    card.aim.follow(ui.ctx());
    let click = card.presses.begin(ui.ctx());
    let mut asked = Vec::new();
    let mut buttons = Vec::new();
    egui::ScrollArea::vertical()
        .id_salt("flatcraft-material-card")
        .auto_shrink([false, false])
        .show(ui, |ui| {
            blocks::panel_spacing(ui);
            buttons = body(ui, cx.app, snap, m, &now.ladder, &mut asked);
            ui.add_space(metrics::SPACE_8);
        });
    let card = &mut cx.app.ui.cut.material_card;
    let same = card.aim.at_press() == Some(&now);
    let spots = buttons.into_iter().map(|id| Spot { id, ask: () });
    card.presses.drew(spots.collect());
    card.aim.showed(now);
    let pressed = click.released.then(|| card.presses.take()).flatten();
    if click.again {
        // The first click counted, and what it changed may have put another
        // button under the pointer.
        return;
    }
    if asked.is_empty() {
        if click.clicked && pressed.is_some() {
            // The button went away or dim under the pointer.
            cx.app.click_missed();
        }
    } else if same && still_there(cx.app, snap) {
        cx.app.click_counts();
        cx.actions.extend(asked);
    } else {
        cx.app.click_missed();
        ui.ctx().request_repaint();
    }
}

/// Whether the session is still what `snap` shows: an agent may have changed
/// it while this frame was drawn.
fn still_there(app: &FlatCraftApp, snap: &Snapshot) -> bool {
    let s = lock(&app.session);
    let doc = s.doc();
    (doc.id(), doc.revision()) == (snap.doc_id, snap.doc_rev)
        && doc.document.active_step() == snap.active_step
        && s.materials_revision() == snap.materials_rev
        && s.goes_to(snap.doc_id) == snap.goes
}

/// Everything under the header. What the buttons ask for goes to `asked`;
/// returns the buttons that can be pressed.
fn body(
    ui: &mut Ui,
    app: &FlatCraftApp,
    snap: &Snapshot,
    m: &MaterialProfile,
    (room, ladder_why): &(TestRoom, Option<String>),
    asked: &mut Vec<Action>,
) -> Vec<egui::Id> {
    let t = &app.tokens;
    let mut buttons = Vec::new();
    name(ui, app, snap, m);
    ui.add_space(metrics::SPACE_8);
    let export = cut_bar::export_reason(snap);
    if let Some(why) = &export {
        blocks::note(ui, why, t.text_dim);
        ui.add_space(metrics::SPACE_4);
    }
    values(ui, snap);
    // An HPGL machine gets no force and no speed of the material: lines that
    // name them would say what is not sent.
    let written = cut_bar::written_with(snap);
    if !written.is_some_and(|p| matches!(p.protocol, Protocol::Hpgl { .. })) {
        buttons = job::material_lines(ui, snap, t, asked);
    }
    // No cut of a pen, of another app or of the Simulator is a good cut of
    // this material on this machine, and none can become one.
    if export.is_none() && snap.step().tool == Tool::Blade && snap.choice.machine.is_some() {
        let (line, card) = match &snap.good_here {
            Some(e) => (good_line(e), good_card(e)),
            None => (NO_GOOD.to_string(), NO_GOOD_CARD.to_string()),
        };
        ui.add_space(metrics::SPACE_8);
        let line = RichText::new(line).color(t.text_dim);
        let r = ui.add(egui::Label::new(line).wrap().selectable(false));
        groups::card(&r, GOOD_TITLE, &card, None, false);
    }
    ui.add_space(metrics::SPACE_4);
    blocks::buttons_line(ui, |ui| {
        let b = text::ladder_button(*room, ladder_why.as_deref());
        let r = ui.add_enabled(b.why.is_none(), egui::Button::new(b.label));
        groups::card(&r, b.label, b.card, b.why, false);
        buttons.extend(r.enabled().then_some(r.id));
        if r.clicked() {
            asked.push(ladder_action(snap, m, *room));
        }
        let label = cut_bar::EDIT_MATERIAL;
        let r = ui.button(label);
        groups::card(
            &r,
            label,
            &cut_bar::edit_material_card(&m.name),
            None,
            false,
        );
        buttons.push(r.id);
        if r.clicked() {
            asked.push(cut_bar::edit_material(m));
        }
    });
    buttons
}

/// The material's name, after the colour of its sheet when the step has one.
fn name(ui: &mut Ui, app: &FlatCraftApp, snap: &Snapshot, m: &MaterialProfile) {
    ui.horizontal(|ui| {
        ui.spacing_mut().item_spacing.x = metrics::SPACE_4;
        if let Some(colour) = snap.step().material_colour {
            super::jobs::panel::swatch(ui, &app.tokens, &Swatch::named(colour));
        }
        let title = RichText::new(&m.name)
            .font(metrics::section_title())
            .color(app.tokens.text);
        let r = ui.add(egui::Label::new(title).wrap().selectable(false));
        groups::card(&r, &m.name, &materials::picker_card(snap), None, false);
    });
}

/// Speed, force, passes and the blade as the job is sent. Nothing where
/// another app sets them.
fn values(ui: &mut Ui, snap: &Snapshot) {
    let Some([speed, force, passes]) = job::values_sent(snap) else {
        return;
    };
    blocks::labels(ui, &["Speed", "Force", "Passes", "Blade"]);
    let written = cut_bar::written_with(snap);
    let rows = [
        (Setting::Speed, "Speed", speed, cut_bar::CutValue::Speed),
        (Setting::Force, "Force", force, cut_bar::CutValue::Force),
    ];
    for (setting, label, value, which) in rows {
        let why = written.and_then(|p| Some((cut_bar::hpgl_reason(p, which)?, p)));
        let card = why
            .as_ref()
            .map_or(setting.card(), |(_, p)| cut_bar::hpgl_card(p));
        let why = why.as_ref().map(|(why, _)| why.as_str());
        blocks::data_row(ui, label, card, &value, why);
    }
    let card = match snap.step().tool {
        Tool::Pen => PEN_ONE_PASS,
        Tool::Blade => Setting::Passes.card(),
    };
    blocks::data_row(ui, "Passes", card, &passes, None);
    if let Some(blade) = cut_bar::blade_text(snap) {
        let (card, why) = (cut_bar::blade_card(snap), cut_bar::blade_why(snap));
        blocks::data_row(ui, "Blade", card, &blade, why);
    }
}
