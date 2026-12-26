//! The notice about a machines file that cannot be read.

use crate::common;
use common::RunPlan;

use std::sync::{Arc, Mutex};

use common::{AppHarness, FakeRevealer, app, harness_with};
use egui::accesskit::Role;
use egui_kittest::kittest::Queryable as _;
use flatcraft::ui::files::show_in_label;
use flatcraft::ui::machines_notice::TITLE;
use flatcraft::ui::toasts::CLOSE_NAME;
use flatcraft_device::ProfileStore;
use flatcraft_engine::machines::{FILE_NAME, Machines};
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::Session;
use flatcraft_mcp::SharedSession;

const DAMAGED: &str = "[[machine]]\nname = \n";

struct Rig {
    h: AppHarness,
    s: SharedSession,
    revealed: FakeRevealer,
    dir: tempfile::TempDir,
}

/// A window on a config dir whose machines file holds `file`.
fn rig(file: Option<&str>) -> Rig {
    let dir = tempfile::tempdir().unwrap();
    Machines::seeded(None).save(dir.path()).unwrap();
    if let Some(text) = file {
        std::fs::write(dir.path().join(FILE_NAME), text).unwrap();
    }
    let profiles = ProfileStore::load(&dir.path().join("profiles")).unwrap();
    let s = Session::with_finder(
        profiles,
        Preferences::default(),
        true,
        dir.path().to_path_buf(),
        Arc::new(flatcraft_device::link::fake::FakeFinder::new(Vec::new())),
    );
    let s = Arc::new(Mutex::new(s));
    let revealed = FakeRevealer::default();
    let r = revealed.clone();
    let h = harness_with(&dir, s.clone(), move |a| a.with_revealer(r));
    Rig {
        h,
        s,
        revealed,
        dir,
    }
}

impl Rig {
    /// The file gets `text`, and the session looks at it.
    fn file(&mut self, text: &str) {
        std::fs::write(self.dir.path().join(FILE_NAME), text).unwrap();
        self.s.lock().unwrap().follow_tools();
        self.h.run_plan();
    }

    /// The title and the text of every notice.
    fn notices(&self) -> Vec<(String, String)> {
        (app(&self.h).ui.toasts.iter())
            .map(|t| (t.text.clone(), t.detail.clone().unwrap_or_default()))
            .collect()
    }

    fn text(&self) -> String {
        let all = self.notices();
        assert_eq!(all.len(), 1, "{all:?}");
        assert_eq!(all[0].0, TITLE);
        all[0].1.clone()
    }
}

#[test]
fn a_damaged_file_at_start_is_said_until_closed() {
    let mut r = rig(Some(DAMAGED));
    let today = jiff::ZonedDateTime::now().date();
    assert_eq!(
        r.text(),
        format!(
            "The file with your machines is damaged, so you see the default ones. Your file is still there: repair it or put back a copy.\n\nChanges to machines are not saved until then. A copy of the damaged file is beside it: machines.damaged-{today}.toml"
        )
    );
    // The technical reason is in the button's card, not in the text.
    assert!(r.h.query_by_label_contains("line 2, column").is_none());
    let button = r.h.get_by_role_and_label(Role::Button, show_in_label());
    button.hover();
    r.h.run_plan();
    r.h.run_plan();
    r.h.get_by_label_contains("line 2, column");
    r.h.get_by_role_and_label(Role::Button, show_in_label())
        .click();
    r.h.run_plan();
    assert_eq!(
        *r.revealed.0.lock().unwrap(),
        [r.dir.path().join(FILE_NAME)]
    );
    // Still there after the click, and after a long time.
    assert_eq!(r.notices().len(), 1);
    assert_eq!(app(&r.h).ui.toasts[0].lifetime(), None);
    r.h.get_by_role_and_label(Role::Button, CLOSE_NAME).click();
    r.h.run_plan();
    r.h.run_plan();
    assert_eq!(r.notices(), [], "closed stays closed");
    // The same file, saved once more, is the same problem.
    r.file(DAMAGED);
    assert_eq!(r.notices(), []);
}

#[test]
fn a_repaired_file_takes_the_notice_away_and_a_new_damage_brings_it_back() {
    let mut r = rig(None);
    assert_eq!(r.notices(), []);
    let good = std::fs::read_to_string(r.dir.path().join(FILE_NAME)).unwrap();
    r.file(DAMAGED);
    assert!(
        r.text().starts_with(
            "The file with your machines is damaged, so you see the ones from before."
        ),
        "{}",
        r.text()
    );
    r.file(&good);
    assert_eq!(r.notices(), []);
    r.file(DAMAGED);
    assert_eq!(r.notices().len(), 1);
}

#[test]
fn a_folder_of_that_name_gets_its_own_words() {
    let mut r = rig(None);
    std::fs::remove_file(r.dir.path().join(FILE_NAME)).unwrap();
    std::fs::create_dir(r.dir.path().join(FILE_NAME)).unwrap();
    r.s.lock().unwrap().follow_tools();
    r.h.run_plan();
    assert_eq!(
        r.text(),
        "There is a folder where the file with your machines should be, so you see the ones from before. Move that folder away and put your file back.\n\nChanges to machines are not saved until then."
    );
}
