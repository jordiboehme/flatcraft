//! The Test pattern section of the object inspector: one test pattern
//! selected on its own gets it first, above Cut. It holds the presets,
//! the width and the height of the pattern's page, and one switch per
//! test (with the force ladder's values under its switch). Every change
//! is one `object.set_test_pattern`, so one step to undo.

use std::borrow::Cow;

use egui::Ui;
use flatcraft_core::numexpr::{Field, Kind};
use flatcraft_core::test_pattern::{LADDER_AVAILABLE, Ladder, PatternTest, Preset, TestPattern};
use flatcraft_device::{PlotterProfile, Protocol};
use flatcraft_engine::jobs::check::LADDER_EXPORT_LINE;
use flatcraft_engine::patterns::{self, Corners, OPEN_HEIGHT_MM, corners};
use serde_json::{Value, json};

use super::super::calc::{self, Number};
use super::super::prepare::{ObjView, Snapshot};
use super::super::{Action, groups, tools};
use super::blocks;

/// The largest width or height a field takes: the most
/// `object.set_test_pattern` accepts (a pattern on a long roll).
const MAX_SIDE_MM: f64 = OPEN_HEIGHT_MM;

/// The section's id (its open state is remembered under it).
pub const TEST_PATTERN: &str = "object.test_pattern";

/// The section's title. Troubleshoot names it, so it stays as it is.
pub const TITLE: &str = "Test pattern";

/// The accessible name of the section's header: the object itself is
/// named "Test pattern" in the Objects panel.
pub const NAME: &str = "Test pattern section";

/// The section's hover card.
pub const SECTION_CARD: &str = "The tests this pattern holds and the piece of material it needs.\nSwitch tests on or off; the numbers stay the same, so the guide still matches. Drag the side handles on the canvas, or type a width or a height, to fit a leftover piece.";

/// Why the ladder's fields are dimmed while its switch is off.
pub const LADDER_OFF: &str =
    "Switch on the force ladder first. These values only shape its squares.";

/// Why the last test that is on cannot be switched off.
pub const LAST_TEST: &str = flatcraft_engine::commands::object::NO_TESTS_LEFT;

/// The card of the Presets row.
pub const PRESETS_CARD: &str = "Ready-made sets of tests. The set that matches the switches below is marked.\nSwitch a single test on or off and none is, until the switches match a set again.";

/// The cards of the Width and Height rows, before the smallest value.
pub const WIDTH_CARD: &str = "How wide the pattern is, its border included.\nType the width of your piece: the tests rearrange to use the least material, and the height follows.";
pub const HEIGHT_CARD: &str = "How tall the pattern is, its border included.\nType the height of your piece: the tests rearrange into the narrowest pattern that fits, and the width follows.";

/// The cards of the force ladder's rows.
pub const START_FORCE_CARD: &str =
    "The force of the first, lightest square. Each next square is cut one Step harder.";
pub const STEP_CARD: &str =
    "How much harder each square is cut than the one before it, from 1 to 10.";
pub const SQUARES_CARD: &str = "How many squares the ladder has, from 2 to 7. The hardest one must stay inside your plotter's force range.";
pub const FORCES_CARD: &str = "The force each square is cut at, from the first to the last.\nPeel them one by one and pick the lowest force that cut cleanly. FlatCraft does not pick for you.";

/// The labels of the section's rows (the switches carry their own).
const LABELS: [&str; 7] = [
    "Presets",
    "Width",
    "Height",
    "Start force",
    "Step",
    "Squares",
    "Forces",
];

/// The force ladder's card line on an HPGL machine: each run is its own
/// file, and the force is set on the cutter.
pub const LADDER_HPGL_LINE: &str = "This machine writes one HPGL file per square, named with its force. Set that force on your cutter before you cut each file.";
/// The force ladder's card line on an HPGL cutter over USB: each run is
/// its own job, and the force is set on the cutter's panel.
pub const LADDER_HPGL_USB_LINE: &str = "This cutter gets one job per square, named with its force. Set that force on the cutter's panel before you start each one.";

/// The force ladder's card line on the HPGL machine `p`: a file
/// ([`LADDER_HPGL_LINE`]) or a cutter over USB ([`LADDER_HPGL_USB_LINE`]).
pub fn ladder_hpgl_line(p: &PlotterProfile) -> &'static str {
    if p.is_send_only() {
        LADDER_HPGL_USB_LINE
    } else {
        LADDER_HPGL_LINE
    }
}

