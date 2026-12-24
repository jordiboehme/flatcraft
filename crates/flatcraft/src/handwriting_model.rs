//! Where the handwriting model is.

use std::ffi::OsString;
use std::path::{Path, PathBuf};

/// The model FlatCraft ships with. A new one gets a new name.
const FILE: &str = "handwriting/ductus-base-1.fchw";

/// The model file of the program `exe`: the one `env` names (the variable
/// `FLATCRAFT_HANDWRITING_MODEL`, which only `main` reads); else the one
/// that ships with the program, in `Contents/Resources` of the app on macOS
/// and beside the program elsewhere; in a debug build at last the one in
/// `target/handwriting` of the repository. The file may not be there.
pub fn handwriting_model(exe: &Path, env: Option<OsString>) -> PathBuf {
    if let Some(path) = env.filter(|p| !p.is_empty()) {
        return path.into();
    }
    // Homebrew may link the program from another folder.
    let exe = std::fs::canonicalize(exe).unwrap_or_else(|_| exe.into());
    let folder = exe.parent().unwrap_or(Path::new(""));
    let shipped = match cfg!(target_os = "macos") {
        true => folder.parent().unwrap_or(folder).join("Resources"),
        false => folder.into(),
    }
    .join(FILE);
    if cfg!(debug_assertions) && !shipped.is_file() {
        return Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../target")
            .join(FILE);
    }
    shipped
}
