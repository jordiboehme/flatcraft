use std::path::{Path, PathBuf};
use std::sync::Arc;

use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::fit::{Prior, start_in_key, start_prior};
use flatcraft_materials::layers::Materials;
use flatcraft_materials::mapping::Mapping;
use flatcraft_materials::model::Start;
use flatcraft_materials::observe::{ObsContext, Pool, PoolKey, observations};
use flatcraft_materials::own::{self, Hidden, OWN_DIR};
use flatcraft_materials::record::{
    BladeAge, CutResult, Local, OwnRecord, RecordCut, RecordOrigin, ResultRecord,
};
use flatcraft_materials::setting::{
    Setting, SettingQuery, SettingState, choose_pool, other_pool_note, type_setting_hint,
    your_setting,
};
use flatcraft_materials::suggest::{SuggestInput, Suggestion, suggest};
use flatcraft_materials::{Database, OwnLayer, Timestamp};

use CutResult::{Other, TooDeep, TooShallow, Worked};
use RecordOrigin::{Added, Ladder, Saved, Send};

const CAMEO: &str = "silhouette-cameo-2";
const BLADE: &str = "silhouette-ratchet";
const PRODUCT: &str = "orafol-oracal-651-eu";
const TYPE: &str = "adhesive-vinyl-permanent";
const NOW: &str = "2026-12-08T12:00:00Z";

fn fixture() -> PathBuf {
    Path::new(env!("CARGO_MANIFEST_DIR")).join("tests/fixtures/tree")
}

fn mats() -> Materials {
    Materials::new(
        vec![Arc::new(Database::from_dir(&fixture()).unwrap())],
        OwnLayer::default(),
    )
}

/// Day `d` of November 2026, at hour `h`.
fn at(d: u8, h: u8) -> String {
    format!("2026-11-{d:02}T{h:02}:00:00Z")
}

/// An own record on machine `m-1` for the product: `cuts` are
/// (speed, force, passes, result).
fn rec(
    id: &str,
    origin: RecordOrigin,
    at: &str,
    cuts: &[(u8, u8, u32, CutResult)],
    depth: Option<u8>,
) -> OwnRecord {
    OwnRecord {
        record: ResultRecord {
            schema: 1,
            app: "0.1.0".into(),
            product: PRODUCT.into(),
            type_id: TYPE.into(),
            reported_as: String::new(),
            machine: CAMEO.into(),
            mapping: String::new(),
            blade: BLADE.into(),
            blade_depth: depth,
            blade_age: BladeAge::Unknown,
            cut_intent: CutIntent::Kiss,
            date: at[..7].to_string(),
            origin,
            cut: cuts
                .iter()
                .map(|&(speed, force, passes, result)| RecordCut {
                    speed,
                    force,
                    passes,
                    result,
                    through: String::new(),
                    backing: String::new(),
                })
                .collect(),
        },
        local: Local {
            id: id.into(),
            machine_id: "m-1".into(),
            material: PRODUCT.into(),
            entry: None,
            step: None,
            at: at.into(),
            note: String::new(),
            same_cut_as: None,
        },
    }
}

fn q() -> SettingQuery<'static> {
    SettingQuery {
        material: PRODUCT,
        machine_id: "m-1",
        blade: BLADE,
        step_depth: None,
        step_passes: None,
    }
}

fn state(records: &[OwnRecord]) -> SettingState {
    your_setting(&mats(), records, &q())
}

fn active(records: &[OwnRecord]) -> Setting {
    match state(records) {
        SettingState::Active(s) => s,
        other => panic!("expected a setting, got {other:?}"),
    }
}

/// The reason of an ended setting.
fn reason(records: &[OwnRecord]) -> String {
    match state(records) {
        SettingState::Ended { reason, .. } => reason,
        other => panic!("expected an ended setting, got {other:?}"),
    }
}

fn key(depth: Option<u8>, passes: u32) -> PoolKey {
    PoolKey {
        blade: BLADE.into(),
        depth,
        passes,
        intent: CutIntent::Kiss,
    }
}

