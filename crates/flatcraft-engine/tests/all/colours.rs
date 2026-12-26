//! The colours of a design and the steps they would go into
//! (`flatcraft_engine::colours`). Nothing here changes a document.

use crate::common;

use common::{dirs, import_svg, run, session, text_session};
use flatcraft_core::colour::{difference, name, parse_hex, same};
use flatcraft_core::document::{Document, ObjectId, Source, StepId, Tool};
use flatcraft_core::geometry::{CutPath, FillRule, Paint};
use flatcraft_engine::colours::{
    FOLLOWED, IN_GROUP, MAX_COLOURS, MIXED, NO_COLOURS, NO_ROOM, ONE_COLOUR, ONLY_MIXED, Place,
    SEVERAL_STEPS, SplitPlan, TOO_MANY_COLOURS, labels, leaders, plan, why_not,
};
use flatcraft_engine::commands::shapes::no_lines;
use flatcraft_engine::session::Session;
use serde_json::json;

fn rgb(hex: &str) -> [u8; 3] {
    parse_hex(&format!("#{hex}")).unwrap()
}

/// An SVG of 20 mm squares side by side, one per fill of `fills`: a colour
/// like "FF0000", or "g1" and "g2" for one of two gradients.
fn squares(fills: &[&str]) -> String {
    let w = fills.len() * 25;
    let mut svg = format!(
        r##"<svg xmlns="http://www.w3.org/2000/svg" width="{w}mm" height="20mm" viewBox="0 0 {w} 20"><linearGradient id="g1"><stop offset="0" stop-color="#ff0000"/><stop offset="1" stop-color="#0000ff"/></linearGradient><linearGradient id="g2"><stop offset="0" stop-color="#00ff00"/><stop offset="1" stop-color="#000000"/></linearGradient>"##
    );
    for (k, fill) in fills.iter().enumerate() {
        let x = k * 25;
        let fill = if fill.starts_with('g') {
            format!("url(#{fill})")
        } else {
            format!("#{fill}")
        };
        svg.push_str(&format!(r#"<path d="M{x} 0h20v20h-20Z" fill="{fill}"/>"#));
    }
    svg.push_str("</svg>");
    svg
}

fn design(s: &mut Session, fills: &[&str]) -> ObjectId {
    ObjectId(import_svg(s, "flower", &squares(fills)))
}

fn doc(s: &Session) -> &Document {
    &s.doc().document
}

fn planned(s: &Session, ids: &[ObjectId]) -> SplitPlan {
    plan(doc(s), ids).unwrap_or_else(|e| panic!("{ids:?}: {e}"))
}

fn refused(s: &Session, ids: &[ObjectId]) -> String {
    match plan(doc(s), ids) {
        Err(why) => why,
        Ok(_) => panic!("{ids:?}: expected a refusal"),
    }
}

/// The colour and the number of paths of each part.
fn found(p: &SplitPlan) -> Vec<(Option<[u8; 3]>, usize)> {
    p.parts
        .iter()
        .map(|(c, _)| (c.colour, c.paths.len()))
        .collect()
}

fn places(p: &SplitPlan) -> Vec<Place> {
    p.parts.iter().map(|(_, place)| *place).collect()
}

/// Adds a step with the material colour `hex` and returns its id.
fn step(s: &mut Session, hex: &str) -> StepId {
    let r = run(
        s,
        "steps.add",
        json!({ "material_colour": format!("#{hex}") }),
    );
    StepId(r["id"].as_u64().unwrap() as u32)
}

const TWELVE: [&str; 12] = [
    "FF0000", "D40000", "FF8000", "FFFF00", "00A000", "006400", "0000FF", "000080", "800080",
    "FF69B4", "8B4513", "808080",
];

#[test]
fn colours_come_in_the_order_of_the_file() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["FFFF00", "FF0000", "FF0000", "0000FF"]);
    let before = json!(doc(&s));
    let p = planned(&s, &[id]);
    assert_eq!(p.own, StepId(1));
    assert_eq!(p.found, 3);
    assert_eq!(
        found(&p),
        [
            (Some(rgb("FFFF00")), 1),
            (Some(rgb("FF0000")), 2),
            (Some(rgb("0000FF")), 1)
        ]
    );
    assert_eq!(p.parts[1].0.paths, [(id, 1), (id, 2)]);
    assert_eq!(places(&p), [Place::Own, Place::New, Place::New]);
    assert!(p.skipped.is_empty());
    assert_eq!(json!(doc(&s)), before, "a plan changes nothing");
}