/// The hover card of the switch of `t`: what it shows and when to use it.
pub fn test_card(t: PatternTest) -> &'static str {
    match t {
        PatternTest::Peel => {
            "Shows if the blade cuts through the material but not the backing. Use it before every job with a new material or blade.\nIt is two 20 mm squares, one with a triangle inside, one with a circle."
        }
        PatternTest::Offset => {
            "A square, a circle and a star. Shows if the corners are sharp and the cuts close.\nRounded corners, little horns or a small circle whose start and end do not meet mean the blade offset is off; a gap where a cut ends means more overcut. Use it with a new blade or after you changed the offset."
        }
        PatternTest::Details => {
            "Slits, bars, tiny islands and small letters. Shows the smallest detail your blade and material survive.\nUse it before a design with fine text or thin lines."
        }
        PatternTest::Mirror => {
            "An F that should read normally. Shows at once if the cut comes out mirrored or turned.\nUse it with a new plotter or after you changed the mirror settings."
        }
        PatternTest::RulerX => {
            "A 100 mm ruler across the mat, the way the blade holder moves. Measure it to check the plotter's scale x.\nUse it with a new plotter or when parts come out the wrong size."
        }
        PatternTest::RulerY => {
            "A 100 mm ruler in the direction the mat moves. Measure it to check scale y.\nIt is 100 mm tall, so leave it off on short pieces unless sizes along the feed look wrong."
        }
        PatternTest::Tips => {
            "V tips from 15 to 170 degrees. Shows if points tear, drag or come out blunt.\nUse it before designs with sharp corners, like stars or lettering."
        }
        PatternTest::OvercutPair => {
            "Two 25 mm squares: the left one is cut without overcut, the right one with your material's overcut.\nOvercut means the blade cuts a little past the start, so the cut closes. Use it when pieces hang on at one corner."
        }
        PatternTest::Circles => {
            "Circles from 1 to 50 mm across. Shows the smallest round hole you can cut. Use it before designs with small dots or holes."
        }
        PatternTest::SCurve => {
            "One smooth S. Shows wobbles or flat spots on curves. Use it when curves look rough."
        }
        PatternTest::ForceLadder => {
            "Small squares, each cut at its own force. Peel them and pick the lowest force that cut cleanly. FlatCraft does not pick for you."
        }
    }
}

/// The card of "Offset and closure" on a plotter that corrects the corners
/// itself.
pub const OFFSET_FIRMWARE: &str = "A square, a circle and a star. Shows if the corners are sharp and the cuts close.\nRounded corners, little horns or a small circle that does not close: change the FC value in the preset, because your plotter corrects the corners itself. A gap where a cut ends means more overcut.";
/// The same with Knife compensation off.
pub const OFFSET_NOBODY: &str = "A square, a circle and a star. Shows if the corners are sharp and the cuts close.\nRounded corners, little horns or a small circle that does not close: pick another Knife compensation in the preset (who corrects the corners, FlatCraft or the plotter). FlatCraft does not steer the blade here. A gap where a cut ends means more overcut.";
/// The same for an export.
pub const OFFSET_OTHER_APP: &str = "A square, a circle and a star. Shows if the corners are sharp and the cuts close.\nThe app of your cutter steers the blade, so the blade offset in FlatCraft changes nothing.";

/// The hover card of the preset `p`.
pub fn preset_card(p: Preset) -> &'static str {
    match p {
        Preset::PeelTest => {
            "Only the peel test: two squares that tell you if the blade cuts through but not the backing.\nThe smallest test, for a scrap or the corner of your sheet. Small but mighty, like Yoda."
        }
        Preset::QuickCheck => {
            "The usual check before a job, like a sound check before the gig.\nIt has the peel test, offset and closure, small details, the F, the ruler across and the sharp tips."
        }
        Preset::Everything => {
            "Every test, for a new machine or a new blade. It takes the most material, so use it once and keep the results."
        }
        Preset::ForceOnly => {
            "Only what tells you the force: the peel test and the force ladder. Small enough for a scrap."
        }
    }
}

/// "20", "20.5": a millimetre value for the summary.
fn short(v: f64) -> String {
    tools::trim_number((v * 10.0).round() / 10.0)
}

/// `v` mm rounded up to 0.1 mm, as the engine names the smallest size:
/// a person who types it gets it.
fn smallest(v: f64) -> String {
    format!("{:.1}", (v * 10.0 - 1e-6).ceil() / 10.0)
}

/// The section's summary: "6 tests · 294.8 x 66.1 mm".
pub fn summary(tests: usize, width: f64, height: f64) -> String {
    let n = if tests == 1 {
        "1 test".to_string()
    } else {
        format!("{tests} tests")
    };
    format!("{n} · {} x {} mm", short(width), short(height))
}