fn start(force: u8, depth: Option<u8>) -> Start {
    Start {
        machine: CAMEO.into(),
        blade: BLADE.into(),
        blade_depth: depth,
        speed: 5,
        force,
        passes: 1,
        source: "Test".into(),
        worked_out_from: None,
    }
}

fn x0(force: u8) -> f64 {
    (7.0 * f64::from(force)).ln()
}

fn pool_of(m: &Materials, records: &[OwnRecord], k: &PoolKey) -> Pool {
    pool_hidden(m, records, k, &Hidden::default())
}

fn pool_hidden(m: &Materials, records: &[OwnRecord], k: &PoolKey, hidden: &Hidden) -> Pool {
    let ctx = ObsContext {
        materials: m,
        own: records,
        hidden,
        this_machine_id: "m-1",
        this_model: CAMEO,
        now: NOW.parse::<Timestamp>().unwrap(),
    };
    observations(&ctx, &m.material_ref(PRODUCT).unwrap(), k)
}

/// The worked weight of a pool, as the caller of `choose_pool` gives it.
fn worked_weight(p: &Pool) -> f64 {
    p.comparable
        .iter()
        .filter(|o| o.result == Worked && !o.hidden)
        .map(|o| o.weight)
        .sum()
}

/// The suggestion for the product at depth 2 (the fixture report is at
/// depth 1), with the start prior at `f`.
fn suggestion(records: &[OwnRecord], f: u8) -> Suggestion {
    let m = mats();
    let k = key(Some(2), 1);
    let p = pool_of(&m, records, &k);
    let db = Database::from_dir(&fixture()).unwrap();
    let fm = Mapping::force(db.machines[CAMEO].force.as_ref().unwrap()).unwrap();
    let sm = Mapping::speed(db.machines[CAMEO].speed.as_ref().unwrap()).unwrap();
    let s = start(f, Some(2));
    suggest(&SuggestInput {
        pool: &p,
        prior: &Prior {
            normals: vec![start_prior(x0(f))],
        },
        start: Some(&s),
        force: Some(&fm),
        speed: Some(&sm),
        key: &k,
        model: CAMEO,
        machine_name: "Cameo 2",
    })
    .unwrap()
}

#[test]
fn own_worked_at_f_is_the_setting_and_the_suggestion() {
    for f in [4u8, 10, 24, 33] {
        let r = vec![rec("r-1", Send, &at(1, 10), &[(5, f, 1, Worked)], Some(2))];
        let s = active(&r);
        assert_eq!(
            s,
            Setting {
                speed: 5,
                force: f,
                passes: 1,
                blade_depth: Some(2),
                record_id: "r-1".into(),
                at: at(1, 10),
                month: "2026-11".into(),
            }
        );
        assert_eq!(suggestion(&r, f).force, f);
    }
}

#[test]
fn too_shallow_at_the_same_force_ends_it_and_the_suggestion_moves_up() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(2)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(2)),
    ];
    assert_eq!(
        reason(&r),
        "Force 24 was too shallow last time, so FlatCraft suggests a new value."
    );
    let f = suggestion(&r, 24).force;
    assert!(f > 24, "suggestion {f}");
}

#[test]
fn too_shallow_below_keeps_it() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 23, 1, TooShallow)], Some(1)),
    ];
    assert_eq!(active(&r).force, 24);
}

#[test]
fn too_shallow_above_ends_it() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 12, 1, TooShallow)], Some(1)),
    ];
    // The reason names the force that failed, not the setting's.
    assert_eq!(
        reason(&r),
        "Force 12 was too shallow last time, so FlatCraft suggests a new value."
    );
}

#[test]
fn too_deep_below_ends_it() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 9, 1, TooDeep)], Some(1)),
    ];
    assert_eq!(
        reason(&r),
        "Force 9 was too deep last time, so FlatCraft suggests a new value."
    );
    // Too deep above the setting says nothing about it.
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 11, 1, TooDeep)], Some(1)),
    ];
    assert_eq!(active(&r).force, 10);
}

#[test]
fn other_keeps_it() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 1, Other)], Some(1)),
    ];
    assert_eq!(active(&r).force, 24);
}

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

