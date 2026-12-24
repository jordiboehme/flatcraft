use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::layers::Materials;
use flatcraft_materials::observe::{
    ObsContext, ObsSource, Observation, PoolKey, apply_caps, observations, weight,
};
use flatcraft_materials::own::{Hidden, OWN_DIR};
use flatcraft_materials::record::{
    BladeAge, CutResult, Local, OwnRecord, RecordCut, RecordOrigin, ResultRecord,
};
use flatcraft_materials::{Database, OwnLayer, Timestamp};

const PRODUCT: &str = "orafol-oracal-651-eu";
const CAMEO: &str = "silhouette-cameo-2";
const NOW: &str = "2026-12-08T12:00:00Z";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree")
}

fn put(config: &Path, rel: &str, text: &str) {
    let path = config.join(OWN_DIR).join(rel);
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, text).unwrap();
}

fn materials(config: &Path) -> Materials {
    let db = Arc::new(Database::from_dir(&fixture()).unwrap());
    Materials::new(vec![db], OwnLayer::load(config))
}

fn key(depth: Option<u8>, passes: u32, intent: CutIntent) -> PoolKey {
    PoolKey {
        blade: "silhouette-ratchet".into(),
        depth,
        passes,
        intent,
    }
}

fn kiss() -> PoolKey {
    key(Some(1), 1, CutIntent::Kiss)
}

fn cut(force: u8, result: CutResult) -> RecordCut {
    RecordCut {
        speed: 5,
        force,
        passes: 1,
        result,
        through: String::new(),
        backing: String::new(),
    }
}

#[allow(clippy::too_many_arguments)]
fn own(
    id: &str,
    machine_id: &str,
    material: &str,
    type_id: &str,
    machine: &str,
    depth: Option<u8>,
    intent: CutIntent,
    at: &str,
    cuts: Vec<RecordCut>,
) -> OwnRecord {
    OwnRecord {
        record: ResultRecord {
            schema: 1,
            app: "0.1.0".into(),
            product: String::new(),
            type_id: type_id.into(),
            reported_as: String::new(),
            machine: machine.into(),
            mapping: String::new(),
            blade: "silhouette-ratchet".into(),
            blade_depth: depth,
            blade_age: BladeAge::Unknown,
            cut_intent: intent,
            date: "2026-12".into(),
            origin: RecordOrigin::Send,
            cut: cuts,
        },
        local: Local {
            id: id.into(),
            machine_id: machine_id.into(),
            material: material.into(),
            entry: None,
            step: None,
            at: at.into(),
            note: String::new(),
            same_cut_as: None,
            angle_deg: None,
        },
    }
}

fn simple(id: &str, cuts: Vec<RecordCut>) -> OwnRecord {
    own(
        id,
        "m-1",
        PRODUCT,
        "adhesive-vinyl-permanent",
        CAMEO,
        Some(1),
        CutIntent::Kiss,
        NOW,
        cuts,
    )
}

fn pool(
    m: &Materials,
    own: &[OwnRecord],
    hidden: &Hidden,
    material: &str,
    key: &PoolKey,
    model: &str,
) -> flatcraft_materials::observe::Pool {
    let ctx = ObsContext {
        materials: m,
        own,
        hidden,
        this_machine_id: "m-1",
        this_model: model,
        now: NOW.parse::<Timestamp>().unwrap(),
    };
    observations(&ctx, &m.material_ref(material).unwrap(), key)
}

fn report_src(file: &str, type_only: bool) -> ObsSource {
    ObsSource::Report {
        file_id: file.into(),
        cut_index: 0,
        type_only,
    }
}

fn own_src() -> ObsSource {
    ObsSource::Own {
        record_id: "r".into(),
        cut_index: 0,
        machine_id: "m-1".into(),
    }
}

