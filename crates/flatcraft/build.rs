//! On Windows, puts the app icon into flatcraft.exe, so Explorer, the
//! taskbar and shortcuts show it. Other platforms need nothing here: the
//! Mac app gets its icon from the bundle (.github/scripts/macos-app.sh).

fn main() {
    println!("cargo::rerun-if-changed=build.rs");
    #[cfg(windows)]
    windows_icon();
}

#[cfg(windows)]
fn windows_icon() {
    if std::env::var("CARGO_CFG_TARGET_OS").as_deref() != Ok("windows") {
        return;
    }
    let manifest = std::path::PathBuf::from(std::env::var_os("CARGO_MANIFEST_DIR").unwrap());
    let icon = manifest
        .join("../../assets/branding/icon/export/io.github.jordiboehme.flatcraft.ico")
        .canonicalize()
        .expect("the app icon exists");
    println!("cargo::rerun-if-changed={}", icon.display());
    // A resource script with the absolute path, so it does not depend on
    // the folder the resource compiler runs in. canonicalize gives the
    // \\?\ form, which rc does not take, so that prefix goes.
    let path = icon.display().to_string();
    let path = path
        .strip_prefix(r"\\?\")
        .unwrap_or(&path)
        .replace('\\', "\\\\");
    let out = std::path::PathBuf::from(std::env::var_os("OUT_DIR").unwrap());
    let rc = out.join("flatcraft.rc");
    std::fs::write(&rc, format!("1 ICON \"{path}\"\n")).expect("OUT_DIR is writable");
    embed_resource::compile(&rc, embed_resource::NONE)
        .manifest_optional()
        .expect("the icon resource compiles");
}
