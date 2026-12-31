use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::Instant;

use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::fit::{
    NormalPair, Posterior, Prior, fit_type, product_prior, start_prior,
};
use flatcraft_materials::layers::Materials;
use flatcraft_materials::mapping::{Clip, Mapping, clip_text};
use flatcraft_materials::model::Start;
use flatcraft_materials::observe::{
    ObsContext, ObsSource, Observation, Pool, PoolKey, apply_caps, observations,
};
use flatcraft_materials::own::{self, Hidden, OWN_DIR};
use flatcraft_materials::record::{
    BladeAge, CutResult, Local, OwnRecord, RecordCut, RecordOrigin, ResultRecord,
};
use flatcraft_materials::suggest::{
    Confidence, EnvelopeRect, SuggestInput, Suggestion, envelope, ladder_bounds, ladder_step,
    lower_standard_higher, suggest,
};
use flatcraft_materials::{Database, OwnLayer, Timestamp};

const CAMEO: &str = "silhouette-cameo-2";
const PLOTTER: &str = "fixture-plotter";
const PRODUCT: &str = "orafol-oracal-651-eu";
const TYPE: &str = "adhesive-vinyl-permanent";
const NOW: &str = "2026-12-08T12:00:00Z";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree")
}

fn db() -> Database {
    Database::from_dir(&fixture()).unwrap()
}

fn cameo() -> Mapping {
    Mapping::force(db().machines[CAMEO].force.as_ref().unwrap()).unwrap()
}

fn cameo_speed() -> Mapping {
    Mapping::speed(db().machines[CAMEO].speed.as_ref().unwrap()).unwrap()
}

fn key() -> PoolKey {
    PoolKey {
        blade: "silhouette-ratchet".into(),
        depth: Some(1),
        passes: 1,
        intent: CutIntent::Kiss,
    }
}

fn raw(force: u8, result: CutResult) -> RecordCut {
    RecordCut {
        speed: 5,
        force,
        passes: 1,
        result,
        through: String::new(),
        backing: String::new(),
    }
}

/// An observation at `grams`, own or from report `file`.
fn at_grams(grams: f64, result: CutResult, w: f64, file: Option<&str>) -> Observation {
    let source = match file {
        None => ObsSource::Own {
            record_id: "r-1".into(),
            cut_index: 0,
            machine_id: "m-1".into(),
        },
        Some(f) => ObsSource::Report {
            file_id: f.into(),
            cut_index: 0,
            type_only: false,
        },
    };
    Observation {
        x: grams.ln(),
        speed_mm_s: Some(50.0),
        result,
        weight: w,
        age_days: 0.0,
        own: file.is_none(),
        source,
        raw: raw(5, result),
        machine: CAMEO.into(),
        extrapolated: false,
        hidden: false,
    }
}

/// An own cut on the Cameo 2 at `force`.
fn obs(force: u8, result: CutResult, w: f64) -> Observation {
    let mut o = at_grams(7.0 * f64::from(force), result, w, None);
    o.raw.force = force;
    o
}

/// A report cut on the Cameo 2 at `force`, from report file `file`.
fn report(force: u8, result: CutResult, w: f64, file: &str) -> Observation {
    let mut o = at_grams(7.0 * f64::from(force), result, w, Some(file));
    o.raw.force = force;
    o
}

fn x0(force: u8) -> f64 {
    (7.0 * f64::from(force)).ln()
}

fn cost_at(post: &Posterior, u: u8) -> f64 {
    post.cost(x0(u))
}

fn start(force: u8) -> Start {
    Start {
        machine: CAMEO.into(),
        blade: "silhouette-ratchet".into(),
        blade_depth: Some(1),
        speed: 5,
        force,
        passes: 1,
        source: "Test".into(),
        worked_out_from: None,
    }
}

fn pool(comparable: Vec<Observation>) -> Pool {
    Pool {
        key: key(),
        comparable,
        other: Vec::new(),
    }
}

fn prior_at(force: u8) -> Prior {
    Prior {
        normals: vec![start_prior(x0(force))],
    }
}

