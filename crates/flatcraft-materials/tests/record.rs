use flatcraft_materials::facts::CutIntent;
use flatcraft_materials::record::{
    BladeAge, CutResult, Local, OwnRecord, RecordCut, RecordOrigin, ResultRecord,
};

const REPORT: &str = r#"
schema = 1
app = "0.1.0"
product = "orafol-oracal-651-eu"
type = "adhesive-vinyl-permanent"
reported_as = "Oracal 651 gloss black, EU roll"
machine = "silhouette-cameo-2"
mapping = "2026-11-30"
blade = "silhouette-ratchet"
blade_depth = 1
blade_age = "10-50"
cut_intent = "kiss"
date = "2026-12"
origin = "send"

[[cut]]
speed = 5
force = 8
passes = 1
result = "too_shallow"
through = "no"
backing = ""

[[cut]]
speed = 5
force = 10
passes = 1
result = "worked"
through = "yes"
backing = "no"
"#;

fn record() -> ResultRecord {
    toml::from_str(REPORT).unwrap()
}

fn own() -> OwnRecord {
    OwnRecord {
        record: record(),
        local: Local {
            id: "r-1".into(),
            machine_id: "m-1".into(),
            material: "own-oracal-1a2b".into(),
            entry: Some("e-7".into()),
            step: Some(0),
            at: "2026-12-08T10:30:00+01:00".into(),
            note: "from /Users/me/.config/FlatCraft on Studio Cameo".into(),
        },
    }
}

#[test]
fn a_report_file_round_trips_in_toml() {
    let r = record();
    assert_eq!(r.blade_age, BladeAge::From10To50);
    assert_eq!(r.cut[0].result, CutResult::TooShallow);
    assert_eq!(r.origin, RecordOrigin::Send);
    assert_eq!(r.type_id, "adhesive-vinyl-permanent");
    let text = toml::to_string(&r).unwrap();
    let back: ResultRecord = toml::from_str(&text).unwrap();
    assert_eq!(back, r);
    assert!(text.contains("blade_age = \"10-50\""), "{text}");
    assert!(
        text.contains("type = \"adhesive-vinyl-permanent\""),
        "{text}"
    );
}

#[test]
fn an_own_record_round_trips_as_a_json_line() {
    let o = own();
    let line = serde_json::to_string(&o).unwrap();
    assert!(!line.contains('\n'));
    let v: serde_json::Value = serde_json::from_str(&line).unwrap();
    assert!(v.get("record").is_some() && v.get("local").is_some());
    assert!(v.get("kind").is_none());
    assert_eq!(v["record"]["blade_age"], "10-50");
    assert_eq!(v["record"]["type"], "adhesive-vinyl-permanent");
    let back: OwnRecord = serde_json::from_str(&line).unwrap();
    assert_eq!(back, o);

    // A saved or added record has no entry and step.
    let mut saved = own();
    saved.local.entry = None;
    saved.local.step = None;
    let line = serde_json::to_string(&saved).unwrap();
    assert!(!line.contains("entry") && !line.contains("step"));
    assert_eq!(serde_json::from_str::<OwnRecord>(&line).unwrap(), saved);
}

#[test]
fn the_record_part_has_no_machine_id_path_name_or_exact_date() {
    let text = serde_json::to_string(&own().record).unwrap();
    assert!(!text.contains("m-1"), "{text}");
    assert!(!text.contains("/Users/me/.config/FlatCraft"), "{text}");
    assert!(!text.contains("Studio Cameo"), "{text}");
    assert!(!text.contains("10:30"), "{text}");
    assert!(!text.contains("2026-12-08"), "{text}");
    let date = &own().record.date;
    let b = date.as_bytes();
    assert!(
        date.len() == 7
            && b[4] == b'-'
            && b[..4].iter().all(u8::is_ascii_digit)
            && b[5..].iter().all(u8::is_ascii_digit),
        "{date}"
    );
}

#[test]
fn the_record_keeps_every_fact_a_later_export_needs() {
    let v: serde_json::Value = serde_json::to_value(own().record).unwrap();
    for key in [
        "machine",
        "mapping",
        "blade",
        "blade_depth",
        "cut_intent",
        "blade_age",
        "product",
        "type",
        "date",
    ] {
        assert!(v.get(key).is_some(), "missing {key}");
    }
    let cut = &v["cut"][1];
    for key in ["speed", "force", "passes", "result", "through", "backing"] {
        assert!(cut.get(key).is_some(), "missing cut.{key}");
    }
    assert_eq!(v["cut_intent"], "kiss");
    assert_eq!(v["machine"], "silhouette-cameo-2");
    assert_eq!(v["mapping"], "2026-11-30");
    assert_eq!(v["blade_age"], "10-50");
    assert_eq!(v["cut"][1]["through"], "yes");
    assert_eq!(v["cut"][1]["backing"], "no");
    let _: (CutIntent, RecordCut) = (CutIntent::Kiss, own().record.cut[0].clone());
}

#[test]
fn blade_age_bands() {
    assert_eq!(BladeAge::from_metres(Some(9.9)), BladeAge::Under10);
    assert_eq!(BladeAge::from_metres(Some(10.0)), BladeAge::From10To50);
    assert_eq!(BladeAge::from_metres(Some(49.9)), BladeAge::From10To50);
    assert_eq!(BladeAge::from_metres(Some(50.0)), BladeAge::From50To200);
    assert_eq!(BladeAge::from_metres(Some(200.0)), BladeAge::Over200);
    assert_eq!(BladeAge::from_metres(None), BladeAge::Unknown);
    assert_eq!(serde_json::to_string(&BladeAge::Unknown).unwrap(), "\"\"");
}
