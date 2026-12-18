//! The list of supported machines, built from the system plotter presets.
//!
//! The README holds the list between [`START`] and [`END`].
//! `cargo run -p flatcraft --example machine_list` rewrites it, and
//! `tests/supported_machines.rs` fails when it is out of date.

use flatcraft_device::presets::{Connection, summaries};

/// The line before the generated list.
pub const START: &str = "<!-- machines:start -->";
/// The line after the generated list.
pub const END: &str = "<!-- machines:end -->";

/// The issue form for a plotter report. Every untested row links to it.
pub const PLOTTER_FORM: &str =
    "https://github.com/jordiboehme/flatcraft/issues/new?template=plotter_support.yml";

/// How far a listed machine is known to work.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Status {
    /// Someone cut with it.
    Tested,
    /// FlatCraft speaks its language, but nobody has cut with it yet.
    Untested,
    /// A file for the maker's own cutting app.
    FileExport,
    /// A generic HPGL file.
    AnyHpglCutter,
}

impl Status {
    pub fn label(self) -> &'static str {
        match self {
            Status::Tested => "Tested",
            Status::Untested => "Untested",
            Status::FileExport => "File export",
            Status::AnyHpglCutter => "Works with any cutter that reads HPGL files",
        }
    }
}

/// One line of the list.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MachineRow {
    pub vendor: String,
    pub model: String,
    pub connection: &'static str,
    pub status: Status,
    pub preset_id: String,
}

/// Every system preset a person can use, sorted by vendor, model and
/// connection. Developer presets and the test machine stay out.
///
/// A GPGL file preset is as tested as the USB plotter of the same vendor and
/// model: the store does not pass `tested` down an `inherits` chain, but the
/// file holds the bytes that plotter gets.
pub fn rows() -> Vec<MachineRow> {
    let all = summaries();
    let tested_usb = |vendor: &str, model: &str| {
        all.iter().any(|u| {
            u.connection == Connection::UsbGpgl
                && u.tested
                && u.vendor == vendor
                && u.model == model
        })
    };
    let mut rows: Vec<MachineRow> = all
        .iter()
        .filter(|&s| !s.developer && s.connection != Connection::Test)
        .cloned()
        .map(|s| {
            let connection = match s.connection {
                Connection::UsbGpgl | Connection::UsbHpglPrinter => "USB",
                Connection::GpglFile | Connection::HpglFile => "File Output",
                Connection::Export => "File for the maker's app",
                Connection::Test => unreachable!("filtered out above"),
            };
            let status = match s.connection {
                Connection::Export => Status::FileExport,
                Connection::HpglFile => Status::AnyHpglCutter,
                _ if s.tested => Status::Tested,
                Connection::GpglFile if tested_usb(&s.vendor, &s.model) => Status::Tested,
                _ => Status::Untested,
            };
            MachineRow {
                vendor: s.vendor,
                model: s.model,
                connection,
                status,
                preset_id: s.id.to_string(),
            }
        })
        .collect();
    rows.sort_by(|a, b| {
        (&a.vendor, &a.model, a.connection).cmp(&(&b.vendor, &b.model, b.connection))
    });
    rows
}

/// The README list (Markdown, without the markers).
pub fn readme_block() -> String {
    rows_to_readme(&rows())
}

/// The site list (HTML, without the markers).
pub fn site_block() -> String {
    rows_to_site(&rows())
}

fn md_cell(s: &str) -> String {
    s.replace('|', "\\|")
}

fn md_status(status: Status) -> String {
    match status {
        Status::Untested => format!("[{}]({PLOTTER_FORM})", status.label()),
        _ => status.label().to_string(),
    }
}

/// The README list for the given rows.
pub fn rows_to_readme(rows: &[MachineRow]) -> String {
    let mut out = format!(
        "Tested means someone cut with it. Untested means FlatCraft speaks its language, \
         but nobody has cut with it yet: start with a test cut and \
         [tell us how it went]({PLOTTER_FORM}).\n\n\
         | Brand | Model | Connection | Status |\n\
         | --- | --- | --- | --- |\n"
    );
    for r in rows.iter().filter(|r| r.status != Status::AnyHpglCutter) {
        out.push_str(&format!(
            "| {} | {} | {} | {} |\n",
            md_cell(&r.vendor),
            md_cell(&r.model),
            md_cell(r.connection),
            md_status(r.status)
        ));
    }
    let files: Vec<_> = rows
        .iter()
        .filter(|r| r.status == Status::AnyHpglCutter)
        .collect();
    if !files.is_empty() {
        out.push_str("\n#### File output\n\n| Format | Status |\n| --- | --- |\n");
        for r in files {
            out.push_str(&format!(
                "| {} | {} |\n",
                md_cell(&r.model),
                md_status(r.status)
            ));
        }
    }
    out.push_str(
        "\nYour machine is not here? The [compatibility notes](docs/protocol/research/compatibility.md) \
         list the machines FlatCraft does not drive yet.",
    );
    out
}

fn html(s: &str) -> String {
    s.replace('&', "&amp;")
        .replace('<', "&lt;")
        .replace('>', "&gt;")
        .replace('"', "&quot;")
}

/// The site list for the given rows: one list item per machine.
pub fn rows_to_site(rows: &[MachineRow]) -> String {
    let mut out = String::from("<ul class=\"machines\">\n");
    for r in rows {
        let status = match r.status {
            Status::Untested => format!("<a href=\"{PLOTTER_FORM}\">Untested</a>"),
            s => html(s.label()),
        };
        let name = if r.status == Status::AnyHpglCutter {
            html(&r.model)
        } else {
            format!("{} {}", html(&r.vendor), html(&r.model))
        };
        out.push_str(&format!(
            "  <li>{name}, {} ({status})</li>\n",
            html(r.connection)
        ));
    }
    out.push_str("</ul>");
    out
}

/// Puts `block` between the `start` and `end` marker lines of `doc`.
/// The markers stay; what was between them goes.
pub fn replace_between(doc: &str, start: &str, end: &str, block: &str) -> Result<String, String> {
    let missing = || format!("the markers {start} and {end} are missing or out of order");
    let s = doc.find(start).ok_or_else(missing)? + start.len();
    let e = s + doc[s..].find(end).ok_or_else(missing)?;
    Ok(format!(
        "{}\n{}\n{}",
        &doc[..s],
        block.trim_matches('\n'),
        &doc[e..]
    ))
}