/// Two objects come in the order of the drawing, however they are given.
#[test]
fn several_objects_share_their_colours_in_drawing_order() {
    let d = dirs();
    let mut s = session(&d);
    let a = design(&mut s, &["FF0000", "0000FF"]);
    let b = design(&mut s, &["FFFF00", "FF0000"]);
    let p = planned(&s, &[b, a, b]);
    assert_eq!(
        found(&p),
        [
            (Some(rgb("FF0000")), 2),
            (Some(rgb("0000FF")), 1),
            (Some(rgb("FFFF00")), 1)
        ]
    );
    assert_eq!(p.parts[0].0.paths, [(a, 0), (b, 1)]);
}

#[test]
fn lookalikes_are_one_colour() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["FF0000", "ED1C24", "0000FF"]);
    let two = [Some(rgb("FF0000")), Some(rgb("0000FF"))];
    assert_eq!(
        found(&planned(&s, &[id])),
        [(two[0], 2), (two[1], 1)],
        "the first one gives the colour"
    );
    assert_eq!(leaders(&doc(&s).get(id).unwrap().geometry).unwrap(), two);
}

/// Each colour is compared with the first one of a group, never with one
/// that joined it: a row of steps does not become one colour.
#[test]
fn a_chain_of_lookalikes_is_not_one_colour() {
    let reds: Vec<[u8; 3]> = (0..=255).rev().map(|r| [r, 0, 0]).collect();
    let d = dirs();
    let mut s = session(&d);
    let hex: Vec<String> = reds
        .iter()
        .map(|c| flatcraft_core::colour::to_hex(*c)[1..].to_string())
        .collect();
    let hex: Vec<&str> = hex.iter().map(String::as_str).collect();
    let id = design(&mut s, &hex);
    assert!(reds.windows(2).all(|w| same(w[0], w[1])));
    let geometry = &doc(&s).get(id).unwrap().geometry;
    let groups = leaders(geometry).unwrap();
    assert!(groups.len() > 1);
    for (i, a) in groups.iter().enumerate() {
        for b in &groups[..i] {
            assert!(!same(a.unwrap(), b.unwrap()), "{a:?} {b:?}");
        }
    }
}

#[test]
fn gradients_are_one_group() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["g1", "FF0000", "g2"]);
    let p = planned(&s, &[id]);
    assert_eq!(found(&p), [(None, 2), (Some(rgb("FF0000")), 1)]);
    let id = design(&mut s, &["g1", "g2"]);
    assert_eq!(refused(&s, &[id]), ONLY_MIXED);
    assert_eq!(
        ONLY_MIXED,
        "This design has only gradients and patterns, so there is nothing to split."
    );
}

#[test]
fn an_existing_step_takes_its_colour() {
    let d = dirs();
    let mut s = session(&d);
    let red = step(&mut s, "FF0000");
    let blue = step(&mut s, "2563C9");
    let id = design(&mut s, &["FF0000", "0000FF"]);
    assert!(!same(rgb("2563C9"), rgb("0000FF")));
    assert_eq!(name(rgb("2563C9")), name(rgb("0000FF")));
    assert_eq!(
        places(&planned(&s, &[id])),
        [Place::Step(red), Place::Step(blue)]
    );

    // Another material, or a pen: not the sheet this colour is cut from.
    let was = doc(&s).job.step(red).unwrap().clone();
    s.doc_mut().document.job.step_mut(red).unwrap().material_id = "another".into();
    assert_eq!(places(&planned(&s, &[id])), [Place::Own, Place::Step(blue)]);
    *s.doc_mut().document.job.step_mut(red).unwrap() = was;
    s.doc_mut().document.job.step_mut(red).unwrap().tool = Tool::Pen;
    assert_eq!(places(&planned(&s, &[id])), [Place::Own, Place::Step(blue)]);
}

