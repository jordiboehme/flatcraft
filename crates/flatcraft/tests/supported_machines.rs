//! The supported machines lists in the README and on the website come from
//! the presets.

use flatcraft::machine_list::{
    END, MachineRow, PLOTTER_FORM, START, Status, readme_block, replace_between, rows,
    rows_to_readme, rows_to_site, site_block,
};
use flatcraft_device::presets::{Connection, summaries};

const FORM: &str = "issues/new?template=plotter_support.yml";

/// The HPGL cutters on USB that nobody has cut with yet.
const HPGL_USB: [&str; 4] = [
    "skycut-makercraft",
    "vevor-eh-720ts",
    "vevor-sk-720t",
    "uscutter-mh-mk2",
];

const HPGL_FILES: [&str; 3] = [
    "file-output-hpgl",
    "file-output-hpgl-pen-select",
    "file-output-hpgl-lines",
];

#[test]
fn every_system_preset_has_a_row() {
    let rows = rows();
    for s in summaries() {
        if s.developer || s.connection == Connection::Test {
            continue;
        }
        let n = rows.iter().filter(|r| r.preset_id == s.id).count();
        assert_eq!(n, 1, "{} has {n} rows", s.id);
    }
}

#[test]
fn developer_and_test_presets_stay_out() {
    let rows = rows();
    let out: Vec<_> = summaries()
        .into_iter()
        .filter(|s| s.developer || s.connection == Connection::Test)
        .collect();
    assert!(!out.is_empty(), "the test machine is a preset");
    for s in out {
        assert!(
            rows.iter().all(|r| r.preset_id != s.id),
            "{} must not be listed",
            s.id
        );
    }
}

#[test]
fn export_targets_say_file_export() {
    let rows = rows();
    let exports: Vec<_> = summaries()
        .into_iter()
        .filter(|s| s.connection == Connection::Export)
        .collect();
    assert!(!exports.is_empty());
    for s in exports {
        let row = rows.iter().find(|r| r.preset_id == s.id).unwrap();
        assert_eq!(row.status, Status::FileExport, "{}", s.id);
        assert_ne!(row.status, Status::Tested, "{}", s.id);
    }
}

#[test]
fn untested_rows_link_the_plotter_form() {
    let block = readme_block();
    let mut untested = 0;
    for line in block.lines() {
        // The intro line names Untested and holds the form link too: count
        // only the table rows.
        if line.starts_with("| ") && line.contains("Untested") {
            untested += 1;
            assert!(line.contains(FORM), "no form link: {line}");
        }
        if line.contains("| Tested |")
            || line.contains("| File export |")
            || line.contains("| Works with any cutter that reads HPGL files |")
        {
            assert!(!line.contains(FORM), "a plain status has the link: {line}");
        }
    }
    assert!(untested > 0);
    let rows = rows();
    for id in HPGL_USB {
        let row = rows
            .iter()
            .find(|r| r.preset_id == id)
            .unwrap_or_else(|| panic!("{id} has no row"));
        assert_eq!(row.status, Status::Untested, "{id}");
        assert_eq!(row.connection, "USB", "{id}");
        let line = format!("| {} | {} | USB | ", row.vendor, row.model);
        let found = block.lines().find(|l| l.starts_with(&line));
        let found = found.unwrap_or_else(|| panic!("{id} not in the block"));
        assert!(found.contains(FORM), "{id}: {found}");
    }
}

/// A tester confirmed both with 0.3.1 (issue #53).
#[test]
fn the_jinkas_are_tested() {
    let rows = rows();
    let (readme, site) = (readme_block(), site_block());
    for id in ["jinka-xl-pro-721", "jinka-xl-pro-1351"] {
        let row = rows.iter().find(|r| r.preset_id == id).unwrap();
        assert_eq!(row.status, Status::Tested, "{id}");
        assert_eq!(row.connection, "USB", "{id}");
        let line = format!("| {} | {} | USB | Tested |", row.vendor, row.model);
        assert!(readme.lines().any(|l| l == line), "{line}");
        let name = format!("<span class=\"nw\">{}</span>", row.model);
        assert!(site.contains(&name), "{name}");
    }
}

#[test]
fn hpgl_file_rows_sit_under_file_output() {
    let rows = rows();
    let block = readme_block();
    let heading = block
        .find("#### File output")
        .expect("the File output heading");
    for id in HPGL_FILES {
        let row = rows.iter().find(|r| r.preset_id == id).unwrap();
        assert_eq!(row.status, Status::AnyHpglCutter, "{id}");
        let line = format!("| {} | {} |", row.model, Status::AnyHpglCutter.label());
        let at = block
            .find(&line)
            .unwrap_or_else(|| panic!("{id}: no line {line}"));
        assert!(at > heading, "{id} sits before the heading");
        let full = block[at..].lines().next().unwrap();
        assert!(!full.contains(FORM), "{id}: {full}");
    }
    assert!(!block.contains("Generic"), "{block}");
}