/// The fixture tree in a tempdir with three more reports on the product,
/// each one cut at `force` with blade 1 and `result` ("worked", ...).
fn tree_with(force: u8, result: &str) -> tempfile::TempDir {
    let tree = tempfile::tempdir().unwrap();
    copy(&fixture(), tree.path());
    for name in ["c", "d", "e"] {
        let text = format!(
            "schema = 1\napp = \"0.1.0\"\nproduct = \"{PRODUCT}\"\ntype = \"{TYPE}\"\n\
             machine = \"{CAMEO}\"\nblade = \"{BLADE}\"\nblade_depth = 1\ncut_intent = \"kiss\"\n\
             date = \"2026-11\"\norigin = \"send\"\n\n[[cut]]\nspeed = 5\nforce = {force}\npasses = 1\n\
             result = \"{result}\"\n"
        );
        std::fs::write(
            tree.path()
                .join(format!("reports/{PRODUCT}/2026-11-{name}.toml")),
            text,
        )
        .unwrap();
    }
    tree
}

/// The fixture tree with three more reports, all worked at force 9 with
/// blade 1.
fn tree_with_reports() -> tempfile::TempDir {
    tree_with(9, "worked")
}

fn materials_of(tree: &Path) -> Materials {
    Materials::new(
        vec![Arc::new(Database::from_dir(tree).unwrap())],
        OwnLayer::default(),
    )
}

/// The suggestion for the product at blade 1, one pass, with the product's
/// start value in `m` as the prior.
fn suggestion_in(m: &Materials, records: &[OwnRecord], hidden: &Hidden) -> Suggestion {
    let k = key(Some(1), 1);
    let p = pool_hidden(m, records, &k, hidden);
    let product = m.material_ref(PRODUCT).unwrap();
    let s = product
        .start
        .iter()
        .find(|s| s.machine == CAMEO && start_in_key(s, &k))
        .unwrap()
        .clone();
    let machine = m.machine(CAMEO).unwrap();
    let fm = Mapping::force(machine.force.as_ref().unwrap()).unwrap();
    let sm = Mapping::speed(machine.speed.as_ref().unwrap()).unwrap();
    suggest(&SuggestInput {
        pool: &p,
        prior: &Prior {
            normals: vec![start_prior(x0(s.force))],
        },
        start: Some(&s),
        force: Some(&fm),
        speed: Some(&sm),
        key: &k,
        model: CAMEO,
        machine_name: "Cameo 2",
    })
    .unwrap()
}

#[test]
fn a_new_app_version_never_changes_an_active_setting() {
    // The next version ships another start value and three reports that call
    // force 12 too deep.
    let tree = tree_with(12, "too_deep");
    let product = tree.path().join("products/orafol/oracal-651-eu.toml");
    let text = std::fs::read_to_string(&product).unwrap();
    // Line by line: a Windows checkout may end the lines with \r\n.
    assert!(text.lines().any(|l| l == "force = 9"));
    let changed: Vec<&str> = text
        .lines()
        .map(|l| if l == "force = 9" { "force = 6" } else { l })
        .collect();
    std::fs::write(&product, changed.join("\n") + "\n").unwrap();
    let old = mats();
    let new = materials_of(tree.path());
    assert_eq!(new.material_ref(PRODUCT).unwrap().start[0].force, 6);

    let r = vec![rec("r-1", Send, &at(1, 10), &[(5, 12, 1, Worked)], Some(1))];
    let before = your_setting(&old, &r, &q());
    let after = your_setting(&new, &r, &q());
    assert_eq!(before, after);
    let SettingState::Active(s) = &after else {
        panic!("expected a setting, got {after:?}");
    };
    assert_eq!(
        (s.force, s.blade_depth, s.record_id.as_str()),
        (12, Some(1), "r-1")
    );

    // The update does move the suggestion of a person without a cut. With
    // the cut that worked it stays there, like the setting.
    let hidden = Hidden::default();
    let of = |m: &Materials, r: &[OwnRecord]| suggestion_in(m, r, &hidden).force;
    let (f_old, f_new) = (of(&old, &[]), of(&new, &[]));
    assert!(f_new < f_old, "old {f_old}, new {f_new}");
    assert_eq!((of(&old, &r), of(&new, &r)), (12, 12));
}

