//! A material database with cut reports and a cut log with own cuts, so
//! the Materials window has something in every part: dots on the graph,
//! a setting, reports to hide, results to delete. Used by the card walk
//! of the window and by the README shots.

use std::path::Path;
use std::sync::Arc;

use flatcraft_engine::machines::MachineId;
use flatcraft_engine::materials::{AddedResult, Backing, CutValues, SaveFrom, Through};
use flatcraft_materials::{Database, Materials};
use flatcraft_mcp::SharedSession;

pub const PAPER: &str = "copy-paper";
pub const VINYL_651: &str = "orafol-oracal-651-eu";

/// Three report files: a ladder and a saved setting of ORACAL 651 (EU), and
/// a ladder of copy paper for the type only. All cut on a Cameo 2.
const REPORTS: [(&str, &str); 3] = [
    (
        "reports/orafol-oracal-651-eu/2026-11-ladder.toml",
        "schema = 1\napp = \"0.1.0\"\nproduct = \"orafol-oracal-651-eu\"\n\
         type = \"adhesive-vinyl-permanent\"\nreported_as = \"Oracal 651 gloss white\"\n\
         machine = \"silhouette-cameo-2\"\nmapping = \"2026-11-30\"\n\
         blade = \"silhouette-ratchet\"\nblade_depth = 1\ncut_intent = \"kiss\"\n\
         date = \"2026-11\"\norigin = \"ladder\"\n\n\
         [[cut]]\nspeed = 6\nforce = 8\npasses = 1\nresult = \"too_shallow\"\n\n\
         [[cut]]\nspeed = 6\nforce = 10\npasses = 1\nresult = \"worked\"\n\n\
         [[cut]]\nspeed = 6\nforce = 11\npasses = 1\nresult = \"worked\"\n\n\
         [[cut]]\nspeed = 6\nforce = 15\npasses = 1\nresult = \"too_deep\"\n",
    ),
    (
        "reports/orafol-oracal-651-eu/2026-10-sign.toml",
        "schema = 1\napp = \"0.1.0\"\nproduct = \"orafol-oracal-651-eu\"\n\
         type = \"adhesive-vinyl-permanent\"\nreported_as = \"Oracal 651 matt black\"\n\
         machine = \"silhouette-cameo-2\"\nmapping = \"2026-11-30\"\n\
         blade = \"silhouette-ratchet\"\nblade_depth = 1\ncut_intent = \"kiss\"\n\
         date = \"2026-10\"\norigin = \"saved\"\n\n\
         [[cut]]\nspeed = 4\nforce = 9\npasses = 1\nresult = \"worked\"\n",
    ),
    (
        "reports/_type/copy-paper/2026-11-office.toml",
        "schema = 1\napp = \"0.1.0\"\ntype = \"copy-paper\"\n\
         reported_as = \"80 g office paper\"\nmachine = \"silhouette-cameo-2\"\n\
         mapping = \"2026-11-30\"\nblade = \"silhouette-ratchet\"\nblade_depth = 2\n\
         cut_intent = \"through\"\ndate = \"2026-11\"\norigin = \"ladder\"\n\n\
         [[cut]]\nspeed = 5\nforce = 6\npasses = 1\nresult = \"too_shallow\"\n\n\
         [[cut]]\nspeed = 5\nforce = 9\npasses = 1\nresult = \"worked\"\n\n\
         [[cut]]\nspeed = 5\nforce = 12\npasses = 1\nresult = \"worked\"\n\n\
         [[cut]]\nspeed = 5\nforce = 17\npasses = 1\nresult = \"too_deep\"\n",
    ),
];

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

/// The shipped material data with the three reports above, in place of
/// the session's database. The person's own layer stays.
pub fn with_reports(s: &SharedSession) {
    let tree = tempfile::tempdir().unwrap();
    let shipped = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../materials");
    copy(&shipped, tree.path());
    for (path, text) in REPORTS {
        let file = tree.path().join(path);
        std::fs::create_dir_all(file.parent().unwrap()).unwrap();
        std::fs::write(file, text).unwrap();
    }
    let db = Database::from_dir(tree.path()).unwrap();
    let mut g = s.lock().unwrap();
    let own = g.materials.data.own.clone();
    g.replace_materials(Materials::new(vec![Arc::new(db)], own));
}

/// The first seeded machine: File Output, a Cameo 2 by its preset.
pub fn file_output(s: &SharedSession) -> MachineId {
    s.lock().unwrap().machines.list[0].id.clone()
}

/// A result of `material` at `force` written down by hand.
pub fn add(
    s: &SharedSession,
    material: &str,
    depth: u8,
    force: u8,
    through: Through,
    backing: Option<Backing>,
) {
    let machine = file_output(s);
    s.lock()
        .unwrap()
        .add_result(AddedResult {
            material: material.into(),
            machine,
            blade: None,
            blade_depth: Some(depth),
            speed: 5,
            force,
            passes: 1,
            through,
            backing,
            month: "2026-11".into(),
            also_my_setting: false,
        })
        .unwrap();
}

/// Own cuts of copy paper (too shallow, two that worked, then speed 5 and
/// force 11 saved as the setting) and of ORACAL 651 (EU) (one that worked,
/// one too deep), all on File Output. The reports and cuts of ORACAL 651
/// move its suggestion off its start value, so the two marks do not sit
/// on one spot.
pub fn own_cuts(s: &SharedSession) {
    add(s, PAPER, 2, 7, Through::No, None);
    add(s, PAPER, 2, 10, Through::Yes, None);
    add(s, PAPER, 2, 11, Through::Yes, None);
    // Neither at the start value nor at the suggestion: one mark would hide
    // the other.
    add(s, VINYL_651, 1, 8, Through::Yes, Some(Backing::No));
    add(s, VINYL_651, 1, 13, Through::Yes, Some(Backing::Yes));
    let machine = file_output(s);
    s.lock()
        .unwrap()
        .save_as_my_setting(
            PAPER,
            &machine,
            CutValues {
                speed: 5,
                force: 11,
                passes: 1,
                blade_depth: Some(2),
            },
            SaveFrom::Job { force_typed: true },
        )
        .unwrap();
}

/// The day every cut in the shots seems to be from.
#[allow(dead_code, reason = "only the screenshots use it")]
pub const SHOT_DAY: &str = "2026-12-03";

/// Moves every cut and setting of today in the cut log to [`SHOT_DAY`]
/// (and this month's records to its month), so the README shots read
/// the same on any day they are made. Only the file changes; the session
/// reads it again because its size stays and its time moves.
#[allow(dead_code, reason = "only the screenshots use it")]
pub fn pin_days(s: &SharedSession) {
    let path = {
        let g = s.lock().unwrap();
        flatcraft_engine::cutlog::path(&g.config_dir)
    };
    let now = flatcraft_engine::cutlog::now();
    let (today, month) = (&now[..10], &now[..7]);
    let text = std::fs::read_to_string(&path).unwrap();
    let pinned = text.replace(today, SHOT_DAY).replace(month, &SHOT_DAY[..7]);
    std::thread::sleep(std::time::Duration::from_millis(20));
    std::fs::write(&path, pinned).unwrap();
}