/// The suggestion on the Cameo 2 for a pool, a prior and a start.
fn run(p: &Pool, prior: &Prior, s: Option<&Start>) -> Option<Suggestion> {
    let (f, v, k) = (cameo(), cameo_speed(), key());
    suggest(&SuggestInput {
        pool: p,
        prior,
        start: s,
        force: Some(&f),
        speed: Some(&v),
        key: &k,
        model: CAMEO,
        machine_name: "Cameo 2",
    })
}

fn force_of(p: &Pool, prior: &Prior, s: Option<&Start>) -> u8 {
    run(p, prior, s).unwrap().force
}

#[test]
fn prior_only_argmin_is_the_start_force_for_every_cameo_2_force() {
    // Not through suggest(): the rounding guard would make it vacuous.
    for f in 1u8..=33 {
        let x0 = x0(f);
        let post = Posterior::compute(
            &[],
            &Prior {
                normals: vec![start_prior(x0)],
            },
        );
        let best = (1u8..=33)
            .min_by(|a, b| cost_at(&post, *a).total_cmp(&cost_at(&post, *b)))
            .unwrap();
        assert_eq!(best, f);
        let xc = (0..=600)
            .map(|i| x0 - 0.3 + f64::from(i) * 0.001)
            .min_by(|a, b| post.cost(*a).total_cmp(&post.cost(*b)))
            .unwrap();
        let err = (xc - x0).exp() - 1.0;
        assert!(err.abs() < 0.002, "force {f}: {err}");
    }
}

#[test]
fn one_own_worked_cut_keeps_the_suggestion() {
    for f in [4u8, 10, 24, 33] {
        let p = pool(vec![obs(f, CutResult::Worked, 1.0)]);
        assert_eq!(force_of(&p, &prior_at(f), Some(&start(f))), f);
    }
}

fn synthetic() -> Vec<Observation> {
    let (l, u) = (50.0, 120.0);
    (4..=40)
        .map(|k| {
            let g = 5.0 * f64::from(k);
            let r = if g < l {
                CutResult::TooShallow
            } else if g > u {
                CutResult::TooDeep
            } else {
                CutResult::Worked
            };
            at_grams(g, r, 1.0, None)
        })
        .collect()
}

#[test]
fn synthetic_edges_are_recovered() {
    let post = Posterior::compute(&synthetic(), &Prior::default());
    let s = post.summary();
    assert!((s.m_l - 50f64.ln()).abs() < 0.1, "{s:?}");
    assert!((s.m_u - 120f64.ln()).abs() < 0.1, "{s:?}");
}

#[test]
fn with_data_the_suggestion_leans_shallow() {
    let p = pool(synthetic());
    let s = run(&p, &Prior::default(), None).unwrap();
    let mid = (s.edges.m_l + s.edges.m_u) / 2.0;
    assert!(s.grams.ln() < mid, "{} vs {}", s.grams.ln(), mid);
    assert!((s.grams - cameo().forward(f64::from(s.force)).value).abs() < 1e-9);
}

#[test]
fn one_wrong_report_moves_at_most_one_unit() {
    let mut cuts: Vec<Observation> = (0..10)
        .map(|i| report(10, CutResult::Worked, 0.5, &format!("r/{i}")))
        .collect();
    let before = force_of(&pool(cuts.clone()), &prior_at(10), Some(&start(10)));
    cuts.push(report(10, CutResult::TooDeep, 0.5, "r/wrong"));
    let after = force_of(&pool(cuts), &prior_at(10), Some(&start(10)));
    assert!(before.abs_diff(after) <= 1, "{before} -> {after}");
}

#[test]
fn an_own_too_deep_is_never_dropped() {
    let mut cuts: Vec<Observation> = (0..10)
        .map(|i| report(12, CutResult::Worked, 0.5, &format!("r/{i}")))
        .collect();
    cuts.push(obs(12, CutResult::TooDeep, 1.0));
    apply_caps(&mut cuts);
    let f = force_of(&pool(cuts), &prior_at(12), Some(&start(12)));
    assert!(f < 12, "{f}");
}

