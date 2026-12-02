//! Helpers shared by the engine tests: a session on two tempdirs (the
//! config dir and the output folder) and a command run that panics with
//! the command's id.

#![allow(dead_code, reason = "each test file uses only some of the helpers")]

use flatcraft_device::ProfileStore;
use flatcraft_engine::prefs::Preferences;
use flatcraft_engine::session::{Origin, Session};
use serde_json::Value;

/// The config dir and the output folder of a test session.
pub struct Dirs {
    pub config: tempfile::TempDir,
    pub out: tempfile::TempDir,
}

pub fn dirs() -> Dirs {
    Dirs {
        config: tempfile::tempdir().unwrap(),
        out: tempfile::tempdir().unwrap(),
    }
}

/// A session on `d`: profiles from the config dir, output to `d.out`.
pub fn session(d: &Dirs) -> Session {
    let profiles = ProfileStore::load(d.config.path()).unwrap();
    flatcraft_engine::machines::Machines::seeded(Some(d.out.path().to_path_buf()))
        .save(d.config.path())
        .unwrap();
    let prefs = Preferences::default();
    Session::new(profiles, prefs, false, d.config.path().to_path_buf())
}

/// Runs `id` as the person and returns its result.
pub fn run(s: &mut Session, id: &str, params: Value) -> Value {
    s.execute(id, params, Origin::User)
        .unwrap_or_else(|e| panic!("{id} failed: {e}"))
}
