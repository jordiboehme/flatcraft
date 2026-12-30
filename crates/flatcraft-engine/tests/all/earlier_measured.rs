//! What the check against the earlier cuts measures while a design changes: only
//! what changed. It is counted, never timed. What is kept says the same as what
//! is measured anew.

use std::sync::Arc;

use flatcraft_core::document::ObjectId;
use flatcraft_engine::by_shape::Looked;
use flatcraft_engine::cutgeom::boxes_measured_here;
use flatcraft_engine::earlier;
use flatcraft_engine::session::Origin;
use kurbo::{Point, Rect};
use serde_json::{Value, json};

use crate::by_shape::{all, cut_cee, design, drawing};
use crate::by_shape_groups::{frame, group};
use crate::cut_list_sheet::Shop;
use crate::earlier::{key, tick};
use crate::earlier_place::read;
use crate::shape_pack::Rng;

/// What `change` measured: boxes, outlines, and outlines held against the
/// earlier cuts.
fn measured(shop: &mut Shop, change: impl FnOnce(&mut Shop)) -> [usize; 3] {
    read(&mut shop.s);
    let look = |shop: &Shop| (boxes_measured_here(), shop.s.earlier_work());
    let (boxes, was) = look(shop);
    change(shop);
    let (now, Looked { outlines, compared }) = look(shop);
    [
        now - boxes,
        outlines - was.outlines,
        compared - was.compared,
    ]
}

/// `n` small objects in the box of a large "C" that is cut already, each with a
/// shape of its own.
fn many(n: usize) -> (Shop, Vec<u64>) {
    let mut shop = cut_cee(1.0);
    let first = shop.shape("s", [10.0, 10.0, 3.0, 3.0], "M0 0H3V1H1V3H0Z");
    let doc = &mut shop.s.doc_mut().document;
    let like = doc.get(ObjectId(first)).unwrap().clone();
    for k in 1..n {
        let mut o = like.clone();
        o.id = ObjectId(doc.next_id);
        doc.next_id += 1;
        o.geometry = Arc::new(like.geometry.to_vec());
        let (x, y) = ((k % 50) as f64, (k / 50) as f64);
        o.transform.center_mm = Point::new(12.0 + 5.0 * x, 12.0 + 5.0 * y);
        doc.objects.push(o);
    }
    let ids = all(&shop);
    assert_eq!(ids.len(), n);
    (shop, ids)
}

#[test]
fn only_what_changed_is_measured_again() {
    const N: usize = 700;
    let (mut shop, ids) = many(N);
    let one = json!([ids[70]]);
    let by = |ids: &Value| json!({ "ids": ids, "dx_mm": 0.5, "dy_mm": 0.0 });
    let run = |id: &'static str, params: Value| {
        move |shop: &mut Shop| {
            shop.run(id, params);
        }
    };
    let [_, outlines, compared] = measured(&mut shop, run("object.move", by(&one)));
    assert_eq!([outlines, compared], [N, N], "the first time");
    let took = measured(&mut shop, run("object.move", by(&one)));
    assert_eq!(took, [0, 0, 1], "moved");
    let larger = json!({ "ids": one, "factor": 1.2 });
    let took = measured(&mut shop, run("object.scale", larger));
    assert_eq!(took, [1, 1, 1], "scaled");
    let options = json!({ "ids": one, "mode": "all_lines" });
    let took = measured(&mut shop, run("object.set_cut_options", options));
    assert!(took[0] <= 1, "{took:?}");
    let took = measured(&mut shop, run("object.move", by(&one)));
    assert!(took[1] <= 1 && took[2] == 1, "cut in another way {took:?}");
    // Back to a place that was looked at.
    shop.run("object.move", by(&one));
    shop.run("edit.undo", json!({}));
    let took = measured(&mut shop, run("object.move", by(&json!([ids[3]]))));
    assert_eq!(took, [0, 0, 1], "after Undo");
    let far = json!({ "ids": ids, "dx_mm": 0.7, "dy_mm": 0.0 });
    let took = measured(&mut shop, run("object.move", far));
    assert_eq!(took, [0, 0, N], "all moved");

    // Another distance and other ticks ask anew, with the outlines there are.
    let sheet = key(&shop.s);
    earlier::set_distance(&mut shop.s, &sheet, 2.0).unwrap();
    let took = measured(&mut shop, run("object.move", by(&one)));
    assert_eq!(took, [0, 0, N], "another distance");
    let jobs = earlier::sheet(&shop.s, &sheet).jobs;
    tick(&mut shop.s, &[]);
    let took = measured(&mut shop, run("object.move", by(&one)));
    assert_eq!(took, [0, 0, 0], "nothing ticked");
    tick(&mut shop.s, &jobs.iter().collect::<Vec<_>>());
    let took = measured(&mut shop, run("object.move", by(&one)));
    assert_eq!(took, [0, 0, 1], "ticked as before");
}