#[test]
fn three_own_cuts_outweigh_twenty_reports() {
    let mut cuts: Vec<Observation> = (0..3).map(|_| obs(8, CutResult::Worked, 1.0)).collect();
    cuts.extend((0..20).map(|i| report(8, CutResult::TooShallow, 0.5, &format!("r/{i}"))));
    apply_caps(&mut cuts);
    let f = force_of(&pool(cuts), &prior_at(8), Some(&start(8)));
    assert!(f.abs_diff(8) <= 1, "{f}");
}

#[test]
fn a_product_moves_smoothly_from_its_type() {
    let type_fit = Posterior::compute(&[], &prior_at(8));
    let type_force = (1u8..=33)
        .min_by(|a, b| cost_at(&type_fit, *a).total_cmp(&cost_at(&type_fit, *b)))
        .unwrap();
    assert_eq!(type_force, 8);
    let prior = Prior {
        normals: vec![product_prior(&type_fit)],
    };
    let cycle = [
        (11, CutResult::TooShallow),
        (14, CutResult::Worked),
        (17, CutResult::TooDeep),
    ];
    let with = |n: usize| {
        let cuts: Vec<Observation> = cycle
            .iter()
            .cycle()
            .take(n)
            .map(|&(f, r)| obs(f, r, 1.0))
            .collect();
        force_of(&pool(cuts), &prior, None)
    };
    let (f0, f2, f20) = (with(0), with(2), with(20));
    assert_eq!(f0, type_force);
    assert!(f0 <= f2 && f2 <= f20, "{f0} {f2} {f20}");
    assert!(f0 < f20 && (12..=14).contains(&f20), "{f0} {f2} {f20}");
}

#[test]
fn a_rated_step_one_ladder_at_four_is_narrow_enough() {
    let cuts: Vec<Observation> = (1u8..=7)
        .map(|f| {
            let r = match f {
                1 | 2 => CutResult::TooShallow,
                3..=5 => CutResult::Worked,
                _ => CutResult::TooDeep,
            };
            obs(f, r, 1.0)
        })
        .collect();
    let s = run(&pool(cuts), &prior_at(4), Some(&start(4))).unwrap();
    assert_eq!(s.force, 4);
    assert_eq!(s.range, (3, 5));
    // Every force that worked is in it. The fit alone ends at 4:
    // width 28 g - 21 g = 7 g, T = max(0.3 * 28, 35 - 21) = 14 g.
    assert!(!s.wide);
    assert_eq!(s.confidence, Confidence::DialledIn);
    assert_eq!(s.confidence.word(), "Dialled in");
}

#[test]
fn dialled_in_needs_both_edges_found_by_own_cuts() {
    let cuts: Vec<Observation> = (0..3).map(|_| obs(7, CutResult::TooDeep, 1.0)).collect();
    let s = run(&pool(cuts), &prior_at(4), Some(&start(4))).unwrap();
    assert_ne!(s.confidence, Confidence::DialledIn);
    // Too deep cuts alone find one edge only: never better than a few cuts.
    assert_eq!(s.confidence, Confidence::AFewCuts);
}

#[test]
fn cuts_that_disagree_have_no_range_and_are_never_dialled_in() {
    let cuts = vec![
        obs(8, CutResult::Worked, 1.0),
        obs(8, CutResult::TooDeep, 1.0),
        obs(8, CutResult::TooShallow, 1.0),
    ];
    let s = run(&pool(cuts), &prior_at(8), Some(&start(8))).unwrap();
    assert_eq!(s.range, (s.force, s.force));
    assert!(s.wide);
    assert_eq!(s.confidence, Confidence::AFewCuts);
}

#[test]
fn no_clip_at_either_end_of_the_machine_range() {
    for f in [1u8, 33] {
        let s = run(&pool(Vec::new()), &prior_at(f), Some(&start(f))).unwrap();
        assert_eq!((s.force, s.clip), (f, None), "start {f}");
        let s = run(
            &pool(vec![obs(f, CutResult::Worked, 1.0)]),
            &prior_at(f),
            Some(&start(f)),
        )
        .unwrap();
        assert_eq!((s.force, s.clip), (f, None), "start {f}, one worked cut");
    }
}