#[test]
fn the_mixed_step_is_used_again() {
    let d = dirs();
    let mut s = session(&d);
    let mixed = run(&mut s, "steps.add", json!({ "name": MIXED }))["id"]
        .as_u64()
        .unwrap();
    let mixed = StepId(mixed as u32);
    let id = design(&mut s, &["g1", "FF0000"]);
    assert_eq!(
        places(&planned(&s, &[id])),
        [Place::Step(mixed), Place::Own]
    );
    // With a sheet of its own it is another step.
    s.doc_mut()
        .document
        .job
        .step_mut(mixed)
        .unwrap()
        .material_colour = Some(rgb("0000FF"));
    assert_eq!(places(&planned(&s, &[id])), [Place::Own, Place::New]);
    // The step the design is in is the mixed one: it is taken once.
    s.doc_mut().document.job.step_mut(StepId(1)).unwrap().name = MIXED.into();
    assert_eq!(
        places(&planned(&s, &[id])),
        [Place::Step(StepId(1)), Place::New]
    );
}

#[test]
fn the_closest_step_wins() {
    assert_eq!(name(rgb("FF0000")), name(rgb("D62828")));
    // In both orders of the steps, so neither the first nor the last fits
    // by chance.
    for hex in [["FF0000", "D62828"], ["D62828", "FF0000"]] {
        let d = dirs();
        let mut s = session(&d);
        let steps = hex.map(|h| step(&mut s, h));
        let of = |h: &str| Place::Step(steps[hex.iter().position(|x| *x == h).unwrap()]);
        let id = design(&mut s, &["D62828", "FF0000"]);
        assert_eq!(
            places(&planned(&s, &[id])),
            [of("D62828"), of("FF0000")],
            "{hex:?}"
        );
    }
}

#[test]
fn the_own_step_is_taken_only_when_free() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["FF0000", "0000FF"]);
    assert_eq!(places(&planned(&s, &[id])), [Place::Own, Place::New]);
    let other = design(&mut s, &["00A000"]);
    assert_eq!(places(&planned(&s, &[id])), [Place::New, Place::New]);
    // Both together: nothing else is in the step.
    assert_eq!(
        places(&planned(&s, &[id, other])),
        [Place::Own, Place::New, Place::New]
    );
    run(&mut s, "object.delete", json!({ "ids": [other.0] }));
    s.doc_mut().document.job.steps[0].material_colour = Some(rgb("00A000"));
    assert_eq!(places(&planned(&s, &[id])), [Place::New, Place::New]);
    // Its own colour is in the design: that part stays.
    s.doc_mut().document.job.steps[0].material_colour = Some(rgb("0000FF"));
    assert_eq!(
        places(&planned(&s, &[id])),
        [Place::New, Place::Step(StepId(1))]
    );
}