/// A group by shape is checked while it is arranged and in the answer: each of
/// its places is looked at once.
#[test]
fn a_group_by_shape_asks_once() {
    let (mut shop, ids) = many(400);
    let own: Vec<u64> = ids[..8].to_vec();
    let b = frame(Rect::new(60.0, 60.0, 90.0, 90.0));
    let g = group(&mut shop, &own, json!({ "frame": b, "spacing_mm": 1.0 }));
    let set = |mm: f64| json!({ "group_id": g["group_id"], "spacing_mm": mm });
    let change = |mm: f64| {
        let params = set(mm);
        move |shop: &mut Shop| {
            shop.run("group.set_auto_arrange", params);
        }
    };
    measured(&mut shop, change(1.5));
    let [boxes, outlines, compared] = measured(&mut shop, change(2.0));
    // By shape and by boxes, each new place once.
    assert!(compared <= 2 * own.len(), "{compared}");
    assert!(boxes + outlines <= 2 * own.len(), "{boxes} {outlines}");
    let took = measured(&mut shop, change(2.0));
    assert_eq!(took, [0; 3], "the same again");
}

/// One session keeps what it measured, the other forgets it before every step:
/// both answer the same and arrange the same, to the bit.
#[test]
fn what_is_kept_changes_no_result() {
    let (mut near, mut kept) = (0, 0);
    for seed in 0..12 {
        let mut shops = [cut_cee(4.0), cut_cee(4.0)];
        let mut r = Rng(0xE4E7 + seed);
        let shapes: Vec<(String, f64, f64)> = (0..9)
            .map(|_| {
                let k = r.range(10.0, 30.0);
                (
                    drawing(&mut r, k),
                    r.range(20.0, 220.0),
                    r.range(20.0, 220.0),
                )
            })
            .collect();
        for shop in &mut shops {
            for (d, x, y) in &shapes {
                shop.shape("s", [*x, *y, 30.0, 30.0], d);
            }
        }
        let ids = all(&shops[0]);
        assert_eq!(ids, all(&shops[1]));
        let b = frame(Rect::new(30.0, 30.0, 170.0, 200.0));
        let made = shops
            .each_mut()
            .map(|shop| group(shop, &ids[..4], json!({ "frame": b })));
        assert_eq!(made[0], made[1]);
        let g = &made[0]["group_id"];
        for step in 0..24 {
            let one = json!([ids[4 + r.below(5)]]);
            let (a, b) = (r.range(-20.0, 20.0), r.range(-20.0, 20.0));
            let (what, params) = match r.below(11) {
                0 | 1 => ("object.move", json!({ "ids": one, "dx_mm": a, "dy_mm": b })),
                2 => ("object.rotate", json!({ "ids": one, "degrees": 5.0 * a })),
                3 => (
                    "object.scale",
                    json!({ "ids": one, "factor": 1.0 + a / 60.0 }),
                ),
                4 => {
                    let mode = ["all_lines", "object_outlines"][r.below(2)];
                    (
                        "object.set_cut_options",
                        json!({ "ids": one, "mode": mode }),
                    )
                }
                5 => ("edit.undo", json!({})),
                6 => ("edit.redo", json!({})),
                7 => (
                    "group.set_auto_arrange",
                    json!({ "group_id": g, "spacing_mm": 2.0 + a.abs() / 9.0 }),
                ),
                8 => {
                    let how = ["off", "each_group", "layout"][r.below(3)];
                    ("job.set_mirror", json!({ "mirror": how }))
                }
                9 => ("distance", json!(1.0 + a.abs() / 4.0)),
                _ => ("tick", json!(r.below(2) == 1)),
            };
            let done = shops.each_mut().map(|shop| {
                let sheet = key(&shop.s);
                match what {
                    "distance" => {
                        let mm = params.as_f64().unwrap();
                        earlier::set_distance(&mut shop.s, &sheet, mm).unwrap();
                    }
                    "tick" => {
                        let job = earlier::Look::of(&shop.s).unwrap().offers()[0].id.clone();
                        let ids = [&job];
                        let some = params.as_bool().unwrap();
                        tick(&mut shop.s, if some { &ids } else { &[] });
                    }
                    _ => {}
                }
                read(&mut shop.s);
                match what {
                    "distance" | "tick" => {
                        let nothing = json!({ "ids": one, "dx_mm": 0.25, "dy_mm": 0.0 });
                        shop.run("object.move", nothing)
                    }
                    _ => match shop.s.execute(what, params.clone(), Origin::User) {
                        Ok(done) => done,
                        Err(e) => json!(e.to_string()),
                    },
                }
            });
            let at = format!("seed {seed}, step {step}: {what} {params}");
            assert_eq!(done[0], done[1], "{at}");
            assert_eq!(design(&shops[0]), design(&shops[1]), "{at}");
            let now = shops
                .each_ref()
                .map(|shop| earlier::around::found(&shop.s, shop.s.doc()));
            assert_eq!(now[0], now[1], "{at}");
            near += now[0].as_ref().map_or(0, |f| f.too_near.len());
            shops[1].s.forget_outlines();
        }
        kept += shops[0].s.earlier_work().outlines;
    }
    assert!(near > 100, "{near}");
    assert!(kept > 0);
}