#[test]
fn a_product_of_a_well_measured_type_stays_near_it_with_two_cuts() {
    // 44 report cuts around 8: shallow up to 5, worked 6 to 10, deep from 11.
    let type_cuts: Vec<Observation> = (0..4)
        .flat_map(|k| {
            (3u8..=13).map(move |f| {
                let r = match f {
                    ..=5 => CutResult::TooShallow,
                    6..=10 => CutResult::Worked,
                    _ => CutResult::TooDeep,
                };
                report(f, r, 0.5, &format!("t/{k}-{f}"))
            })
        })
        .collect();
    let type_fit = Posterior::compute(&type_cuts, &prior_at(8));
    let type_force = (1u8..=33)
        .min_by(|a, b| cost_at(&type_fit, *a).total_cmp(&cost_at(&type_fit, *b)))
        .unwrap();
    let pp = product_prior(&type_fit);
    assert!(pp.s_l < 0.25 && pp.s_u < 0.25, "{pp:?}");
    let prior = Prior { normals: vec![pp] };
    let cycle = [
        (11, CutResult::TooShallow),
        (14, CutResult::Worked),
        (17, CutResult::TooDeep),
    ];
    let with = |n: usize| {
        let cuts: Vec<Observation> = cycle
            .iter()
            .cycle()
            .take(n)
            .map(|&(f, r)| obs(f, r, 1.0))
            .collect();
        // The fit alone: a suggestion also keeps to the person's ratings.
        let fit = Posterior::compute(&cuts, &prior);
        (1u8..=33)
            .min_by(|a, b| cost_at(&fit, *a).total_cmp(&cost_at(&fit, *b)))
            .unwrap()
    };
    let (f2, f20) = (with(2), with(20));
    assert!(
        f2.abs_diff(type_force) < f20.abs_diff(type_force) && f2 < f20,
        "type {type_force}, f2 {f2}, f20 {f20}"
    );
    assert!(f2.abs_diff(type_force) <= 2, "type {type_force}, f2 {f2}");
}

/// A cut binds the suggestion only when it is the person's own and on the
/// same model. A light one shows it: the fit alone stays at the start.
#[test]
fn only_an_own_cut_of_the_same_model_binds() {
    let force = |o: Observation| force_of(&pool(vec![o]), &prior_at(10), Some(&start(10)));
    let deep = || obs(10, CutResult::TooDeep, 0.01);
    assert!(force(deep()) < 10);
    let mut slower = deep();
    slower.raw.speed = 3;
    assert!(force(slower) < 10, "no cut at the speed of the suggestion");
    let mut elsewhere = deep();
    elsewhere.machine = PLOTTER.into();
    let theirs = report(10, CutResult::TooDeep, 0.01, "r/1");
    for o in [elsewhere, theirs] {
        assert_eq!(force(o.clone()), 10, "{o:?}");
    }
}

#[test]
fn starting_guess_without_rated_cuts() {
    let s = run(&pool(Vec::new()), &prior_at(4), Some(&start(4))).unwrap();
    assert_eq!(s.confidence, Confidence::StartingGuess);
    assert_eq!(s.confidence.word(), "Starting guess");
    assert_eq!((s.force, s.speed), (4, 5));
    assert_eq!(s.counts.total, 0);
    assert_eq!(s.based_on, "From the starting guess.");
    // A hidden cut is no rated cut.
    let mut hidden = obs(9, CutResult::Worked, 0.0);
    hidden.hidden = true;
    let s = run(&pool(vec![hidden]), &prior_at(4), Some(&start(4))).unwrap();
    assert_eq!(s.confidence, Confidence::StartingGuess);
    assert_eq!((s.force, s.counts.hidden), (4, 1));
}

#[test]
fn no_start_and_no_cuts_is_no_data() {
    assert_eq!(run(&pool(Vec::new()), &Prior::default(), None), None);
}

#[test]
fn the_grid_step_grows_with_wide_data() {
    let cuts = vec![
        at_grams(1.0, CutResult::TooShallow, 1.0, None),
        at_grams(5000.0, CutResult::TooDeep, 1.0, None),
    ];
    let post = Posterior::compute(&cuts, &Prior::default());
    assert!(post.axis().len() <= 160, "{}", post.axis().len());
    assert!(post.axis().len() >= 150);
}