#[test]
fn colours_join_until_they_fit() {
    let (red, crimson) = (rgb("FF0000"), rgb("D40000"));
    let gap = difference(red, crimson);
    assert!((gap - 9.31).abs() < 0.01, "{gap}");
    for (i, a) in TWELVE.iter().enumerate() {
        for b in &TWELVE[..i] {
            assert!(difference(rgb(a), rgb(b)) >= gap, "{a} {b}");
        }
    }
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &TWELVE);
    let p = planned(&s, &[id]);
    assert_eq!(p.found, 12);
    assert_eq!(p.parts.len(), 9);
    assert_eq!(p.parts[0].0.colour, Some(red), "the earlier one on a tie");
    assert_eq!(p.parts[0].0.paths, [(id, 0), (id, 1)]);
    assert_eq!(places(&p)[0], Place::Own);
    assert!(places(&p)[1..].iter().all(|p| *p == Place::New));
    let mut all: Vec<(ObjectId, usize)> = p
        .parts
        .iter()
        .flat_map(|(c, _)| c.paths.iter().copied())
        .collect();
    all.sort_unstable();
    let want: Vec<(ObjectId, usize)> = (0..12).map(|i| (id, i)).collect();
    assert_eq!(all, want, "every path in one part");

    // The one with more paths gives the colour, the place is the first's.
    let mut fills = TWELVE.to_vec();
    fills.push("D40000");
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &fills);
    let p = planned(&s, &[id]);
    assert_eq!((p.found, p.parts.len()), (12, 9));
    assert_eq!(p.parts[0].0.colour, Some(crimson));
    // Brown is the next closest to this darker red, so it joins, too.
    assert_eq!(p.parts[0].0.paths, [(id, 0), (id, 1), (id, 10), (id, 12)]);
}

/// Nine steps have their colours and the design comes again with a new
/// one: each known colour lands in its own step, also two that are closer
/// to each other than to anything else, and only the new one shares. The
/// step keeps its colour, however many shapes the new one has.
#[test]
fn a_new_colour_shares_a_step_and_the_known_ones_keep_theirs() {
    let d = dirs();
    let mut s = session(&d);
    let known = &TWELVE[..9];
    let id = design(&mut s, known);
    run(&mut s, "object.split_by_colour", json!({ "ids": [id.0] }));
    run(&mut s, "object.delete", json!({}));
    let steps: Vec<Place> = doc(&s)
        .job
        .steps
        .iter()
        .map(|s| Place::Step(s.id))
        .collect();
    assert_eq!(steps.len(), 9);

    let mut fills = known.to_vec();
    fills.extend(["FF69B4"; 3]);
    let id = design(&mut s, &fills);
    let p = planned(&s, &[id]);
    assert_eq!((p.found, p.parts.len()), (10, 9));
    assert_eq!(places(&p), steps);
    let nearest = (0..9)
        .min_by(|a, b| {
            let d = |k: usize| difference(rgb(known[k]), rgb("FF69B4"));
            d(*a).total_cmp(&d(*b))
        })
        .unwrap();
    for (k, hex) in known.iter().enumerate() {
        let paths = if k == nearest { 4 } else { 1 };
        assert_eq!(found(&p)[k], (Some(rgb(hex)), paths), "{hex}");
    }
}

/// Two known colours that are the closest pair do not join, so two parts
/// are left where joining them would have ended in no room.
#[test]
fn known_colours_leave_room_for_a_split() {
    let d = dirs();
    let mut s = session(&d);
    let red = step(&mut s, "FF0000");
    let crimson = step(&mut s, "D40000");
    design(&mut s, &["808080"]);
    for _ in 0..6 {
        run(&mut s, "steps.add", json!({}));
    }
    assert_eq!(doc(&s).job.steps.len(), 9);
    let id = design(&mut s, &["FF0000", "D40000", "00A000"]);
    let p = planned(&s, &[id]);
    assert_eq!(p.found, 3);
    let mut to = places(&p);
    to.sort_by_key(|p| *p != Place::Step(red));
    assert_eq!(to, [Place::Step(red), Place::Step(crimson)]);
    assert_eq!(p.parts.iter().map(|(c, _)| c.paths.len()).sum::<usize>(), 3);

    // Every colour has its step and only the gradients have none: joining
    // colours would make no place for them.
    let id = design(&mut s, &["FF0000", "D40000", "g1"]);
    assert_eq!(refused(&s, &[id]), NO_ROOM);
}

/// Gradients never join a colour, so they need a place of their own.
#[test]
fn gradients_join_no_colour() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["g1", "FF0000", "D40000", "0000FF"]);
    for _ in 0..7 {
        run(&mut s, "steps.add", json!({}));
    }
    let p = planned(&s, &[id]);
    assert_eq!(p.found, 4);
    assert_eq!(p.parts.len(), 2);
    assert_eq!(found(&p)[0], (None, 1));
    assert_eq!(p.parts[1].0.paths.len(), 3);
    run(&mut s, "steps.add", json!({}));
    assert_eq!(refused(&s, &[id]), NO_ROOM);
}

