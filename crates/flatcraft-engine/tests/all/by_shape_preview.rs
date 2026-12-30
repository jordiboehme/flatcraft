//! What the window shows of Arrange once by shape before OK
//! (`unlocked::preview_arrange`): nothing moves before it is stored, and what
//! is stored is what was shown.

use std::sync::Arc;

use flatcraft_core::auto_arrange::WhyBoxes;
use flatcraft_core::document::ObjectId;
use flatcraft_engine::auto_group::shapes;
use flatcraft_engine::commands::arrange::STOPPED;
use flatcraft_engine::commands::knife_of;
use flatcraft_engine::earlier::around::Around;
use flatcraft_engine::handwriting::Pace;
use flatcraft_engine::session::{CommandError, Origin};
use flatcraft_engine::unlocked::{self, ArrangePreview, preview_arrange};
use kurbo::Affine;
use serde_json::{Value, json};

use crate::by_shape::{all, bays, bottom, cee, design, keeps, undo};
use crate::by_shape_groups::{FRAME, frame, group};
use crate::cut_list_sheet::Shop;
use crate::earlier::MAT;
use crate::earlier_place::off_lock;

fn params(shop: &Shop) -> Value {
    json!({ "ids": all(shop), "fit": "shapes", "spacing_mm": 2.0, "allow_turning": true })
}

fn preview(shop: &mut Shop, params: Value) -> ArrangePreview {
    let doc = shop.s.doc().id();
    off_lock(shop, |s| preview_arrange(s, doc, params, Arc::default())).unwrap()
}

fn store(shop: &mut Shop, shown: ArrangePreview) -> Option<Value> {
    off_lock(shop, |s| shown.store(s)).unwrap()
}

/// Where every object lies: from its shape about its centre to the mat.
fn lies(shop: &Shop) -> Vec<(u64, Affine)> {
    let objects = shop.s.doc().document.objects.iter();
    let there = |o: &flatcraft_core::document::Object| {
        let t = o.transform;
        let turned = Affine::rotate(t.rotation_deg.to_radians());
        (o.id.0, Affine::translate(t.center_mm.to_vec2()) * turned)
    };
    objects.map(there).collect()
}

#[test]
fn what_is_shown_is_what_is_stored() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    // An object with an angle of its own turns from there.
    let (first, p) = (all(&shop)[0], params(&shop));
    shop.run("object.rotate", json!({ "ids": [first], "degrees": 180.0 }));
    let (was, steps) = (design(&shop), shop.s.doc().undo.undo_len());
    let before = lies(&shop);
    let shown = preview(&mut shop, p.clone());
    assert!(design(&shop) == was);
    assert_eq!(shop.s.doc().undo.undo_len(), steps);
    assert_eq!(shown.reply()["fit_used"], "shapes", "{shown:?}");
    assert_eq!(shown.why_boxes(), None);
    assert_eq!(shown.did_not_fit(), [] as [u64; 0]);

    let (ghosts, reply) = (shown.ghosts().to_vec(), shown.reply().clone());
    let saved = shown.saved().unwrap();
    assert_eq!(store(&mut shop, shown), Some(reply.clone()));
    assert_eq!(shop.s.doc().undo.undo_len(), steps + 1);
    keeps(&shop, 2.0);
    // Every ghost lay where its object lies now, and what moved has one.
    for ((id, now), (_, was)) in lies(&shop).into_iter().zip(before) {
        let own = Affine::rotate(if id == first {
            std::f64::consts::PI
        } else {
            0.0
        });
        let Some((_, ghost)) = ghosts.iter().find(|(g, _)| *g == id) else {
            assert_eq!(now, was, "{id}");
            continue;
        };
        for (a, b) in (*ghost * own).as_coeffs().iter().zip(now.as_coeffs()) {
            assert!((a - b).abs() < 1e-9, "{id}: {ghost:?} {now:?}");
        }
    }
    // It says how much that is of the length by boxes.
    let shorter = reply["shorter_mm"].as_f64().unwrap();
    assert_eq!((saved.shorter_mm, saved.more), (shorter, 0));
    let by_boxes = bottom(&shop) - 5.0 + shorter;
    assert!((saved.by_boxes_mm - by_boxes).abs() < 1e-6, "{saved:?}");
    let part = (100.0 * shorter / by_boxes).round();
    assert_eq!(f64::from(saved.percent()), part);
    assert!(part >= 10.0, "{saved:?}");

    // As the command itself does it.
    let there = design(&shop);
    undo(&mut shop);
    assert!(design(&shop) == was);
    let done = off_lock(&mut shop, |s| {
        unlocked::execute(s, "arrange.auto", p, Origin::User)
    });
    assert_eq!(done.unwrap(), reply);
    assert!(design(&shop) == there);
}