#[test]
fn leaving_the_setting_record_out_of_the_fit_keeps_the_setting() {
    let m = mats();
    let r = vec![rec("r-1", Send, &at(1, 10), &[(5, 14, 1, Worked)], Some(1))];
    let mut hidden = Hidden::default();
    hidden.own.insert(("r-1".to_string(), 0));

    // The cut is out of the fit ...
    let shown = suggestion_in(&m, &r, &Hidden::default());
    let left_out = suggestion_in(&m, &r, &hidden);
    assert_eq!((shown.counts.own, shown.counts.hidden), (1, 0));
    assert_eq!(left_out.counts.hidden, 1);
    assert_ne!(left_out.force, 14);
    // ... and still the setting.
    let s = active(&r);
    assert_eq!((s.force, s.record_id.as_str()), (14, "r-1"));
}

#[test]
fn reports_never_move_it() {
    let tree = tree_with_reports();
    let with_reports = Materials::new(
        vec![Arc::new(Database::from_dir(tree.path()).unwrap())],
        OwnLayer::default(),
    );
    assert_eq!(
        with_reports
            .read_only
            .iter()
            .map(|d| d.reports.len())
            .sum::<usize>(),
        5
    );
    let r = vec![rec("r-1", Send, &at(1, 10), &[(5, 20, 1, Worked)], Some(2))];

    // The database with more reports gives exactly the same setting.
    let plain = your_setting(&mats(), &r, &q());
    let more = your_setting(&with_reports, &r, &q());
    assert_eq!(plain, more);
    let SettingState::Active(s) = &more else {
        panic!("expected a setting, got {more:?}");
    };
    assert_eq!((s.blade_depth, s.force), (Some(2), 20));

    // The blade 1 pool has more worked weight, yet the setting picks blade 2.
    let w1 = worked_weight(&pool_of(&with_reports, &r, &key(Some(1), 1)));
    let w2 = worked_weight(&pool_of(&with_reports, &r, &key(Some(2), 1)));
    assert!(w1 > w2, "blade 1 {w1}, blade 2 {w2}");
    let pools = [(key(Some(1), 1), w1), (key(Some(2), 1), w2)];
    let start_key = key(Some(1), 1);
    let pick =
        |st: &SettingState| choose_pool(&q(), st, &pools, Some(&start_key), BLADE, CutIntent::Kiss);
    assert_eq!(pick(&more), key(Some(2), 1));
    assert_eq!(pick(&SettingState::None), key(Some(1), 1));
}

#[test]
fn an_ended_setting_keeps_its_pool_against_heavier_reports() {
    let tree = tree_with_reports();
    let with_reports = Materials::new(
        vec![Arc::new(Database::from_dir(tree.path()).unwrap())],
        OwnLayer::default(),
    );
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 20, 1, Worked)], Some(2)),
        rec("r-2", Send, &at(2, 10), &[(5, 20, 1, TooShallow)], Some(2)),
    ];
    let st = your_setting(&with_reports, &r, &q());
    assert_eq!(
        st,
        SettingState::Ended {
            reason: "Force 20 was too shallow last time, so FlatCraft suggests a new value.".into(),
            pool: key(Some(2), 1),
        }
    );
    let w1 = worked_weight(&pool_of(&with_reports, &r, &key(Some(1), 1)));
    let w2 = worked_weight(&pool_of(&with_reports, &r, &key(Some(2), 1)));
    assert!(w1 > w2, "blade 1 {w1}, blade 2 {w2}");
    let pools = [(key(Some(1), 1), w1), (key(Some(2), 1), w2)];
    let start_key = key(Some(1), 1);
    let k = choose_pool(&q(), &st, &pools, Some(&start_key), BLADE, CutIntent::Kiss);
    assert_eq!(k, key(Some(2), 1));
    // The suggestion comes from the blade 2 pool and moves up from 20.
    assert!(suggestion(&r, 20).force > 20);
}