fn plain(source: ObsSource, own: bool, w: f64) -> Observation {
    Observation {
        x: 4.0,
        speed_mm_s: None,
        result: CutResult::Worked,
        weight: w,
        own,
        source,
        raw: cut(8, CutResult::Worked),
        machine: CAMEO.into(),
        extrapolated: false,
        hidden: false,
    }
}

fn close(a: f64, b: f64) {
    assert!((a - b).abs() < 1e-9, "{a} != {b}");
}

#[test]
fn weights_follow_the_table() {
    let o = own_src();
    close(weight(&o, true, true, false, 0.0), 1.0);
    close(weight(&o, false, true, false, 0.0), 0.7);
    close(weight(&o, false, false, false, 0.0), 0.5);
    let r = report_src("a/b", false);
    close(weight(&r, false, true, false, 0.0), 0.5);
    close(weight(&r, false, false, false, 0.0), 0.35);
    let t = report_src("_type/a/b", true);
    close(weight(&t, false, true, false, 0.0), 0.15);
    close(weight(&t, false, false, false, 0.0), 0.105);
    close(weight(&o, true, true, true, 0.0), 0.5);
    close(weight(&r, false, true, true, 0.0), 0.25);
}

#[test]
fn own_cut_age_halves_per_year_with_a_floor() {
    let o = own_src();
    close(weight(&o, true, true, false, 0.0), 1.0);
    close(weight(&o, true, true, false, 365.0), 0.5);
    close(weight(&o, true, true, false, 730.0), 0.5);
    close(weight(&o, true, true, false, 182.5), 0.5_f64.powf(0.5));
    // Reports do not age.
    close(
        weight(&report_src("a/b", false), false, true, false, 1000.0),
        0.5,
    );
}

/// "Add a result" ages a cut from the month the person gave, not from the
/// day it was typed in; a cut made in FlatCraft ages from its own time.
#[test]
fn an_added_result_ages_from_its_month() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let dated = |id: &str, origin: RecordOrigin, month: &str| {
        let mut r = simple(id, vec![cut(12, CutResult::Worked)]);
        r.record.origin = origin;
        r.record.date = month.into();
        r
    };
    let weight_of = |r: OwnRecord| {
        let p = pool(&m, &[r], &Hidden::default(), PRODUCT, &kiss(), CAMEO);
        p.comparable
            .iter()
            .find(|o| o.own)
            .expect("the own cut")
            .weight
    };
    // Typed in today (NOW), cut in January 2024: at the age floor.
    close(
        weight_of(dated("r-old", RecordOrigin::Added, "2024-01")),
        0.5,
    );
    // Cut in June 2026: 190 days old on 2026-12-08 12:00.
    let days = 190.5;
    close(
        weight_of(dated("r-june", RecordOrigin::Added, "2026-06")),
        0.5_f64.powf(days / 365.0),
    );
    // A rated send of today stays new, whatever month its record names.
    close(
        weight_of(dated("r-send", RecordOrigin::Send, "2024-01")),
        1.0,
    );
}

#[test]
fn report_cap_scales_one_report_to_two() {
    let mut obs: Vec<Observation> = (0..8)
        .map(|i| {
            let mut o = plain(report_src("a/b", false), false, 0.5);
            o.x = 3.0 + f64::from(i) * 0.1;
            o
        })
        .collect();
    apply_caps(&mut obs);
    for o in &obs {
        close(o.weight, 0.25);
    }
    close(obs.iter().map(|o| o.weight).sum(), 2.0);

    // A report under the cap is untouched.
    let mut few = vec![plain(report_src("a/c", false), false, 0.5)];
    apply_caps(&mut few);
    close(few[0].weight, 0.5);
}

#[test]
fn own_wins_cap() {
    // Own weight 3; four reports of 1.0 each (under the report cap) = 4.
    let mut obs: Vec<Observation> = (0..3).map(|_| plain(own_src(), true, 1.0)).collect();
    for i in 0..4 {
        obs.push(plain(report_src(&format!("r/{i}"), false), false, 1.0));
    }
    apply_caps(&mut obs);
    let community: f64 = obs.iter().filter(|o| !o.own).map(|o| o.weight).sum();
    close(community, 6.0 / (1.0 + 3.0));
    close(community, 1.5);
    let own_sum: f64 = obs.iter().filter(|o| o.own).map(|o| o.weight).sum();
    close(own_sum, 3.0);
}

