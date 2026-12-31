//! FlatCraft engine: session, preferences and the command registry that the
//! GUI, the MCP server and tests share.

/// The way to report a bug, as a literal (see [`session::REPORT`]):
/// usable in `concat!` for a constant text that ends with it.
#[macro_export]
macro_rules! report_issue {
    () => {
        "Please report it at https://github.com/jordiboehme/flatcraft/issues."
    };
}

/// Writes a line to stderr like `eprintln!`, which panics when nobody reads
/// it any more (`flatcraft mcp --window` after its client went away). For
/// everything that runs while a job ends.
macro_rules! say_on_stderr {
    ($($arg:tt)*) => {{
        use std::io::Write as _;
        let _ = writeln!(std::io::stderr(), $($arg)*);
    }};
}

pub mod assistant;
pub mod auto_group;
pub mod basic_shape;
pub mod begun;
#[cfg(feature = "bench")]
pub mod bench;
pub mod bridge;
pub mod by_shape;
pub mod calibrate;
pub mod clipboard;
pub mod colours;
pub mod commands;
pub mod cut_list;
pub mod cutgeom;
pub mod cutlog;
pub mod debug_export;
pub mod debug_report;
pub mod destination;
pub mod devices;
pub mod earlier;
pub mod export;
mod file_watch;
pub mod gate;
pub mod handwriting;
pub mod import_look;
pub mod in_use;
pub mod job;
pub mod job_picture;
pub mod jobs;
pub mod journal;
pub mod lasso;
pub mod line_styles;
pub mod locks;
pub mod machine_preset;
pub mod machine_tools;
pub mod machines;
pub mod machines_problem;
mod machines_watch;
pub mod materials;
mod memo;
pub mod mirror;
pub mod offset;
pub mod outlines;
pub mod paste;
pub mod patterns;
pub mod placement;
pub mod prefs;
pub mod preview;
pub mod projection;
pub mod recall;
mod recent;
pub mod recovery;
pub mod registry;
pub mod report;
pub mod roll;
pub mod save_file;
pub mod save_offer;
pub mod session;
pub mod shape_pack;
pub mod shapes;
pub mod sheet;
pub mod simulate;
pub mod snapping;
pub mod start;
pub mod step_tools;
pub mod steps;
pub mod test_project;
pub mod text;
pub mod thumbnails;
pub mod troubleshoot;
pub mod unlocked;

pub use job::JobResult;
pub use prefs::Preferences;
pub use registry::Command;
pub use session::{CommandError, DocState, JobSummary, Origin, Session};