#[test]
fn names_are_escaped() {
    let row = MachineRow {
        vendor: "A|B".into(),
        model: "R&D <x>".into(),
        connection: "USB",
        status: Status::Untested,
        preset_id: "x".into(),
    };
    let md = rows_to_readme(std::slice::from_ref(&row));
    assert!(md.contains("A\\|B"), "{md}");
    let html = rows_to_site(std::slice::from_ref(&row));
    assert!(html.contains("R&amp;D &lt;x&gt;"), "{html}");
    assert!(!html.contains("<x>"), "{html}");
}

#[test]
fn site_block_lists_the_rows() {
    let html = site_block();
    assert!(html.contains("Cameo 2"), "{html}");
}

#[test]
fn missing_markers_are_reported() {
    let err = replace_between("no markers", START, END, "x").unwrap_err();
    assert!(err.contains(START), "{err}");
    assert!(err.contains(END), "{err}");
}

#[test]
fn replace_between_swaps_the_block() {
    let doc = format!("a\n{START}\nold\n{END}\nb\n");
    let new = replace_between(&doc, START, END, "new").unwrap();
    assert_eq!(new, format!("a\n{START}\nnew\n{END}\nb\n"));
}

#[test]
fn readme_list_is_current() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../README.md");
    // A Windows checkout may have CRLF line ends.
    let readme = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let want = replace_between(&readme, START, END, &readme_block()).unwrap();
    assert!(
        want == readme,
        "the Supported machines list in README.md is out of date: run `cargo run -p flatcraft --example machine_list`"
    );
}

#[test]
fn cameo_2_file_output_is_tested() {
    let rows = rows();
    let row = rows
        .iter()
        .find(|r| r.preset_id == "file-output-gpgl-cameo2")
        .unwrap();
    assert_eq!(
        (row.vendor.as_str(), row.model.as_str(), row.connection),
        ("Silhouette", "Cameo 2", "File Output")
    );
    assert_eq!(row.status, Status::Tested);
}

#[test]
fn site_list_is_current() {
    let path = concat!(env!("CARGO_MANIFEST_DIR"), "/../../site/index.html");
    // A Windows checkout may have CRLF line ends.
    let site = std::fs::read_to_string(path).unwrap().replace("\r\n", "\n");
    let want = replace_between(&site, START, END, &site_block()).unwrap();
    assert!(
        want == site,
        "the machine list in site/index.html is out of date: run `cargo run -p flatcraft --example machine_list`"
    );
}

#[test]
fn site_groups_by_brand() {
    let html = site_block();
    let rows = rows();
    let mut brands: Vec<_> = rows
        .iter()
        .filter(|r| r.status != Status::AnyHpglCutter)
        .map(|r| r.vendor.as_str())
        .collect();
    brands.dedup();
    assert!(brands.len() > 3, "{brands:?}");
    for brand in brands {
        let tag = format!("<p><strong>{brand}</strong> ");
        assert_eq!(html.matches(&tag).count(), 1, "{brand}: {html}");
    }
    assert!(!html.contains("Generic"), "{html}");
    assert!(!html.contains("<table"), "{html}");
}

#[test]
fn site_lists_a_model_once() {
    let html = site_block();
    let silhouette = html
        .lines()
        .find(|l| l.starts_with("<p><strong>Silhouette</strong> "))
        .expect("a Silhouette line");
    // The Cameo 2 is a USB and a File Output preset: one name, tested.
    assert_eq!(silhouette.matches(">Cameo 2<").count(), 1, "{silhouette}");
    assert!(
        silhouette.contains(&format!(
            "<span class=\"nw\">Cameo 3 (<a href=\"{PLOTTER_FORM}\">Untested</a>)</span>"
        )),
        "{silhouette}"
    );
    assert!(
        silhouette.contains("<span class=\"nw\">Studio Basic (File export)</span>"),
        "{silhouette}"
    );
    // A preset for several models may break between them.
    let skycut = html
        .lines()
        .find(|l| l.starts_with("<p><strong>Skycut</strong> "))
        .expect("a Skycut line");
    assert!(
        skycut.contains("</span>, <span class=\"nw\">C24 "),
        "{skycut}"
    );
}

/// The list says that a name without a note is tested, so every model of an
/// untested preset has the note.
#[test]
fn no_untested_name_stands_without_a_note() {
    let html = site_block();
    let mut names = 0;
    for row in rows().iter().filter(|r| r.status == Status::Untested) {
        for model in row.model.split(", ") {
            let plain = format!("<span class=\"nw\">{model}</span>");
            assert!(!html.contains(&plain), "{plain}");
            let noted = format!(
                "<span class=\"nw\">{model} (<a href=\"{PLOTTER_FORM}\">Untested</a>)</span>"
            );
            assert!(html.contains(&noted), "{noted}");
            names += 1;
        }
    }
    assert!(names > 15, "{names}");
}

#[test]
fn site_file_output_line() {
    let html = site_block();
    let line = html
        .lines()
        .find(|l| l.contains("<strong>File output</strong>"))
        .expect("a File output line");
    assert_eq!(
        line,
        "<p><strong>File output</strong> HPGL, HPGL with pen select, HPGL, one command per line \
         (works with any cutter that reads HPGL files)</p>"
    );
    let last = html.lines().last().unwrap();
    assert!(
        last.contains(FORM),
        "the closing line links the form: {last}"
    );
    assert!(last.contains("tell us how it went"), "{last}");
}