#[test]
fn pooling_splits_by_blade_depth_passes_and_intent() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let mut deep = simple("r-depth", vec![cut(12, CutResult::Worked)]);
    deep.record.blade_depth = Some(2);
    let mut twice = simple("r-passes", vec![cut(12, CutResult::Worked)]);
    twice.record.cut[0].passes = 2;
    let mut through = simple("r-intent", vec![cut(12, CutResult::Worked)]);
    through.record.cut_intent = CutIntent::Through;
    let mut blade = simple("r-blade", vec![cut(12, CutResult::Worked)]);
    blade.record.blade = "other-blade".into();
    let same = simple("r-same", vec![cut(12, CutResult::Worked)]);
    let recs = [deep, twice, through, blade, same];
    let p = pool(&m, &recs, &Hidden::default(), PRODUCT, &kiss(), CAMEO);

    let own_ids = |v: &[Observation]| -> Vec<String> {
        v.iter()
            .filter_map(|o| match &o.source {
                ObsSource::Own { record_id, .. } => Some(record_id.clone()),
                _ => None,
            })
            .collect()
    };
    assert_eq!(own_ids(&p.comparable), vec!["r-same"]);
    let mut other = own_ids(&p.other);
    other.sort();
    assert_eq!(other, vec!["r-blade", "r-depth", "r-intent", "r-passes"]);
    // The three report cuts of the fixture are comparable too.
    assert_eq!(p.comparable.iter().filter(|o| !o.own).count(), 3);
    assert_eq!(p.key, kiss());
}

#[test]
fn thickness_reference_factor_one_and_a_half() {
    let dir = tempfile::tempdir().unwrap();
    put(
        dir.path(),
        "types/own-thin-0001.toml",
        "id = \"own-thin-0001\"\nname = \"Thin\"\ncut_intent = \"kiss\"\nthickness_um = 70\n",
    );
    for (id, um) in [("own-p100-0002", 100), ("own-p110-0003", 110)] {
        put(
            dir.path(),
            &format!("products/{id}.toml"),
            &format!(
                "id = \"{id}\"\ntype = \"own-thin-0001\"\nbrand = \"Me\"\nproduct = \"{id}\"\nthickness_um = {um}\n"
            ),
        );
    }
    let m = materials(dir.path());
    assert!(m.own.diagnostics.is_empty(), "{:?}", m.own.diagnostics);
    let recs: Vec<OwnRecord> = [("r-100", "own-p100-0002"), ("r-110", "own-p110-0003")]
        .iter()
        .map(|(id, mat)| {
            own(
                id,
                "m-1",
                mat,
                "own-thin-0001",
                CAMEO,
                Some(1),
                CutIntent::Kiss,
                NOW,
                vec![cut(8, CutResult::Worked)],
            )
        })
        .collect();
    let p = pool(
        &m,
        &recs,
        &Hidden::default(),
        "own-thin-0001",
        &kiss(),
        CAMEO,
    );
    assert_eq!(p.comparable.len(), 1);
    assert!(
        matches!(&p.comparable[0].source, ObsSource::Own { record_id, .. } if record_id == "r-100")
    );
    assert_eq!(p.other.len(), 1);
    assert!(matches!(&p.other[0].source, ObsSource::Own { record_id, .. } if record_id == "r-110"));
}

