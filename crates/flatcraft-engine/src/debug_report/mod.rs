//! The debug report: a zip a person can attach to an issue. This module
//! holds the build id, the system line and the redactor every report text
//! goes through.

pub mod redact;
pub mod timeline;

pub use redact::{MIN_TEXT_NEEDLE, Redactor, SERIAL_MARK};

/// The build id: `FLATCRAFT_BUILD` at compile time (a release build sets
/// it for the whole build step), else "dev".
pub const BUILD: &str = match option_env!("FLATCRAFT_BUILD") {
    Some(b) => b,
    None => "dev",
};

/// The system FlatCraft runs on, as the bug form's "System" field shows
/// it: "macOS aarch64".
pub fn system_line() -> String {
    format!(
        "{} {}",
        match std::env::consts::OS {
            "macos" => "macOS",
            "windows" => "Windows",
            "linux" => "Linux",
            other => other,
        },
        std::env::consts::ARCH
    )
}

/// The file name of a report made on `date` (`YYYY-MM-DD`).
pub fn file_name(date: &str) -> String {
    format!("flatcraft-debug-report-{date}.zip")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn the_file_name_carries_the_date() {
        assert_eq!(
            file_name("2026-12-18"),
            "flatcraft-debug-report-2026-12-18.zip"
        );
    }
}
