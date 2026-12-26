//! The byte log export: rows to Text, CSV and JSONL.

use flatcraft_device::bytelog::{ByteLog, Dir, LogEntry};
use flatcraft_device::capture::CaptureRecord;
use flatcraft_device::gpgl::ListingLine;
use flatcraft_engine::debug_export::{
    ExportFormat, ExportOptions, ExportRow, LISTING_NO_JSONL, export, job_rows, jobs_in, listing,
    marker_text, meaning,
};
use flatcraft_engine::jobs::log::{JobMarker, LogRow, MarkerEdge, MarkerEnd};
use flatcraft_engine::jobs::state::JobId;
use flatcraft_engine::machines::MachineId;
use jiff::tz::TimeZone;

fn start(job: u64, name: &str, step: Option<(usize, usize)>) -> JobMarker {
    JobMarker {
        edge: MarkerEdge::Start,
        at: "2026-12-18T13:03:22Z".into(),
        job: JobId(job),
        name: name.into(),
        step,
        machine: "Cameo 2".into(),
        machine_id: MachineId("machine-id-secret".into()),
        plotter: "Silhouette Cameo 2".into(),
        serial: Some("ABC123".into()),
    }
}

fn end(job: u64, name: &str, how: MarkerEnd) -> JobMarker {
    JobMarker {
        edge: MarkerEdge::End(how),
        at: "2026-12-18T13:05:10Z".into(),
        ..start(job, name, None)
    }
}

fn bytes(job: u64, t_ms: u64, dir: Dir, b: &[u8]) -> LogRow {
    LogRow::Bytes {
        job: Some(JobId(job)),
        ep: match dir {
            Dir::Out => 0x01,
            Dir::In => 0x82,
        },
        entry: LogEntry {
            t_ms,
            dir,
            bytes: b.to_vec(),
        },
    }
}

/// A start marker of step 1 of 2, `H` out, `0` in, an end marker.
fn job_rows_3() -> Vec<LogRow> {
    vec![
        LogRow::Marker(start(3, "Rocket tags", Some((1, 2)))),
        bytes(3, 1500, Dir::Out, b"H\x03"),
        bytes(3, 1750, Dir::In, b"0\x03"),
        LogRow::Marker(end(3, "Rocket tags", MarkerEnd::Done)),
    ]
}

fn run(rows: &[LogRow], format: ExportFormat, opts: ExportOptions) -> String {
    export(
        rows.iter().map(ExportRow::from),
        format,
        &TimeZone::UTC,
        opts,
    )
}

#[test]
fn text_has_a_header_and_tab_separated_rows() {
    let text = run(&job_rows_3(), ExportFormat::Text, ExportOptions::default());
    assert_eq!(
        text,
        "time_s\tdir\thex\tmeaning\n\
         \tmarker\t\tJob #3 \"Rocket tags\" started, step 1 of 2, on Cameo 2 (Silhouette Cameo 2) at 2026-12-18 13:03:22\n\
         1.500\tout\t4803\thome\n\
         1.750\tin\t3003\treply 0\n\
         \tmarker\t\tJob #3 \"Rocket tags\" ended: done at 2026-12-18 13:05:10\n"
    );
}

#[test]
fn text_keeps_the_full_hex() {
    let rows = [bytes(1, 0, Dir::Out, &[0x41; 40])];
    let text = run(&rows, ExportFormat::Text, ExportOptions::default());
    assert!(text.contains(&"41".repeat(40)), "{text}");
    assert!(!text.contains("..."), "{text}");
}

#[test]
fn csv_quotes_commas_quotes_and_newlines() {
    let rows = [
        LogRow::Marker(start(3, "Tags, \"big\"", None)),
        // Two commands decode to a meaning with "; " between them.
        bytes(3, 0, Dir::Out, b"H\x03H\x03"),
    ];
    let csv = run(&rows, ExportFormat::Csv, ExportOptions::default());
    let lines: Vec<&str> = csv.split("\r\n").collect();
    assert_eq!(lines[0], "time_s,dir,hex,meaning");
    assert_eq!(
        lines[1],
        ",marker,,\"Job #3 \"\"Tags, \"\"big\"\"\"\" started on Cameo 2 (Silhouette Cameo 2) at 2026-12-18 13:03:22\""
    );
    assert_eq!(lines[2], "0.000,out,48034803,home; home");
    assert_eq!(lines[3], "");
    assert_eq!(lines.len(), 4);
    assert!(!csv.replace("\r\n", "").contains('\n'));
}