#[test]
fn grammage_is_used_when_thickness_is_missing() {
    let dir = tempfile::tempdir().unwrap();
    let grams = [
        ("own-g180-0001", 180),
        ("own-g170-0002", 170),
        ("own-g300-0003", 300),
    ];
    for (id, g) in grams {
        put(
            dir.path(),
            &format!("products/{id}.toml"),
            &format!(
                "id = \"{id}\"\ntype = \"cardstock-heavy\"\nbrand = \"Me\"\nproduct = \"{id}\"\ngrammage_gsm = {g}\n"
            ),
        );
    }
    let m = materials(dir.path());
    assert!(m.own.diagnostics.is_empty(), "{:?}", m.own.diagnostics);
    let recs: Vec<OwnRecord> = grams
        .iter()
        .map(|(id, _)| {
            own(
                id,
                "m-1",
                id,
                "cardstock-heavy",
                CAMEO,
                Some(4),
                CutIntent::Through,
                NOW,
                vec![RecordCut {
                    passes: 2,
                    ..cut(20, CutResult::Worked)
                }],
            )
        })
        .collect();
    let k = key(Some(4), 2, CutIntent::Through);
    let p = pool(&m, &recs, &Hidden::default(), "cardstock-heavy", &k, CAMEO);
    let ids = |v: &[Observation]| -> Vec<String> {
        let mut ids: Vec<String> = v
            .iter()
            .filter_map(|o| match &o.source {
                ObsSource::Own { record_id, .. } => Some(record_id.clone()),
                _ => None,
            })
            .collect();
        ids.sort();
        ids
    };
    assert_eq!(ids(&p.comparable), vec!["own-g180-0001", "own-g300-0003"]);
    assert_eq!(ids(&p.other), vec!["own-g170-0002"]);
}

#[test]
fn other_results_never_enter() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let recs = [simple(
        "r-other",
        vec![cut(12, CutResult::Other), cut(13, CutResult::Worked)],
    )];
    let p = pool(&m, &recs, &Hidden::default(), PRODUCT, &kiss(), CAMEO);
    let all: Vec<&Observation> = p.comparable.iter().chain(&p.other).collect();
    assert!(all.iter().all(|o| o.result != CutResult::Other));
    let mine: Vec<&&Observation> = all.iter().filter(|o| o.own).collect();
    assert_eq!(mine.len(), 1);
    assert!(matches!(
        &mine[0].source,
        ObsSource::Own { cut_index: 1, .. }
    ));
}

#[test]
fn an_own_cut_outside_the_anchors_counts_at_half_weight() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let mk = |id: &str, force: u8| {
        own(
            id,
            "m-1",
            PRODUCT,
            "adhesive-vinyl-permanent",
            "fixture-plotter",
            Some(1),
            CutIntent::Kiss,
            NOW,
            vec![cut(force, CutResult::Worked)],
        )
    };
    let recs = [mk("r-low", 2), mk("r-anchor", 5)];
    let p = pool(
        &m,
        &recs,
        &Hidden::default(),
        PRODUCT,
        &kiss(),
        "fixture-plotter",
    );
    let by = |id: &str| {
        p.comparable
            .iter()
            .find(|o| matches!(&o.source, ObsSource::Own { record_id, .. } if record_id == id))
            .unwrap()
    };
    assert!(by("r-low").extrapolated);
    close(by("r-low").weight, 0.5);
    assert!(by("r-low").x > 0.0 && by("r-low").x < by("r-anchor").x);
    assert!(!by("r-anchor").extrapolated);
    close(by("r-anchor").weight, 1.0);
    close(by("r-anchor").x, 30.0_f64.ln());
}