#[test]
fn the_fit_is_deterministic() {
    let mut cuts = synthetic();
    for (i, c) in cuts.iter_mut().enumerate() {
        c.weight = 0.3 + (i % 7) as f64 * 0.1;
    }
    cuts.extend((0..5).map(|i| report(12, CutResult::Worked, 0.37, &format!("r/{i}"))));
    let a = run(&pool(cuts.clone()), &prior_at(12), Some(&start(12))).unwrap();
    // A fixed shuffle: reverse, then interleave the halves.
    cuts.reverse();
    let (x, y) = cuts.split_at(cuts.len() / 2);
    let mut shuffled = Vec::new();
    for (i, o) in y.iter().enumerate() {
        shuffled.push(o.clone());
        if let Some(o) = x.get(i) {
            shuffled.push(o.clone());
        }
    }
    assert_eq!(shuffled.len(), cuts.len());
    let b = run(&pool(shuffled), &prior_at(12), Some(&start(12))).unwrap();
    assert_eq!(a, b);
}

#[test]
fn speed_is_the_weighted_median_of_worked_speeds_rounded_down() {
    let v = cameo_speed();
    let at_speed = |speed: u8, w: f64| {
        let mut o = obs(8, CutResult::Worked, w);
        o.raw.speed = speed;
        o.speed_mm_s = Some(v.forward(f64::from(speed)).value);
        o
    };
    let s = run(
        &pool(vec![at_speed(3, 1.0), at_speed(5, 2.0)]),
        &prior_at(8),
        Some(&start(8)),
    )
    .unwrap();
    assert_eq!(s.speed, 5);
    // 45 mm/s (a cut translated from another machine) is speed 4 on the Cameo 2.
    let mut o = obs(8, CutResult::Worked, 1.0);
    o.speed_mm_s = Some(45.0);
    let s = run(&pool(vec![o]), &prior_at(8), Some(&start(8))).unwrap();
    assert_eq!((s.speed, s.speed_mm_s), (4, Some(45.0)));
}

#[test]
fn lower_standard_higher_with_a_one_unit_range() {
    let mut s = run(&pool(Vec::new()), &prior_at(8), Some(&start(8))).unwrap();
    s.force = 8;
    s.range = (8, 8);
    assert_eq!(lower_standard_higher(&s, [1, 33]), [7, 8, 9]);
    s.force = 33;
    s.range = (33, 33);
    assert_eq!(lower_standard_higher(&s, [1, 33]), [32, 33, 33]);
    s.force = 8;
    s.range = (6, 10);
    assert_eq!(lower_standard_higher(&s, [1, 33]), [6, 8, 10]);
}

#[test]
fn force_ladder_numbers() {
    let m = cameo();
    assert_eq!(ladder_bounds(x0(8), &m), (6, 11));
    assert_eq!(ladder_step(6, 11), 1);
    assert_eq!(ladder_bounds(x0(24), &m), (17, 33));
    assert_eq!(ladder_step(17, 33), 3);
}

#[test]
fn envelope_is_the_hull_of_the_product_rectangles() {
    let rects = [
        EnvelopeRect {
            speed_lo: 0.0,
            speed_hi: 2.0,
            x_lo: 0.0,
            x_hi: 1.0,
        },
        EnvelopeRect {
            speed_lo: 1.0,
            speed_hi: 3.0,
            x_lo: 2.0,
            x_hi: 3.0,
        },
        // Inside the hull: adds nothing.
        EnvelopeRect {
            speed_lo: 1.0,
            speed_hi: 1.5,
            x_lo: 1.0,
            x_hi: 1.5,
        },
    ];
    let hull = envelope(&rects);
    assert_eq!(
        hull,
        vec![
            (0.0, 0.0),
            (2.0, 0.0),
            (3.0, 2.0),
            (3.0, 3.0),
            (1.0, 3.0),
            (0.0, 1.0),
        ]
    );
    assert!(envelope(&[]).is_empty());
}