#[test]
fn csv_quotes_a_newline_and_a_carriage_return() {
    let lines = [
        ListingLine {
            command: "A".into(),
            note: "one\ntwo".into(),
        },
        ListingLine {
            command: "B".into(),
            note: "x\ry".into(),
        },
    ];
    let csv = listing(&lines, ExportFormat::Csv).unwrap();
    assert_eq!(csv, "command,note\r\nA,\"one\ntwo\"\r\nB,\"x\ry\"\r\n");
}

#[test]
fn jsonl_bytes_match_the_bytelog_shape() {
    let rows = job_rows_3();
    let jsonl = run(&rows, ExportFormat::Jsonl, ExportOptions::default());
    let lines: Vec<&str> = jsonl.lines().collect();
    assert_eq!(lines.len(), 4);

    let mut log = ByteLog::new();
    for row in &rows {
        if let LogRow::Bytes { entry, .. } = row {
            log.push_entry(entry.clone());
        }
    }
    let expected = log.to_jsonl();
    let expected: Vec<&str> = expected.lines().collect();
    assert_eq!(lines[1], expected[0]);
    assert_eq!(lines[2], expected[1]);

    let s: serde_json::Value = serde_json::from_str(lines[0]).unwrap();
    assert_eq!(
        lines[0],
        "{\"marker\":\"start\",\"at\":\"2026-12-18T13:03:22Z\",\"job\":3,\"name\":\"Rocket tags\",\
         \"step\":1,\"steps\":2,\"machine\":\"Cameo 2\",\"plotter\":\"Silhouette Cameo 2\"}"
    );
    assert_eq!(s["job"], 3);
    assert_eq!(
        lines[3],
        "{\"marker\":\"end\",\"at\":\"2026-12-18T13:05:10Z\",\"job\":3,\"name\":\"Rocket tags\",\"end\":\"done\"}"
    );
    let e: serde_json::Value = serde_json::from_str(lines[3]).unwrap();
    assert_eq!(e["end"], "done");
    assert!(jsonl.ends_with('\n'));
}

#[test]
fn jsonl_leaves_out_the_step_for_one_step_and_names_every_end() {
    let rows = [LogRow::Marker(start(4, "Solo", None))];
    let jsonl = run(&rows, ExportFormat::Jsonl, ExportOptions::default());
    assert!(!jsonl.contains("step"), "{jsonl}");
    for (how, word) in [
        (MarkerEnd::Done, "done"),
        (MarkerEnd::Stopped, "stopped"),
        (MarkerEnd::Failed, "failed"),
        (MarkerEnd::CancelledAtPlotter, "cancelled_at_plotter"),
    ] {
        let rows = [LogRow::Marker(end(4, "Solo", how))];
        let jsonl = run(&rows, ExportFormat::Jsonl, ExportOptions::default());
        let v: serde_json::Value = serde_json::from_str(jsonl.trim_end()).unwrap();
        assert_eq!(v["end"], word);
    }
}

#[test]
fn jsonl_marker_lines_are_skipped_by_the_capture_reader() {
    let jsonl = run(&job_rows_3(), ExportFormat::Jsonl, ExportOptions::default());
    let records = flatcraft_device::capture::read_jsonl(&jsonl).unwrap();
    assert_eq!(records.len(), 2);
    assert_eq!(records[0].bytes, b"H\x03");
}

#[test]
fn capture_records_export_with_their_device() {
    let rec = CaptureRecord {
        t: 0.25,
        dir: Dir::Out,
        ep: 0x02,
        device: Some(7),
        bytes: b"H\x03".to_vec(),
    };
    let jsonl = export(
        [ExportRow::from(&rec)],
        ExportFormat::Jsonl,
        &TimeZone::UTC,
        ExportOptions::default(),
    );
    assert_eq!(jsonl, flatcraft_device::capture::to_jsonl(&[rec]));
}