#[test]
fn no_room_is_refused() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["FF0000", "0000FF"]);
    design(&mut s, &["00A000"]);
    for _ in 0..8 {
        run(&mut s, "steps.add", json!({}));
    }
    assert_eq!(doc(&s).job.steps.len(), 9);
    assert_eq!(refused(&s, &[id]), NO_ROOM);
    assert_eq!(
        NO_ROOM,
        "There is no room for more colours. A project has at most 9 steps, so remove a step first."
    );
}

/// `n` colours that all look different.
fn different(n: usize) -> Vec<String> {
    let mut out: Vec<[u8; 3]> = Vec::new();
    let steps = [0u8, 60, 120, 180, 240];
    for r in steps {
        for g in steps {
            for b in steps {
                let c = [r, g, b];
                if out.len() < n && out.iter().all(|o| !same(*o, c)) {
                    out.push(c);
                }
            }
        }
    }
    assert_eq!(out.len(), n);
    out.into_iter()
        .map(|c| flatcraft_core::colour::to_hex(c)[1..].to_string())
        .collect()
}

#[test]
fn a_photo_is_refused() {
    let hex = different(MAX_COLOURS + 1);
    let hex: Vec<&str> = hex.iter().map(String::as_str).collect();
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &hex);
    assert_eq!(refused(&s, &[id]), TOO_MANY_COLOURS);
    assert!(leaders(&doc(&s).get(id).unwrap().geometry).is_err());
    let id = design(&mut s, &hex[..MAX_COLOURS]);
    assert_eq!(
        leaders(&doc(&s).get(id).unwrap().geometry).unwrap().len(),
        MAX_COLOURS
    );
    // The first design is in the step too, so eight are free.
    let p = planned(&s, &[id]);
    assert_eq!((p.found, p.parts.len()), (MAX_COLOURS, 8));
}

#[test]
fn what_has_no_colours_says_so() {
    let d = dirs();
    let mut s = text_session(&d);
    let text = run(
        &mut s,
        "object.text",
        json!({ "text": "Hi", "at": { "x": 50.0, "y": 50.0 } }),
    )["id"]
        .as_u64()
        .unwrap();
    let shape = run(
        &mut s,
        "object.add_basic_shape",
        json!({ "kind": "rectangle" }),
    )["id"]
        .as_u64()
        .unwrap();
    let path = CutPath {
        path: kurbo::BezPath::from_svg("M0 0H20V20H0Z").unwrap(),
        color: None,
        label: None,
        paint: Paint {
            fill: Some(FillRule::EvenOdd),
            stroke: None,
        },
    };
    let document = &mut s.doc_mut().document;
    let picture = document.add(
        "photo".into(),
        Source::Raster {
            name: "photo.png".into(),
            bytes: std::sync::Arc::from(vec![]),
            trace: Default::default(),
        },
        vec![path],
    );
    let empty = document.add(
        "empty".into(),
        Source::Svg {
            name: "empty.svg".into(),
            bytes: std::sync::Arc::from(vec![]),
        },
        vec![],
    );
    for id in [ObjectId(text), ObjectId(shape), picture] {
        assert_eq!(refused(&s, &[id]), NO_COLOURS, "{id:?}");
        let o = doc(&s).get(id).unwrap();
        assert_eq!(why_not(doc(&s), o).as_deref(), Some(NO_COLOURS));
    }
    assert_eq!(refused(&s, &[empty, picture]), no_lines("empty"));

    let id = design(&mut s, &["FF0000", "0000FF"]);
    let p = planned(&s, &[ObjectId(text), id]);
    assert_eq!(p.parts.len(), 2);
    assert_eq!(p.skipped, [(ObjectId(text), NO_COLOURS.to_string())]);
    // The text stays in the step, so the step is not free.
    assert_eq!(places(&p), [Place::New, Place::New]);
}

