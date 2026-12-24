//! What the window knows of handwriting beside its own section and tool:
//! the reasons of what it cannot do, its row in Objects and its outline.

use crate::common;

use std::sync::Arc;

use common::*;
use flatcraft::ui::context_menu::Item;
use flatcraft::ui::offset_card::Around;
use flatcraft::ui::tools::{self, Act};
use flatcraft::ui::{inside, objects, prepare};
use flatcraft_engine::handwriting::{Handwriter, LineWriter, NO_FILE, NO_SHAPES, Strokes};
use flatcraft_engine::session::Origin;
use serde_json::json;

#[test]
fn the_window_says_why_and_takes_a_ring_for_a_line() {
    let dir = tempfile::tempdir().unwrap();
    let s = session(&dir);
    // A ring: the pen's "o".
    let pen: LineWriter = Arc::new(|_, _, _, _| {
        let mut ring: Vec<[f64; 2]> = (0..24)
            .map(|k| {
                let a = f64::from(k) / 24.0 * std::f64::consts::TAU;
                [0.5 + 0.5 * a.cos(), -0.5 + 0.5 * a.sin()]
            })
            .collect();
        ring.push(ring[0]);
        Ok(Strokes {
            paths: Arc::new(vec![ring]),
            width: 1.0,
            hard_to_read: false,
        })
    });
    s.lock().unwrap().handwriter = Arc::new(Handwriter::made_up("pen", pen));
    let id = s
        .lock()
        .unwrap()
        .execute(
            "object.handwriting",
            json!({ "lines": ["o"], "at": { "x": 50.0, "y": 60.0 } }),
            Origin::User,
        )
        .unwrap()["id"]
        .as_u64()
        .unwrap();
    let mut h = harness(&dir, s.clone(), false);
    to_layout(&mut h);
    wait_for_workers(&mut h);
    let ctx = h.ctx.clone();
    let snap = prepare::snapshot(app_mut(&mut h), &ctx);
    let o = snap.object(id).unwrap();
    assert_eq!(objects::kind_of(o).1, "Handwriting");
    assert_eq!(Around::of(&[o]), Around::Lines);
    assert_eq!(inside::can_enter(&snap, &[id]), Err(NO_SHAPES));
    assert_eq!(
        inside::split_by_colour_why(&snap, &[id]).as_deref(),
        Some(flatcraft_engine::colours::NO_COLOURS)
    );
    let st = &app(&h).ui.prepare;
    for item in [Item::Reload, Item::Reconnect, Item::TraceAgain] {
        assert_eq!(
            flatcraft::ui::inspector::object::item_why(item, &snap, st, &[id]),
            Some(NO_FILE),
            "{item:?}"
        );
    }
    assert_eq!(
        tools::by_act(Act::Reload).blocked_for(&snap, &[id]),
        Some(NO_FILE)
    );
}