/// The hover card of the switch of `t` for the plotter `plotter`: on an
/// export machine the force ladder's card also says that the force is set
/// per layer in the other app, on an HPGL machine that each square is its
/// own file (or job, over USB) whose force is set on the cutter.
pub fn switch_card(t: PatternTest, plotter: Option<&PlotterProfile>) -> Cow<'static, str> {
    let line = match plotter {
        Some(p) if matches!(p.protocol, Protocol::Export { .. }) => Some(LADDER_EXPORT_LINE),
        Some(p) if matches!(p.protocol, Protocol::Hpgl { .. }) => Some(ladder_hpgl_line(p)),
        _ => None,
    };
    if t == PatternTest::Offset {
        return Cow::Borrowed(match plotter.map(corners) {
            None | Some(Corners::FlatCraft) => test_card(t),
            Some(Corners::Plotter) => OFFSET_FIRMWARE,
            Some(Corners::Nobody) => OFFSET_NOBODY,
            Some(Corners::OtherApp) => OFFSET_OTHER_APP,
        });
    }
    match line {
        Some(line) if t == PatternTest::ForceLadder => Cow::Owned(crate::ui::groups::with_note(
            test_card(t),
            &format!(" {line}"),
        )),
        _ => Cow::Borrowed(test_card(t)),
    }
}

/// Why the switch of `t` is dimmed, or `None` when it can be clicked.
pub fn switch_why(tp: &TestPattern, t: PatternTest) -> Option<&'static str> {
    let on = tp.tests.contains(&t);
    if on && tp.tests.len() == 1 {
        Some(LAST_TEST)
    } else {
        None
    }
}

/// The section, for the test pattern `o` selected on its own.
pub fn section(ui: &mut Ui, snap: &Snapshot, o: &ObjView, actions: &mut Vec<Action>) {
    let Some(tp) = o.test_pattern.as_ref() else {
        return;
    };
    let (w, h) = o.page.map_or((0.0, 0.0), |p| (p.width(), p.height()));
    blocks::section_named(
        ui,
        TEST_PATTERN,
        TITLE,
        NAME,
        SECTION_CARD,
        &summary(tp.tests.len(), w, h),
        true,
        |ui| body(ui, snap, o.id, tp, (w, h), actions),
        None,
    );
}

fn body(
    ui: &mut Ui,
    snap: &Snapshot,
    id: u64,
    tp: &TestPattern,
    (w, h): (f64, f64),
    actions: &mut Vec<Action>,
) {
    let doc_id = snap.doc_id;
    // The fields' edits are kept per document and object: an edit begun
    // on one pattern never lands on another after the selection or the
    // document changed (its field is then not drawn, so the edit ends
    // with nothing sent).
    let key = (doc_id, id);
    let set = |mut params: Value| {
        params["id"] = json!(id);
        Action::run(doc_id, "object.set_test_pattern", params)
    };
    blocks::labels(ui, &LABELS);

    let matching = Preset::matching(&tp.tests, LADDER_AVAILABLE);
    let mut picked = None;
    blocks::actions_row(ui, "Presets", PRESETS_CARD, |ui| {
        for p in Preset::ALL {
            let r = ui.add(egui::Button::selectable(matching == Some(p), p.name()));
            groups::card(&r, p.name(), preset_card(p), None, false);
            if r.clicked() && matching != Some(p) {
                picked = Some(p);
            }
        }
    });
    if let Some(p) = picked {
        actions.push(set(json!({ "preset": p })));
    }

    let f = patterns::frontier(&tp.tests, &tp.ladder);
    let width_card = crate::ui::groups::with_note(
        WIDTH_CARD,
        &format!(
            " The narrowest it can be is {} mm: the widest test that is on, plus the border.",
            smallest(f.min_width())
        ),
    );
    let width_card = calc::with_hint(&width_card, Kind::Length);
    let height_card = crate::ui::groups::with_note(
        HEIGHT_CARD,
        &format!(
            " The lowest it can be is {} mm: all its tests in one row, plus the border.",
            smallest(f.min_height())
        ),
    );
    let height_card = calc::with_hint(&height_card, Kind::Length);
    if let Some(v) = mm_row(ui, "Width", &width_card, (key, "width"), w) {
        actions.push(set(json!({ "width_mm": v })));
    }
    if let Some(v) = mm_row(ui, "Height", &height_card, (key, "height"), h) {
        actions.push(set(json!({ "height_mm": v })));
    }

    for t in PatternTest::ALL {
        let on = tp.tests.contains(&t);
        let why = switch_why(tp, t);
        let card = switch_card(t, snap.plotter.as_ref());
        let r = blocks::switch_row(ui, t.label(), &card, on, why);
        if r.clicked() && why.is_none() {
            let key = if on { "disable" } else { "enable" };
            actions.push(set(json!({ key: [t.key()] })));
        }
        if t == PatternTest::ForceLadder {
            let range = snap.plotter.as_ref().map_or([1, 33], |p| p.force_range);
            if let Some(l) = ladder_rows(ui, key, &tp.ladder, on, range) {
                actions.push(set(json!({
                    "ladder": {
                        "start_force": l.start_force,
                        "step": l.step,
                        "count": l.count,
                    }
                })));
            }
        }
    }
}