#[test]
fn no_export_format_holds_the_serial() {
    let rows = job_rows_3();
    for format in ExportFormat::ALL {
        let out = run(&rows, format, ExportOptions::default());
        assert!(!out.contains("ABC123"), "{format:?}: {out}");
        assert!(!out.contains("machine-id-secret"), "{format:?}: {out}");
    }
    let m = start(3, "Rocket tags", Some((1, 2)));
    assert_eq!(
        marker_text(&m, &TimeZone::UTC, true),
        "Job #3 \"Rocket tags\" started, step 1 of 2, on Cameo 2 (Silhouette Cameo 2, serial ABC123) at 2026-12-18 13:03:22"
    );
}

#[test]
fn serials_go_in_only_when_asked() {
    let rows = job_rows_3();
    let opts = ExportOptions { serials: true };
    for format in ExportFormat::ALL {
        let out = run(&rows, format, opts);
        assert!(out.contains("ABC123"), "{format:?}: {out}");
        assert!(!out.contains("machine-id-secret"), "{format:?}: {out}");
    }
    let jsonl = run(&rows, ExportFormat::Jsonl, opts);
    assert!(
        jsonl.contains("\"plotter\":\"Silhouette Cameo 2\",\"serial\":\"ABC123\"}"),
        "{jsonl}"
    );
    // A machine without a serial writes none, asked or not.
    let mut m = start(3, "Rocket tags", None);
    m.serial = None;
    let out = run(&[LogRow::Marker(m.clone())], ExportFormat::Jsonl, opts);
    assert!(!out.contains("serial"), "{out}");
    assert!(marker_text(&m, &TimeZone::UTC, true).contains("(Silhouette Cameo 2) at"));
}

#[test]
fn marker_times_are_local_to_the_zone() {
    let plus_1 = TimeZone::fixed(jiff::tz::Offset::from_hours(1).unwrap());
    let m = end(3, "Rocket tags", MarkerEnd::CancelledAtPlotter);
    assert_eq!(
        marker_text(&m, &plus_1, false),
        "Job #3 \"Rocket tags\" ended: cancelled on the plotter at 2026-12-18 14:05:10"
    );
}

#[test]
fn the_jsonl_filter_is_plain() {
    assert_eq!(ExportFormat::Jsonl.filter_ext(), "jsonl");
    assert_eq!(ExportFormat::Jsonl.file_suffix(), "bytelog.jsonl");
    assert_eq!(ExportFormat::Text.filter_ext(), "txt");
    assert_eq!(ExportFormat::Text.file_suffix(), "txt");
    assert_eq!(ExportFormat::Csv.filter_ext(), "csv");
    assert_eq!(ExportFormat::Csv.file_suffix(), "csv");
    let labels: Vec<_> = ExportFormat::ALL.iter().map(|f| f.label()).collect();
    assert_eq!(labels, ["Text", "CSV", "JSONL"]);
}

#[test]
fn job_rows_follow_the_job_id() {
    let rows = vec![
        LogRow::Marker(start(1, "One", None)),
        bytes(1, 0, Dir::Out, b"H\x03"),
        LogRow::Marker(start(2, "Two", None)),
        bytes(2, 10, Dir::Out, b"FN0\x03"),
        bytes(1, 20, Dir::In, b"0\x03"),
        bytes(2, 30, Dir::In, b"1\x03"),
        LogRow::Marker(end(1, "One", MarkerEnd::Done)),
        LogRow::Marker(end(2, "Two", MarkerEnd::Stopped)),
        LogRow::Bytes {
            job: None,
            ep: 0x01,
            entry: LogEntry {
                t_ms: 40,
                dir: Dir::Out,
                bytes: b"H\x03".to_vec(),
            },
        },
    ];
    let two = job_rows(&rows, JobId(2));
    let expected: Vec<&LogRow> = [2, 3, 5, 7].iter().map(|&i| &rows[i]).collect();
    assert_eq!(two, expected);
}