#[test]
fn the_newest_worked_record_wins_in_any_pool() {
    let mut r: Vec<OwnRecord> = (1..=5)
        .map(|d| {
            rec(
                &format!("old-{d}"),
                Send,
                &at(d, 10),
                &[(5, 9, 1, Worked)],
                Some(1),
            )
        })
        .collect();
    r.push(rec("new", Send, &at(6, 10), &[(3, 15, 2, Worked)], Some(2)));
    let s = active(&r);
    assert_eq!(
        (
            s.blade_depth,
            s.passes,
            s.speed,
            s.force,
            s.record_id.as_str()
        ),
        (Some(2), 2, 3, 15, "new")
    );
    // The newest wins wherever it is in the log.
    r.rotate_right(1);
    assert_eq!(active(&r).record_id, "new");
}

#[test]
fn save_as_my_setting_makes_one_without_a_cut() {
    let r = vec![rec(
        "s-1",
        Saved,
        &at(1, 10),
        &[(4, 11, 1, Worked)],
        Some(1),
    )];
    let s = active(&r);
    assert_eq!((s.speed, s.force, s.record_id.as_str()), (4, 11, "s-1"));
}

#[test]
fn ladder_squares_and_added_results_make_none_and_end_none() {
    let ladder = rec(
        "l-1",
        Ladder,
        &at(1, 10),
        &[
            (5, 10, 1, TooShallow),
            (5, 12, 1, Worked),
            (5, 14, 1, TooDeep),
        ],
        Some(1),
    );
    assert_eq!(state(&[ladder]), SettingState::None);
    let added = rec("a-1", Added, &at(1, 10), &[(5, 12, 1, Worked)], Some(1));
    assert_eq!(state(&[added]), SettingState::None);

    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1)),
        rec("a-1", Added, &at(2, 10), &[(5, 30, 1, TooShallow)], Some(1)),
        rec(
            "l-1",
            Ladder,
            &at(3, 10),
            &[(5, 30, 1, TooShallow)],
            Some(1),
        ),
        rec("l-2", Ladder, &at(4, 10), &[(5, 20, 1, TooDeep)], Some(1)),
    ];
    assert_eq!(active(&r).force, 24);
}

#[test]
fn also_save_as_my_setting_makes_one() {
    let r = vec![
        rec("r-0", Send, &at(1, 10), &[(5, 8, 1, Worked)], Some(1)),
        rec("a-1", Added, &at(2, 10), &[(5, 13, 1, Worked)], Some(1)),
        rec("s-1", Saved, &at(2, 10), &[(5, 13, 1, Worked)], Some(1)),
    ];
    let s = active(&r);
    assert_eq!((s.force, s.record_id.as_str()), (13, "s-1"));
}

#[test]
fn a_step_with_blade_setting_3_does_not_use_a_depth_1_setting() {
    let r = vec![rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1))];
    let mut query = q();
    query.step_depth = Some(3);
    assert_eq!(your_setting(&mats(), &r, &query), SettingState::None);
    query.step_depth = Some(1);
    assert!(matches!(
        your_setting(&mats(), &r, &query),
        SettingState::Active(_)
    ));
}

#[test]
fn a_step_with_passes_uses_only_cuts_with_those_passes() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 10, 2, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 12, 1, Worked)], Some(1)),
    ];
    let mut query = q();
    query.step_passes = Some(2);
    let SettingState::Active(s) = your_setting(&mats(), &r, &query) else {
        panic!("expected a setting");
    };
    assert_eq!((s.force, s.passes), (10, 2));
    query.step_passes = Some(3);
    assert_eq!(your_setting(&mats(), &r, &query), SettingState::None);
}

/// A setting made with one blade is not the setting of another blade in
/// the same machine; with the first blade back it counts again.
#[test]
fn a_setting_counts_only_for_the_blade_in_the_machine() {
    let r = vec![rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1))];
    let mut query = q();
    query.blade = "other-blade";
    assert_eq!(your_setting(&mats(), &r, &query), SettingState::None);
    query.blade = BLADE;
    assert!(matches!(
        your_setting(&mats(), &r, &query),
        SettingState::Active(_)
    ));
}

