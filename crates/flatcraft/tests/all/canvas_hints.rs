//! The hints on the canvas read on any mat in both themes, and stay whole
//! inside it.

use crate::common;
use common::*;

use egui::{Color32, Rect, Shape};
use flatcraft::ui::prepare::{PrepareState, Snapshot, snapshot};
use flatcraft::ui::theme::Tokens;
use flatcraft::ui::{auto_group, bridge_tool, handwriting, shape_tool, simulate, text_edit};
use flatcraft_core::basic_shape::BasicKind;
use flatcraft_core::colour::contrast_ratio;
use flatcraft_engine::prefs::Theme;

type Start = fn(&mut PrepareState, &Snapshot, u64);

/// Every tool that says on the canvas what to do, with what it says.
fn tools() -> Vec<(String, Start)> {
    vec![
        (text_edit::TEXT_HINT.into(), |st, _, _| {
            text_edit::start_tool(st);
        }),
        (handwriting::tool::HINT.into(), |st, _, _| {
            handwriting::tool::start(st);
        }),
        (bridge_tool::HINT.into(), |st, _, _| bridge_tool::start(st)),
        (shape_tool::hint(BasicKind::Star), |st, snap, _| {
            shape_tool::start(st, snap, BasicKind::Star, &mut Vec::new());
        }),
        (auto_group::FRAME_PROMPT.into(), |st, snap, id| {
            st.frame_tool = auto_group::start(snap, &[id]);
        }),
        (auto_group::COPY_FRAME_PROMPT.into(), |st, snap, id| {
            st.frame_tool = auto_group::start_copies(snap, &[id]);
        }),
    ]
}

fn rgb(c: Color32) -> [u8; 3] {
    [c.r(), c.g(), c.b()]
}

/// Where the text `text` stands in `shapes`, its ink, and the last solid
/// fill under all of it.
fn ground_of(shapes: &[Shape], text: &str) -> (Rect, Color32, Option<Color32>) {
    let (i, at, ink) = shapes
        .iter()
        .enumerate()
        .find_map(|(i, s)| match s {
            Shape::Text(t) if t.galley.text() == text => {
                let ink = t.galley.job.sections[0].format.color;
                Some((i, t.galley.rect.translate(t.pos.to_vec2()), ink))
            }
            _ => None,
        })
        .unwrap_or_else(|| panic!("not shown: {text}"));
    let ground = shapes[..i].iter().rev().find_map(|s| match s {
        Shape::Rect(r) if r.fill.is_opaque() && r.rect.contains_rect(at) => Some(r.fill),
        _ => None,
    });
    (at, ink, ground)
}

/// Every hint has 4.5:1 against what lies under it, in both themes, and
/// is whole inside the canvas, also in a narrow window.
#[test]
fn every_tool_hint_reads_and_is_whole() {
    for theme in [Theme::Dark, Theme::Light] {
        for width in [900.0, 1440.0] {
            let dir = tempfile::tempdir().unwrap();
            let s = session(&dir);
            let id = import_square(&s);
            s.lock().unwrap().prefs.theme = theme;
            let mut h = harness_sized(&dir, s, [width, 900.0], 8, |a| a);
            to_layout(&mut h);
            h.run_plan();
            // The mat fills the canvas, as when someone zooms in.
            let canvas = app(&h).ui.prepare.canvas_rect;
            for (text, start) in tools() {
                let ctx = h.ctx.clone();
                let snap = snapshot(app_mut(&mut h), &ctx);
                let st = &mut app_mut(&mut h).ui.prepare;
                st.frame_tool = None;
                st.view.px_per_mm = 8.0;
                st.view.offset = canvas.min.to_vec2() - egui::vec2(400.0, 400.0);
                start(st, &snap, id);
                h.step();
                h.step();
                let (at, ink, ground) = ground_of(&painted(&h), &text);
                let ground = ground.unwrap_or_else(|| panic!("no ground: {text}"));
                let ratio = contrast_ratio(rgb(ink), rgb(ground));
                assert!(ratio >= 4.5, "{theme:?} {width}: {ratio:.2} for {text}");
                assert!(
                    canvas.contains_rect(at),
                    "{theme:?} {width}: {at:?} leaves {canvas:?}: {text}"
                );
            }
        }
    }
}

/// The notes of the simulation stand on the same ground.
#[test]
fn the_notes_of_the_simulation_read() {
    for t in [Tokens::dark(), Tokens::light()] {
        let ctx = egui::Context::default();
        flatcraft::ui::fonts::install(&ctx);
        let mut out = ctx.run_ui(egui::RawInput::default(), |ui| {
            let rect = Rect::from_min_size(egui::Pos2::ZERO, egui::vec2(600.0, 400.0));
            simulate::canvas_note(ui.painter(), rect, simulate::FIRMWARE_CANVAS, &t);
        });
        out.textures_delta.clear();
        let shapes: Vec<Shape> = out.shapes.into_iter().map(|c| c.shape).collect();
        let (_, ink, ground) = ground_of(&shapes, simulate::FIRMWARE_CANVAS);
        let ratio = contrast_ratio(rgb(ink), rgb(ground.expect("a ground")));
        assert!(ratio >= 4.5, "{ratio:.2}");
    }
}