#[test]
fn what_cannot_come_apart_says_why() {
    let d = dirs();
    let mut s = session(&d);
    let id = design(&mut s, &["FF0000", "0000FF"]);
    assert_eq!(why_not(doc(&s), doc(&s).get(id).unwrap()), None);
    let other = design(&mut s, &["00A000"]);
    run(&mut s, "steps.add", json!({}));
    run(
        &mut s,
        "object.set_step",
        json!({ "ids": [other.0], "step": 2 }),
    );
    assert_eq!(refused(&s, &[id, other]), SEVERAL_STEPS);
    assert_eq!(refused(&s, &[other]), ONE_COLOUR);

    run(
        &mut s,
        "object.project",
        json!({ "ids": [id.0], "step": 2 }),
    );
    let copy = doc(&s).objects.last().unwrap().id;
    assert_eq!(refused(&s, &[id]), FOLLOWED);
    assert_eq!(refused(&s, &[copy]), FOLLOWED);
    run(&mut s, "edit.undo", json!({}));

    run(
        &mut s,
        "object.offset",
        json!({ "ids": [id.0], "distance_mm": 2.0 }),
    );
    assert_eq!(refused(&s, &[id]), FOLLOWED);
    let outline = doc(&s)
        .objects
        .iter()
        .find(|o| o.offset.is_some())
        .unwrap()
        .id;
    assert_eq!(refused(&s, &[outline]), NO_COLOURS);
    run(&mut s, "edit.undo", json!({}));

    let more = design(&mut s, &["FFFF00"]);
    run(&mut s, "object.group", json!({ "ids": [id.0, more.0] }));
    assert_eq!(refused(&s, &[id]), IN_GROUP);
}

#[test]
fn names_get_numbers() {
    let colours = [Some(rgb("0000FF")), Some(rgb("1E90FF")), None];
    assert_eq!(
        labels(&colours, &["Blue".into()]),
        ["Blue 2", "Blue 3", MIXED]
    );
    assert_eq!(labels(&colours, &[]), ["Blue", "Blue 2", MIXED]);
    assert_eq!(
        labels(&[None], &[MIXED.into()]),
        [format!("{MIXED} 2")],
        "Mixed colours too"
    );
}

/// 100 000 shapes in 300 shades: every shade is looked up once, and never
/// against more than the 64 colours there can be.
#[test]
fn a_big_drawing_compares_each_shade_once() {
    let shade = |k: usize| match k % 300 {
        k @ 0..100 => [255 - (k / 10) as u8, (k % 10) as u8, 0],
        k @ 100..200 => [0, ((k - 100) % 10) as u8, 255 - ((k - 100) / 10) as u8],
        k => [255, 255 - ((k - 200) / 10) as u8, ((k - 200) % 10) as u8],
    };
    let paths: Vec<CutPath> = (0..100_000)
        .map(|k| {
            let (x, y) = ((k % 400) as f64, (k / 400) as f64);
            CutPath {
                path: kurbo::BezPath::from_svg(&format!("M{x} {y}h.5v.5h-.5Z")).unwrap(),
                color: Some(shade(k)),
                label: None,
                paint: Paint {
                    fill: Some(FillRule::EvenOdd),
                    stroke: None,
                },
            }
        })
        .collect();
    let d = dirs();
    let mut s = session(&d);
    let id = s.doc_mut().document.add(
        "big".into(),
        Source::Svg {
            name: "big.svg".into(),
            bytes: std::sync::Arc::from(vec![]),
        },
        paths,
    );
    let before = flatcraft_engine::colours::compared_here();
    let p = planned(&s, &[id]);
    let compared = flatcraft_engine::colours::compared_here() - before;
    assert_eq!(p.parts.len(), 3);
    assert_eq!(
        p.parts.iter().map(|(c, _)| c.paths.len()).sum::<usize>(),
        100_000
    );
    assert!(compared > 0);
    assert!(compared <= 300 * 65, "{compared} comparisons");
}