#[test]
fn use_this_then_worked_makes_the_suggestion_the_new_setting() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 11, 1, Worked)], Some(1)),
    ];
    assert_eq!(active(&r).force, 11);
}

#[test]
fn the_last_worked_cut_of_a_record_counts() {
    let r = vec![rec(
        "r-1",
        Send,
        &at(1, 10),
        &[(5, 9, 1, Worked), (5, 11, 1, Worked), (5, 13, 1, TooDeep)],
        Some(1),
    )];
    assert_eq!(active(&r).force, 11);
}

#[test]
fn deleting_the_setting_record_ends_it() {
    // The removed record never reaches this function (the cut log reader
    // drops it), so the list is empty.
    let r = vec![rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1))];
    assert!(matches!(state(&r), SettingState::Active(_)));
    assert_eq!(state(&[]), SettingState::None);
}

#[test]
fn an_older_record_takes_over_after_the_newer_saved_one_is_deleted() {
    let send = rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1));
    let saved = rec("s-1", Saved, &at(2, 10), &[(5, 12, 1, Worked)], Some(1));
    assert_eq!(active(&[send.clone(), saved]).force, 12);
    assert_eq!(active(&[send]).force, 10);
}

#[test]
fn the_reason_line_goes_after_the_next_own_rating() {
    let mut r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(1)),
    ];
    assert!(matches!(state(&r), SettingState::Ended { .. }));
    r.push(rec("r-3", Send, &at(3, 10), &[(5, 26, 1, Worked)], Some(1)));
    let s = active(&r);
    assert_eq!((s.force, s.record_id.as_str()), (26, "r-3"));
}

#[test]
fn the_reason_line_goes_after_any_later_own_record_without_a_fall_back() {
    let base = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(1)),
    ];
    for later in [
        rec("l-1", Ladder, &at(3, 10), &[(5, 26, 1, Worked)], Some(1)),
        rec("a-1", Added, &at(3, 10), &[(5, 26, 1, Worked)], Some(1)),
        rec("r-3", Send, &at(3, 10), &[(5, 28, 1, TooDeep)], Some(1)),
    ] {
        let mut r = base.clone();
        r.push(later);
        // No reason any more, and no fall back to the older setting.
        assert_eq!(state(&r), SettingState::None);
    }
}

#[test]
fn an_older_failure_never_ends_a_newer_setting() {
    let r = vec![
        rec("r-1", Send, &at(1, 10), &[(5, 24, 1, TooShallow)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 1, Worked)], Some(1)),
    ];
    assert_eq!(active(&r).force, 24);
}

#[test]
fn a_failure_in_another_pool_with_other_values_or_on_another_machine_does_not_end_it() {
    let setting = rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1));
    let mut other_machine = rec("r-9", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(1));
    other_machine.local.machine_id = "m-2".into();
    let mut other_blade = rec("r-8", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(1));
    other_blade.record.blade = "other-blade".into();
    let mut other_intent = rec("r-7", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(1));
    other_intent.record.cut_intent = CutIntent::Through;
    for later in [
        rec("r-2", Send, &at(2, 10), &[(4, 24, 1, TooShallow)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 2, TooShallow)], Some(1)),
        rec("r-2", Send, &at(2, 10), &[(5, 24, 1, TooShallow)], Some(2)),
        other_machine,
        other_blade,
        other_intent,
    ] {
        assert_eq!(active(&[setting.clone(), later]).force, 24);
    }
}

#[test]
fn another_machine_makes_no_setting_here() {
    let mut r = rec("r-1", Send, &at(1, 10), &[(5, 24, 1, Worked)], Some(1));
    r.local.machine_id = "m-2".into();
    assert_eq!(state(&[r]), SettingState::None);
}

