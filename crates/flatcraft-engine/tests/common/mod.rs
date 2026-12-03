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

/// A traced-looking design: each ring is a path of its own, as `trace.rs`
/// gives. Body 0..80 x 0..50; a window hole 5..25 x 5..25 with an island
/// 10..20 x 10..20 in it; a belly hole 30..50 x 40..46, 4 mm above the
/// bottom edge; an open stroked line from 60,10 to 75,10.
pub const DONKEY: &str = r##"<svg xmlns="http://www.w3.org/2000/svg" width="100mm" height="60mm" viewBox="0 0 100 60">
<path d="M0 0H80V50H0Z" fill="#000"/>
<path d="M5 5H25V25H5Z" fill="#000"/>
<path d="M10 10H20V20H10Z" fill="#000"/>
<path d="M30 40H50V46H30Z" fill="#000"/>
<path d="M60 10L75 10" fill="none" stroke="#000" stroke-width="0.5"/>
</svg>"##;

/// One path, two subpaths, even-odd: an "O".
pub const LETTER_O: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path fill-rule="evenodd" d="M0 0H20V20H0Z M5 5V15H15V5Z"/></svg>"#;

/// One non-zero path whose inner ring runs the same way: painted solid.
pub const SAME_WAY: &str = r#"<svg xmlns="http://www.w3.org/2000/svg" width="20mm" height="20mm" viewBox="0 0 20 20"><path d="M0 0H20V20H0Z M5 5H15V15H5Z"/></svg>"#;

/// Imports `svg` as an object named `name` and returns its id.
pub fn import_svg(s: &mut Session, name: &str, svg: &str) -> u64 {
    run(
        s,
        "object.import_svg",
        serde_json::json!({ "svg": svg, "name": name }),
    )["id"]
        .as_u64()
        .unwrap()
}