#[test]
fn a_machine_without_mapping_is_never_translated() {
    // The fixture tree plus a machine with no [force], in a copy.
    fn copy(from: &Path, to: &Path) {
        std::fs::create_dir_all(to).unwrap();
        for e in std::fs::read_dir(from).unwrap() {
            let e = e.unwrap();
            let target = to.join(e.file_name());
            if e.path().is_dir() {
                copy(&e.path(), &target);
            } else {
                std::fs::copy(e.path(), target).unwrap();
            }
        }
    }
    let tree = tempfile::tempdir().unwrap();
    copy(&fixture(), tree.path());
    std::fs::write(
        tree.path().join("machines/fixture-no-force.toml"),
        "id = \"fixture-no-force\"\nname = \"Fixture Export Box\"\nbrand = \"Fixture\"\nprofiles = [\"fixture-no-force\"]\nblades = [\"silhouette-ratchet\"]\nmapping = \"2026-12-01\"\n",
    )
    .unwrap();
    let dir = tempfile::tempdir().unwrap();
    let m = Materials::new(
        vec![Arc::new(Database::from_dir(tree.path()).unwrap())],
        OwnLayer::load(dir.path()),
    );
    assert!(m.machine("fixture-no-force").unwrap().force.is_none());
    let mk = |id: &str, machine: &str| {
        own(
            id,
            "m-1",
            PRODUCT,
            "adhesive-vinyl-permanent",
            machine,
            Some(1),
            CutIntent::Kiss,
            NOW,
            vec![cut(8, CutResult::Worked)],
        )
    };
    // An export machine, an empty model (a rating of an export job) and an unknown one.
    let recs = [
        mk("r-export", "fixture-no-force"),
        mk("r-empty", ""),
        mk("r-gone", "no-such-machine"),
    ];
    let p = pool(&m, &recs, &Hidden::default(), PRODUCT, &kiss(), CAMEO);
    assert!(p.comparable.iter().chain(&p.other).all(|o| !o.own));
}

#[test]
fn hidden_points_stay_with_weight_zero_and_reports_weigh_by_model() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let mut hidden = Hidden::default();
    hidden
        .reports
        .insert(("orafol-oracal-651-eu/2026-11-a".into(), 1));
    let p = pool(&m, &[], &hidden, PRODUCT, &kiss(), CAMEO);
    assert_eq!(p.comparable.len(), 3);
    let w: Vec<(bool, f64)> = p.comparable.iter().map(|o| (o.hidden, o.weight)).collect();
    assert_eq!(w, vec![(false, 0.5), (true, 0.0), (false, 0.5)]);
    assert!(p.comparable[0].speed_mm_s.is_some());
    // Seen from another model the same reports weigh 0.35 each.
    let q = pool(
        &m,
        &[],
        &Hidden::default(),
        PRODUCT,
        &kiss(),
        "fixture-plotter",
    );
    close(q.comparable[0].weight, 0.35);
}

#[test]
fn a_type_fit_takes_type_only_reports_at_a_third() {
    let dir = tempfile::tempdir().unwrap();
    let m = materials(dir.path());
    let p = pool(
        &m,
        &[],
        &Hidden::default(),
        "adhesive-vinyl-permanent",
        &kiss(),
        "fixture-plotter",
    );
    // The type report is on the fixture plotter without a depth: another pool.
    assert_eq!(p.comparable.len(), 3);
    let none = pool(
        &m,
        &[],
        &Hidden::default(),
        "adhesive-vinyl-permanent",
        &key(None, 1, CutIntent::Kiss),
        "fixture-plotter",
    );
    assert_eq!(none.comparable.len(), 1);
    assert!(matches!(
        none.comparable[0].source,
        ObsSource::Report {
            type_only: true,
            ..
        }
    ));
    close(none.comparable[0].weight, 0.5 * 0.3);
}

#[test]
fn reported_as_joins_the_aliases_of_the_product() {
    let db = Database::from_dir(&fixture()).unwrap();
    let p = &db.products[PRODUCT];
    assert!(
        p.aliases
            .iter()
            .any(|a| a == "Oracal 651 gloss black, EU roll")
    );
    assert_eq!(db.reports.len(), 2);
    assert_eq!(
        db.reports[0].file_id,
        "_type/adhesive-vinyl-permanent/2026-11-b"
    );
    assert!(db.reports[0].type_only && db.reports[0].product.is_none());
    assert_eq!(db.reports[1].file_id, "orafol-oracal-651-eu/2026-11-a");
}