#[test]
fn newest_is_by_time_not_by_text() {
    // 01:00 at +05:00 is 20:00 UTC the day before, so the UTC record is newer.
    let r = vec![
        rec(
            "utc",
            Send,
            "2026-11-01T22:00:00Z",
            &[(5, 10, 1, Worked)],
            Some(1),
        ),
        rec(
            "east",
            Send,
            "2026-11-02T01:00:00+05:00",
            &[(5, 12, 1, Worked)],
            Some(1),
        ),
    ];
    assert_eq!(active(&r).record_id, "utc");
}

const OWN_ORACAL: &str = "id = \"own-oracal-1a2b\"\ntype = \"adhesive-vinyl-permanent\"\nbrand = \"ORAFOL\"\nproduct = \"My 651\"\nthickness_um = 70\n";

#[test]
fn a_linked_own_product_counts_for_the_shipped_id() {
    let dir = tempfile::tempdir().unwrap();
    let path = dir
        .path()
        .join(OWN_DIR)
        .join("products/own-oracal-1a2b.toml");
    std::fs::create_dir_all(path.parent().unwrap()).unwrap();
    std::fs::write(path, OWN_ORACAL).unwrap();
    let links = [("own-oracal-1a2b".to_string(), PRODUCT.to_string())]
        .into_iter()
        .collect();
    own::save_links(dir.path(), &links).unwrap();
    let m = Materials::new(
        vec![Arc::new(Database::from_dir(&fixture()).unwrap())],
        OwnLayer::load(dir.path()),
    );
    let mut setting = rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1));
    setting.local.material = "own-oracal-1a2b".into();
    let mut fail = rec("r-2", Send, &at(2, 10), &[(5, 10, 1, TooShallow)], Some(1));
    fail.local.material = "own-oracal-1a2b".into();

    let r = vec![setting.clone()];
    assert!(matches!(
        your_setting(&m, &r, &q()),
        SettingState::Active(_)
    ));
    // Asked with the own id, it reads as the shipped id too.
    let own_q = SettingQuery {
        material: "own-oracal-1a2b",
        ..q()
    };
    assert!(matches!(
        your_setting(&m, &r, &own_q),
        SettingState::Active(_)
    ));
    // A failure on the own id ends the setting of the shipped id.
    assert!(matches!(
        your_setting(&m, &[setting.clone(), fail], &q()),
        SettingState::Ended { .. }
    ));
    // Without the link they are different materials.
    assert_eq!(your_setting(&mats(), &[setting], &q()), SettingState::None);
}

#[test]
fn the_type_setting_hint() {
    let mut r = rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1));
    r.local.material = TYPE.into();
    r.record.product = String::new();
    let records = vec![r];
    assert_eq!(state(&records), SettingState::None);
    assert_eq!(
        type_setting_hint(&records, TYPE, "Adhesive vinyl (permanent)", "m-1", BLADE).as_deref(),
        Some("You have a setting for Adhesive vinyl (permanent): speed 5, force 10.")
    );
    assert_eq!(
        type_setting_hint(&records, TYPE, "Adhesive vinyl (permanent)", "m-2", BLADE),
        None
    );
    // A setting on the product is no setting on the type.
    let product = vec![rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(1))];
    assert_eq!(
        type_setting_hint(&product, TYPE, "Adhesive vinyl (permanent)", "m-1", BLADE),
        None
    );
}