/// A change in between, and nothing of it is stored.
#[test]
fn what_is_old_is_never_stored() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let ids = all(&shop);
    let p = params(&shop);
    let shown = preview(&mut shop, p);
    shop.run("object.move", json!({ "ids": [ids[0]], "dx_mm": 1.0 }));
    let was = design(&shop);
    assert_eq!(store(&mut shop, shown), None);
    assert!(design(&shop) == was);

    // Without objects by name the selection says which.
    shop.run("object.select", json!({ "ids": ids }));
    let mut by_selection = params(&shop);
    by_selection["ids"] = json!([]);
    let shown = preview(&mut shop, by_selection);
    shop.run("object.select", json!({ "ids": [ids[0]] }));
    assert_eq!(store(&mut shop, shown), None);
    assert!(design(&shop) == was);

    // The ticks of the earlier cuts change no design.
    let mut shop = crate::by_shape::cut_cee(5.0);
    bays(&mut shop);
    let (was, p) = (design(&shop), params(&shop));
    let shown = preview(&mut shop, p);
    crate::earlier::tick(&mut shop.s, &[]);
    assert_eq!(store(&mut shop, shown), None);
    assert!(design(&shop) == was);
}

#[test]
fn a_stopped_one_says_so() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let (was, p) = (design(&shop), params(&shop));
    let pace = Arc::new(Pace::new());
    pace.stop();
    let doc = shop.s.doc().id();
    match off_lock(&mut shop, |s| preview_arrange(s, doc, p, pace)) {
        Err(CommandError::Refused(why)) => assert_eq!(why, STOPPED),
        other => panic!("{other:?}"),
    }
    assert!(design(&shop) == was);
}

/// Squares are as good by boxes. That is said, and it can be stored too.
#[test]
fn boxes_that_win_are_said() {
    let mut shop = Shop::new(MAT);
    for n in 0..4 {
        shop.rect("r", [20.0 + 50.0 * f64::from(n), 80.0, 40.0, 30.0]);
    }
    let p = params(&shop);
    let shown = preview(&mut shop, p);
    assert_eq!(shown.why_boxes(), Some(WhyBoxes::NotBetter));
    assert_eq!(shown.saved(), None);
    assert!(!shown.ghosts().is_empty());
    assert!(store(&mut shop, shown).is_some());
    keeps(&shop, 2.0);
}

/// A group says what it saves as it lies.
#[test]
fn a_group_says_what_it_saves() {
    let mut shop = Shop::new(MAT);
    bays(&mut shop);
    let ids = all(&shop);
    let saved = |shop: &Shop, g: &Value| {
        let id = ObjectId(g["group_id"].as_u64().unwrap());
        let doc = &shop.s.doc().document;
        shapes::saved(doc, id, knife_of(&shop.s), &Around::default())
    };
    let g = group(&mut shop, &ids, json!({ "frame": frame(FRAME) }));
    let own = saved(&shop, &g).unwrap();
    let shorter = g["shorter_mm"].as_f64().unwrap();
    // The group counts on its grid.
    let there = bottom(&shop);
    let back = json!({ "group_id": g["group_id"], "fit": "boxes" });
    shop.run("group.set_auto_arrange", back);
    let by_boxes = bottom(&shop) - FRAME.y0;
    assert!(
        (own.by_boxes_mm - by_boxes).abs() < 0.1,
        "{own:?} {by_boxes}"
    );
    assert!(
        (own.shorter_mm - shorter).abs() < 0.1,
        "{own:?} {there} {shorter}"
    );
    assert!(own.percent() > 5, "{own:?}");
    assert_eq!(saved(&shop, &g), None);
    undo(&mut shop);
    undo(&mut shop);

    // A frame that is short by boxes: more of them fit.
    for _ in 0..3 {
        shop.shape("c", [6.0, 6.0, 80.0, 60.0], &cee(80.0, 60.0, 8.0));
    }
    let ids = all(&shop);
    let short = kurbo::Rect::new(10.0, 10.0, 290.0, 150.0);
    let g = group(&mut shop, &ids, json!({ "frame": frame(short) }));
    let own = saved(&shop, &g).unwrap();
    assert_eq!(json!(own.more), g["more_placed"], "{g}");
    assert!(own.more > 0 && own.shorter_mm == 0.0, "{own:?}");
}