#[test]
fn jobs_in_lists_each_job_once_with_its_name() {
    let rows = vec![
        // Job 5's start marker was dropped from a full log: only its bytes are left.
        bytes(5, 0, Dir::Out, b"H\x03"),
        LogRow::Marker(start(1, "One", Some((1, 2)))),
        bytes(1, 0, Dir::Out, b"H\x03"),
        LogRow::Marker(start(1, "One", Some((2, 2)))),
        LogRow::Marker(start(2, "Two", None)),
        LogRow::Marker(end(1, "One", MarkerEnd::Done)),
        bytes(5, 10, Dir::Out, b"H\x03"),
    ];
    assert_eq!(
        jobs_in(&rows),
        vec![
            (JobId(5), "Job #5".to_string()),
            (JobId(1), "One".to_string()),
            (JobId(2), "Two".to_string()),
        ]
    );
}

fn listing_lines() -> Vec<ListingLine> {
    vec![
        ListingLine {
            command: "FC18".into(),
            note: "blade offset 18 (firmware compensation)".into(),
        },
        ListingLine {
            command: "!5".into(),
            note: "speed 5".into(),
        },
    ]
}

#[test]
fn listing_text_matches_the_gpgl_txt_shape() {
    assert_eq!(
        listing(&listing_lines(), ExportFormat::Text).unwrap(),
        "FC18\t# blade offset 18 (firmware compensation)\n!5\t# speed 5\n"
    );
    assert_eq!(
        listing(&listing_lines(), ExportFormat::Csv).unwrap(),
        "command,note\r\nFC18,blade offset 18 (firmware compensation)\r\n!5,speed 5\r\n"
    );
}

#[test]
fn listing_has_no_jsonl() {
    assert_eq!(
        listing(&listing_lines(), ExportFormat::Jsonl),
        Err(LISTING_NO_JSONL)
    );
}

#[test]
fn meaning_decodes_out_and_shows_replies() {
    assert_eq!(meaning(Dir::Out, b"H\x03"), "home");
    assert_eq!(meaning(Dir::In, b"0\x03"), "reply 0");
}

#[test]
fn hpgl_bytes_mean_their_commands() {
    use flatcraft_device::hpgl::VEVOR_PADDING;
    assert_eq!(meaning(Dir::Out, b"IN;PU0,0;PG;\r\n"), "IN; PU0,0; PG");
    // A USB write of 64 bytes may end or start in a command.
    assert_eq!(
        meaning(Dir::Out, b"0,40;PD80,40,80,0;PU0,0;PA12"),
        "0,40; PD80,40,80,0; PU0,0; PA12"
    );
    assert_eq!(meaning(Dir::Out, b"SP0;\nPU0,0;\n"), "SP0; PU0,0");
    // The one padding space of the plain forms.
    assert_eq!(
        meaning(Dir::Out, b"PU0,0;SP0; "),
        "PU0,0; SP0; padding (1 byte)"
    );
    // The Vevor padding: the LF is no padding byte.
    let mut padded = b"PU0,0;\nPG;\n".to_vec();
    padded.extend_from_slice(VEVOR_PADDING);
    assert_eq!(meaning(Dir::Out, &padded), "PU0,0; PG; padding (104 bytes)");
    // A write that holds only the rest of the padding.
    assert_eq!(meaning(Dir::Out, &[b' '; 40]), "padding (40 bytes)");
    assert_eq!(meaning(Dir::Out, b"@ @   "), "padding (6 bytes)");
}

#[test]
fn hpgl_rules_leave_gpgl_meanings_as_they_were() {
    assert_eq!(meaning(Dir::Out, b"H\x03"), "home");
    assert_eq!(
        meaning(Dir::Out, b"\x1b\x05"),
        flatcraft_device::gpgl::decode(b"\x1b\x05")[0].meaning
    );
    // A GPGL write cut in a long draw command holds no ETX: it still
    // reads as GPGL.
    for b in [&b"D100,200,300,400,500,600"[..], b"H", b"700,800"] {
        let gpgl: Vec<_> = flatcraft_device::gpgl::decode(b)
            .into_iter()
            .map(|c| c.meaning)
            .collect();
        assert_eq!(meaning(Dir::Out, b), gpgl.join("; "), "{b:?}");
    }
}