#[test]
#[ignore = "speed test, run by hand: cargo test --release -p flatcraft-materials --test fit -- --ignored"]
fn two_hundred_cuts_fit_inside_five_ms() {
    let cuts: Vec<Observation> = (0..200)
        .map(|i| {
            let f = (i % 33) as u8 + 1;
            let r = if f < 8 {
                CutResult::TooShallow
            } else if f <= 14 {
                CutResult::Worked
            } else {
                CutResult::TooDeep
            };
            if i % 2 == 0 {
                obs(f, r, 1.0)
            } else {
                report(f, r, 0.5, &format!("r/{i}"))
            }
        })
        .collect();
    let p = pool(cuts);
    let prior = prior_at(10);
    let st = start(10);
    let mut times: Vec<f64> = (0..20)
        .map(|_| {
            let t = Instant::now();
            let s = run(&p, &prior, Some(&st));
            assert!(s.is_some());
            t.elapsed().as_secs_f64()
        })
        .collect();
    times.sort_by(f64::total_cmp);
    let median = times[10];
    assert!(median < 0.005, "median {:.2} ms", median * 1000.0);
}

#[test]
fn a_suggestion_beyond_the_machine_top_is_clipped() {
    let mut worked = at_grams(280.0, CutResult::Worked, 0.35, Some("p/1"));
    let mut shallow = at_grams(231.0, CutResult::TooShallow, 0.35, Some("p/1"));
    worked.machine = PLOTTER.into();
    shallow.machine = PLOTTER.into();
    let s = run(&pool(vec![worked, shallow]), &Prior::default(), None).unwrap();
    assert_eq!(s.force, 33);
    let Some(clip @ Clip::Above { wants, top }) = s.clip else {
        panic!("{:?}", s.clip);
    };
    assert!(wants > 231.0 && (top - 231.0).abs() < 1e-9, "{wants} {top}");
    let d = db();
    let text = clip_text(&clip, d.machines[CAMEO].short_name(), "force", [1, 33]);
    assert_eq!(
        text,
        format!(
            "This wants about {:.0} g. The Cameo 2 tops out near 231 g at force 33. Try 2 passes.",
            wants
        )
    );
}

#[test]
fn based_on_and_counts_name_their_parts() {
    let mut cuts: Vec<Observation> = (0..3).map(|_| obs(8, CutResult::Worked, 1.0)).collect();
    cuts.extend((0..9).map(|i| report(8, CutResult::Worked, 0.5, &format!("r/{i}"))));
    let s = run(&pool(cuts), &prior_at(8), Some(&start(8))).unwrap();
    assert_eq!((s.counts.total, s.counts.own, s.counts.hidden), (12, 3, 0));
    assert_eq!(
        s.based_on,
        "From 12 cuts: 3 of yours, 9 from reports on Cameo 2, and the starting guess."
    );
    let s = run(
        &pool(vec![obs(8, CutResult::Worked, 1.0)]),
        &prior_at(8),
        None,
    )
    .unwrap();
    assert_eq!(s.based_on, "From 1 cut: 1 of yours.");
    assert_eq!(s.confidence, Confidence::AFewCuts);
    assert_eq!((s.passes, s.blade_depth), (1, Some(1)));
}

#[test]
fn product_prior_is_the_type_fit_widened_by_tau() {
    let type_fit = Posterior::compute(&[], &prior_at(8));
    let s = type_fit.summary();
    let p: NormalPair = product_prior(&type_fit);
    assert_eq!((p.m_l, p.m_u), (s.m_l, s.m_u));
    assert!((p.s_l - (s.s_l.powi(2) + 0.15f64.powi(2)).sqrt()).abs() < 1e-12);
    assert!((p.s_u - (s.s_u.powi(2) + 0.15f64.powi(2)).sqrt()).abs() < 1e-12);
    // The prior alone: means near the start pair.
    assert!((s.m_l - (x0(8) - 0.29)).abs() < 0.05, "{s:?}");
    assert!((s.m_u - (x0(8) + 0.54)).abs() < 0.05, "{s:?}");
}

