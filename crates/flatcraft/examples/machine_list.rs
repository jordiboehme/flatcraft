//! Rewrites the Supported machines list in README.md from the presets.
//!
//! `cargo run -p flatcraft --example machine_list`

use std::path::Path;

use flatcraft::machine_list::{END, START, readme_block, replace_between};

fn update(path: &Path, block: &str) -> Result<(), String> {
    let doc = std::fs::read_to_string(path).map_err(|e| format!("{}: {e}", path.display()))?;
    let new =
        replace_between(&doc, START, END, block).map_err(|e| format!("{}: {e}", path.display()))?;
    if new == doc {
        println!("{} is up to date", path.display());
    } else {
        std::fs::write(path, new).map_err(|e| format!("{}: {e}", path.display()))?;
        println!("updated {}", path.display());
    }
    Ok(())
}

fn main() -> Result<(), String> {
    let root = Path::new(env!("CARGO_MANIFEST_DIR")).join("../..");
    update(&root.join("README.md"), &readme_block())
}