/// A row with a millimetre field named `label`, showing `value`; the
/// typed value when it changed.
fn mm_row(
    ui: &mut Ui,
    label: &str,
    card: &str,
    salt: ((u64, u64), &str),
    value: f64,
) -> Option<f64> {
    let mut v = value;
    let mut typed = false;
    blocks::row(ui, label, card, None, |ui| {
        let w = ui.available_width() - unit_width(ui, "mm") - ui.spacing().item_spacing.x;
        let spec = Number::new(Field::length().positive().range(0.0, MAX_SIDE_MM))
            .decimals(0, 2)
            .unit("mm")
            .width(w);
        let (r, t) = calc::number(ui, ("flatcraft-pattern", salt), true, &mut v, &spec);
        typed = t;
        r
    });
    (typed && v != value).then_some(v)
}

/// How wide `unit` is after a field.
fn unit_width(ui: &Ui, unit: &str) -> f32 {
    let font = egui::TextStyle::Body.resolve(ui.style());
    ui.painter()
        .layout_no_wrap(unit.into(), font, egui::Color32::PLACEHOLDER)
        .size()
        .x
        .ceil()
}

/// The force ladder's rows under its switch: Start force, Step, Squares
/// and the forces they give. Dimmed while the ladder is off. Returns the new ladder when a value was typed.
fn ladder_rows(
    ui: &mut Ui,
    key: (u64, u64),
    ladder: &Ladder,
    on: bool,
    range: [u8; 2],
) -> Option<Ladder> {
    let why = (!on).then_some(LADDER_OFF);
    let enabled = why.is_none();
    let mut out = *ladder;
    let mut changed = false;
    let fields: [(&str, &str, &str, &mut u8, [u8; 2]); 3] = [
        (
            "Start force",
            START_FORCE_CARD,
            "start",
            &mut out.start_force,
            range,
        ),
        (
            "Step",
            STEP_CARD,
            "step",
            &mut out.step,
            [*Ladder::STEP.start(), *Ladder::STEP.end()],
        ),
        (
            "Squares",
            SQUARES_CARD,
            "count",
            &mut out.count,
            [*Ladder::COUNT.start(), *Ladder::COUNT.end()],
        ),
    ];
    for (label, card, salt, value, [lo, hi]) in fields {
        blocks::row_dimmed(ui, label, card, why, None, |ui| {
            let spec = Number::new(Field::plain().range(f64::from(lo), f64::from(hi)))
                .width(ui.available_width());
            let (r, typed) = calc::number(
                ui,
                ("flatcraft-pattern-ladder", key, salt),
                enabled,
                value,
                &spec,
            );
            changed |= typed;
            r
        });
    }
    let forces: Vec<String> = ladder.forces().iter().map(u8::to_string).collect();
    blocks::data_row(ui, "Forces", FORCES_CARD, &forces.join(", "), why);
    (changed && out != *ladder).then_some(out)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_ladder_card_on_an_hpgl_cutter_over_usb_names_one_job_per_square() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        let jinka = profiles.plotter("jinka-xl-pro-721").unwrap();
        let card = switch_card(PatternTest::ForceLadder, Some(&jinka));
        let card = crate::ui::groups::full(&card);
        assert!(card.ends_with(LADDER_HPGL_USB_LINE), "{card}");
        assert!(!card.contains("file"), "{card}");
        assert!(!LADDER_HPGL_USB_LINE.contains('\u{2014}'));
    }

    #[test]
    fn the_ladder_card_on_an_hpgl_machine_names_one_file_per_square() {
        let dir = tempfile::tempdir().unwrap();
        let profiles = flatcraft_device::ProfileStore::load(dir.path()).unwrap();
        let hpgl = profiles.plotter("file-output-hpgl").unwrap();
        let knife = profiles.plotter("silhouette-cameo-2").unwrap();
        let card = switch_card(PatternTest::ForceLadder, Some(&hpgl));
        let card = crate::ui::groups::full(&card);
        assert!(card.ends_with(LADDER_HPGL_LINE), "{card}");
        assert!(!card.contains(LADDER_EXPORT_LINE), "{card}");
        assert_eq!(
            switch_card(PatternTest::ForceLadder, Some(&knife)),
            test_card(PatternTest::ForceLadder)
        );
        assert_eq!(
            switch_card(PatternTest::Peel, Some(&hpgl)),
            test_card(PatternTest::Peel)
        );
        assert!(!LADDER_HPGL_LINE.contains('\u{2014}'));
    }
}