// Own records count for the canonical id: a linked own product's cuts count
// when the shipped product is fitted, and leave with it from a type fit.

const OWN_ORACAL: &str = "id = \"own-oracal-1a2b\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"ORAFOL\"\nproduct = \"My 651\"\nthickness_um = 70\n";

fn own_record(id: &str, material: &str, cuts: Vec<RecordCut>) -> OwnRecord {
    OwnRecord {
        record: ResultRecord {
            schema: 1,
            app: "0.1.0".into(),
            product: String::new(),
            type_id: TYPE.into(),
            reported_as: String::new(),
            machine: CAMEO.into(),
            mapping: String::new(),
            blade: "silhouette-ratchet".into(),
            blade_depth: Some(1),
            blade_age: BladeAge::Unknown,
            cut_intent: CutIntent::Kiss,
            date: "2026-12".into(),
            origin: RecordOrigin::Send,
            cut: cuts,
        },
        local: Local {
            id: id.into(),
            machine_id: "m-1".into(),
            material: material.into(),
            entry: None,
            step: None,
            at: NOW.into(),
            note: String::new(),
            same_cut_as: None,
        },
    }
}

fn linked_materials(config: &Path) -> Materials {
    let path = config.join(OWN_DIR).join("products/own-oracal-1a2b.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, OWN_ORACAL).unwrap();
    let links = [("own-oracal-1a2b".to_string(), PRODUCT.to_string())]
        .into_iter()
        .collect();
    own::save_links(config, &links).unwrap();
    Materials::new(vec![Arc::new(db())], OwnLayer::load(config))
}

fn ctx<'a>(m: &'a Materials, recs: &'a [OwnRecord], hidden: &'a Hidden) -> ObsContext<'a> {
    ObsContext {
        materials: m,
        own: recs,
        hidden,
        this_machine_id: "m-1",
        this_model: CAMEO,
        now: NOW.parse::<Timestamp>().unwrap(),
    }
}

fn linked_records() -> Vec<OwnRecord> {
    vec![own_record(
        "r-own",
        "own-oracal-1a2b",
        vec![
            raw(7, CutResult::TooShallow),
            raw(10, CutResult::Worked),
            raw(13, CutResult::TooDeep),
        ],
    )]
}

#[test]
fn an_own_product_linked_to_a_shipped_one_counts_when_the_shipped_id_is_fitted() {
    let dir = tempfile::tempdir().unwrap();
    let m = linked_materials(dir.path());
    assert_eq!(m.canonical("own-oracal-1a2b"), PRODUCT);
    let recs = linked_records();
    let hidden = Hidden::default();
    let c = ctx(&m, &recs, &hidden);
    let product = m.material_ref(m.canonical("own-oracal-1a2b")).unwrap();
    let p = observations(&c, &product, &key());
    let s = run(&p, &prior_at(9), Some(&start(9))).unwrap();
    // 3 own cuts and the 3 cuts of the fixture report on the product.
    assert_eq!((s.counts.own, s.counts.total), (3, 6));
    assert!(
        s.based_on
            .starts_with("From 6 cuts: 3 of yours, 3 from reports")
    );
}

#[test]
fn a_type_fit_without_a_product_leaves_its_linked_own_cuts_out() {
    let dir = tempfile::tempdir().unwrap();
    let m = linked_materials(dir.path());
    let recs = linked_records();
    let hidden = Hidden::default();
    let with_own = ctx(&m, &recs, &hidden);
    let without_own = ctx(&m, &[], &hidden);
    let t = m.material_ref(TYPE).unwrap();
    let all = fit_type(&with_own, &t, &key(), None);
    let left_out = fit_type(&with_own, &t, &key(), Some(PRODUCT));
    let none_at_all = fit_type(&without_own, &t, &key(), Some(PRODUCT));
    assert_eq!(left_out, none_at_all);
    assert_ne!(left_out, all);
    // With nothing left, the type fit is its start prior (force 8 on the Cameo 2).
    let s = none_at_all.summary();
    assert!((s.m_l - (x0(8) - 0.29)).abs() < 0.05, "{s:?}");
}