#[test]
fn the_pool_follows_the_setting_then_the_most_worked_weight() {
    let kiss = CutIntent::Kiss;
    let setting = active(&[rec("r-1", Send, &at(1, 10), &[(5, 10, 1, Worked)], Some(2))]);
    let active_state = SettingState::Active(setting);
    let pools = [
        (key(Some(1), 1), 5.0),
        (key(Some(2), 1), 0.5),
        (key(Some(3), 2), 2.0),
    ];
    let start_key = key(Some(1), 1);

    // No step values, a setting at depth 2: its pool, though depth 1 weighs more.
    assert_eq!(
        choose_pool(&q(), &active_state, &pools, Some(&start_key), BLADE, kiss),
        key(Some(2), 1)
    );
    // No setting: the most worked weight.
    assert_eq!(
        choose_pool(
            &q(),
            &SettingState::None,
            &pools,
            Some(&start_key),
            BLADE,
            kiss
        ),
        key(Some(1), 1)
    );
    // An ended setting keeps its pool while its blade and intent are in use.
    let ended = SettingState::Ended {
        reason: "x".into(),
        pool: key(Some(2), 1),
    };
    assert_eq!(
        choose_pool(&q(), &ended, &pools, Some(&start_key), BLADE, kiss),
        key(Some(2), 1)
    );
    assert_eq!(
        choose_pool(
            &q(),
            &ended,
            &pools,
            Some(&start_key),
            BLADE,
            CutIntent::Through
        ),
        PoolKey {
            intent: CutIntent::Through,
            ..start_key.clone()
        }
    );
    // A tie: fewer passes, then lower depth.
    let tie = [
        (key(Some(3), 2), 2.0),
        (key(Some(2), 1), 2.0),
        (key(Some(1), 1), 2.0),
    ];
    assert_eq!(
        choose_pool(&q(), &SettingState::None, &tie, None, BLADE, kiss),
        key(Some(1), 1)
    );
    let tie = [(key(Some(1), 2), 2.0), (key(Some(3), 1), 2.0)];
    assert_eq!(
        choose_pool(&q(), &SettingState::None, &tie, None, BLADE, kiss),
        key(Some(3), 1)
    );
    // No cuts: the start's key.
    let start_key = key(Some(4), 2);
    assert_eq!(
        choose_pool(
            &q(),
            &SettingState::None,
            &[],
            Some(&start_key),
            BLADE,
            kiss
        ),
        start_key
    );
    assert_eq!(
        choose_pool(
            &q(),
            &SettingState::None,
            &[(key(Some(1), 1), 0.0)],
            Some(&start_key),
            BLADE,
            kiss
        ),
        start_key
    );
    // No cuts and no start: no depth, one pass.
    assert_eq!(
        choose_pool(&q(), &SettingState::None, &[], None, BLADE, kiss),
        key(None, 1)
    );
}

#[test]
fn the_step_values_win_in_the_pool_choice() {
    let kiss = CutIntent::Kiss;
    let pools = [
        (key(Some(1), 1), 5.0),
        (key(Some(3), 2), 2.0),
        (key(Some(3), 1), 1.0),
    ];
    let mut query = q();
    query.step_depth = Some(3);
    assert_eq!(
        choose_pool(&query, &SettingState::None, &pools, None, BLADE, kiss),
        key(Some(3), 2)
    );
    query.step_passes = Some(1);
    assert_eq!(
        choose_pool(&query, &SettingState::None, &pools, None, BLADE, kiss),
        key(Some(3), 1)
    );
    // A step value with no cuts: the step's value over the start's.
    let mut query = q();
    query.step_depth = Some(5);
    assert_eq!(
        choose_pool(
            &query,
            &SettingState::None,
            &pools,
            Some(&key(Some(1), 1)),
            BLADE,
            kiss
        ),
        key(Some(5), 1)
    );
    // Pools of another blade or intent are never picked.
    let foreign = [(
        PoolKey {
            blade: "other-blade".into(),
            depth: Some(2),
            passes: 1,
            intent: kiss,
        },
        9.0,
    )];
    assert_eq!(
        choose_pool(
            &q(),
            &SettingState::None,
            &foreign,
            Some(&key(Some(1), 1)),
            BLADE,
            kiss
        ),
        key(Some(1), 1)
    );
}

#[test]
fn the_other_pool_note() {
    assert_eq!(
        other_pool_note(&key(Some(3), 1), &key(Some(1), 1)),
        "No cuts with blade 3 yet. This is FlatCraft's first guess for blade 3."
    );
    assert_eq!(
        other_pool_note(&key(Some(1), 2), &key(Some(1), 1)),
        "No cuts with 2 passes yet. This is FlatCraft's first guess for 2 passes."
    );
    assert_eq!(
        other_pool_note(&key(None, 1), &key(Some(1), 1)),
        "No cuts without a blade setting yet. This is FlatCraft's first guess without one."
    );
}
