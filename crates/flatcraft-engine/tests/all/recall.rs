//! What differs from the last good cut (`flatcraft_engine::recall`): a step
//! as it would cut now against its material's last good cut on the same
//! plotter and of the same cut intent, the lines that say so and the
//! `steps.apply` params that put the good values back.

use std::sync::Arc;

use flatcraft_core::document::{Step, StepId, Tool};
use flatcraft_engine::cutlog::{self, CutLanguage, CutLog};
use flatcraft_engine::jobs::state::{FrozenStep, Payload, ToolLine};
use flatcraft_engine::recall::{self, StepNow, What};
use flatcraft_engine::session::JobSummary;
use flatcraft_materials::ValueSource;
use flatcraft_materials::facts::CutIntent;
use serde_json::{Value, json};

const CAMEO: &str = "silhouette-cameo-2";

/// A logged cut of `material` and, with `result`, the rating of its step 0.
#[derive(Clone)]
struct Cut {
    id: &'static str,
    date: &'static str,
    plotter: &'static str,
    material: &'static str,
    intent: Option<&'static str>,
    speed: u8,
    force: u8,
    passes: u32,
    blade: Option<&'static str>,
    depth: Option<u8>,
    hpgl: Option<Option<u16>>,
    test: bool,
    result: Option<&'static str>,
}

/// A worked felt cut on the Cameo 2: speed 3, force 14, one pass, the
/// standard blade at 3, a kiss cut.
fn good(id: &'static str) -> Cut {
    Cut {
        id,
        date: "2026-12-01T10:00:00Z",
        plotter: CAMEO,
        material: "felt",
        intent: Some("kiss"),
        speed: 3,
        force: 14,
        passes: 1,
        blade: Some("std"),
        depth: Some(3),
        hpgl: None,
        test: false,
        result: Some("worked"),
    }
}

impl Cut {
    fn lines(&self) -> Vec<String> {
        let mut cut = json!({
            "kind": "cut", "id": self.id, "date": self.date, "document": "Fox",
            "plotter_id": self.plotter, "plotter": "Cameo",
            "material_id": self.material, "material": "Felt",
            "mat_id": "cameo-12x12", "mat": "Mat",
            "speed": self.speed, "force": self.force, "passes": self.passes,
            "strategy": "quality",
            "size": { "bytes": 1, "toolpaths": 1, "cut_mm": 1.0, "travel_mm": 1.0 },
            "target": if self.test { json!({ "kind": "test" }) } else { json!({ "kind": "usb" }) },
            "end": { "state": "done" },
        });
        if let Some(i) = self.intent {
            cut["cut_intent"] = json!(i);
        }
        if let Some(b) = self.blade {
            cut["blade"] = json!(b);
        }
        if let Some(d) = self.depth {
            cut["blade_depth"] = json!(d);
        }
        if let Some(vs) = self.hpgl {
            cut["language"] = json!("hpgl");
            if let Some(vs) = vs {
                cut["hpgl_speed"] = json!(vs);
            }
        }
        let mut out = vec![cut.to_string()];
        if let Some(result) = self.result {
            out.push(
                json!({
                    "kind": "result",
                    "record": {
                        "schema": 1, "app": "0.3.0", "type": self.material,
                        "machine": CAMEO, "blade": self.blade.unwrap_or("std"),
                        "cut_intent": self.intent.unwrap_or("kiss"), "date": "2026-12",
                        "origin": "send",
                        "cut": [{ "speed": self.speed, "force": self.force,
                                  "passes": self.passes, "result": result }],
                    },
                    "local": {
                        "id": format!("r-{}", self.id), "machine_id": "m-1",
                        "material": self.material, "at": self.date,
                        "entry": self.id, "step": 0,
                    },
                })
                .to_string(),
            );
        }
        out
    }
}

fn log_of(cuts: &[Cut]) -> CutLog {
    let dir = tempfile::tempdir().unwrap();
    let text: String = cuts
        .iter()
        .flat_map(Cut::lines)
        .map(|l| format!("{l}\n"))
        .collect();
    std::fs::write(dir.path().join(cutlog::FILE), text).unwrap();
    let log = cutlog::read(dir.path());
    assert!(log.diagnostics.is_empty(), "{:?}", log.diagnostics);
    log
}

/// The felt step 1 "Cut" as it would cut now, with the good cut's values.
fn now() -> StepNow {
    StepNow {
        step_id: 1,
        name: "Cut".into(),
        material_id: "felt".into(),
        speed: 3,
        force: 14,
        passes: 1,
        blade: Some("std".into()),
        blade_depth: Some(3),
        cut_intent: Some(CutIntent::Kiss),
        language: CutLanguage::Gpgl,
        hpgl_speed: None,
    }
}

fn blade_name(id: &str) -> String {
    match id {
        "std" => "Standard".into(),
        "deep" => "Deep cut".into(),
        other => other.into(),
    }
}

fn recall_on(log: &CutLog, plotter: &str, steps: &[StepNow]) -> Vec<recall::StepRecall> {
    let language = steps.first().map_or(CutLanguage::Gpgl, |s| s.language);
    let here = cutlog::Here {
        machine: Some(flatcraft_engine::machines::MachineId("m-1".into())),
        others: Default::default(),
        twin: false,
        presets: [plotter.to_string()].into(),
        model: String::new(),
        language,
        file: false,
        speed: [1, 10],
        force: [1, 33],
        passes: [1, 20],
    };
    recall::recall(log, &here, steps, &blade_name)
}

#[test]
fn a_force_change_gives_one_line() {
    let log = log_of(&[good("a")]);
    let r = recall_on(&log, CAMEO, &[StepNow { force: 18, ..now() }]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].step_id, 1);
    assert_eq!(r[0].name, "Cut");
    assert_eq!(r[0].good.id, "a");
    assert_eq!(r[0].differences.len(), 1);
    assert_eq!(r[0].differences[0].what, What::Force);
    assert_eq!(r[0].differences[0].now, "18");
    assert_eq!(r[0].differences[0].good, "14");
    assert_eq!(recall::line(&r[0], false), "Force 18 (last good: 14)");
}

#[test]
fn nothing_different_gives_no_line() {
    let log = log_of(&[good("a")]);
    assert!(recall_on(&log, CAMEO, &[now()]).is_empty());
    // A value missing on either side is not compared.
    let unknown = StepNow {
        blade_depth: None,
        ..now()
    };
    assert!(recall_on(&log, CAMEO, &[unknown]).is_empty());
    let log = log_of(&[Cut {
        depth: None,
        ..good("a")
    }]);
    let deeper = StepNow {
        blade_depth: Some(5),
        ..now()
    };
    assert!(recall_on(&log, CAMEO, &[deeper]).is_empty());
}

#[test]
fn every_kind_of_difference_in_order() {
    let log = log_of(&[good("a")]);
    let step = StepNow {
        speed: 5,
        force: 18,
        passes: 2,
        blade: Some("deep".into()),
        blade_depth: Some(4),
        ..now()
    };
    let r = recall_on(&log, CAMEO, &[step]);
    assert_eq!(r.len(), 1);
    let whats: Vec<What> = r[0].differences.iter().map(|d| d.what).collect();
    assert_eq!(
        whats,
        [
            What::Force,
            What::Speed,
            What::Passes,
            What::Blade,
            What::BladeDepth
        ]
    );
    assert_eq!(
        recall::line(&r[0], false),
        "Force 18 (last good: 14), speed 5 (last good: 3), passes 2 (last good: 1), blade Deep cut (last good: Standard), blade depth 4 (last good: 3)"
    );
    // Without a force difference, the first part starts with a capital.
    let step = StepNow { speed: 5, ..now() };
    let r = recall_on(&log, CAMEO, &[step]);
    assert_eq!(recall::line(&r[0], false), "Speed 5 (last good: 3)");
}

#[test]
fn several_steps_name_their_step() {
    // The felt cut at force 8, and a vinyl cut.
    let log = log_of(&[
        Cut {
            force: 8,
            ..good("a")
        },
        Cut {
            material: "vinyl",
            date: "2026-12-02T10:00:00Z",
            ..good("b")
        },
    ]);
    let kiss = StepNow {
        step_id: 1,
        name: "Kiss cut".into(),
        force: 9,
        ..now()
    };
    let score = StepNow {
        step_id: 2,
        name: "Score".into(),
        material_id: "vinyl".into(),
        ..now()
    };
    let r = recall_on(&log, CAMEO, &[kiss, score]);
    assert_eq!(r.len(), 1, "the vinyl step is as it was");
    assert_eq!(r[0].step_id, 1);
    assert_eq!(
        recall::line(&r[0], true),
        "Kiss cut: Force 9 (last good: 8)"
    );
}

#[test]
fn a_good_cut_on_another_plotter_is_not_compared() {
    let log = log_of(&[good("a")]);
    let step = StepNow { force: 18, ..now() };
    assert!(recall_on(&log, "cameo-4", std::slice::from_ref(&step)).is_empty());
    assert_eq!(recall_on(&log, CAMEO, &[step]).len(), 1);
}

#[test]
fn a_good_cut_of_another_intent_is_not_compared() {
    // A worked kiss cut of felt only: a through step has no last good cut.
    let log = log_of(&[good("kiss")]);
    let through = StepNow {
        force: 30,
        cut_intent: Some(CutIntent::Through),
        ..now()
    };
    assert!(recall_on(&log, CAMEO, std::slice::from_ref(&through)).is_empty());
    // An older worked through cut is found behind the newer kiss cut.
    let log = log_of(&[
        Cut {
            intent: Some("through"),
            force: 28,
            date: "2026-11-01T10:00:00Z",
            ..good("through")
        },
        good("kiss"),
    ]);
    let r = recall_on(&log, CAMEO, &[through]);
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].good.id, "through");
    assert_eq!(recall::line(&r[0], false), "Force 30 (last good: 28)");
}

#[test]
fn a_material_without_a_good_cut_gives_nothing() {
    let step = StepNow { force: 18, ..now() };
    let unrated = Cut {
        result: None,
        ..good("a")
    };
    let too_deep = Cut {
        result: Some("too_deep"),
        ..good("b")
    };
    let test_job = Cut {
        test: true,
        ..good("c")
    };
    for cut in [unrated, too_deep, test_job] {
        let log = log_of(&[cut]);
        assert!(recall_on(&log, CAMEO, std::slice::from_ref(&step)).is_empty());
    }
}

#[test]
fn use_params_puts_back_force_speed_passes_and_depth() {
    let log = log_of(&[good("a")]);
    let step = StepNow {
        speed: 5,
        force: 18,
        passes: 2,
        blade_depth: Some(4),
        ..now()
    };
    let r = recall_on(&log, CAMEO, &[step]);
    assert!(!recall::blade_differs(&r));
    let p = recall::use_params(&r).unwrap();
    assert_eq!(
        p["steps"][0],
        json!({ "id": 1, "speed": 3, "force": 14, "passes": 1, "blade_setting": 3 })
    );
    assert_eq!(p["steps"].as_array().unwrap().len(), 1);
    // The depth the same: no blade_setting.
    let r = recall_on(&log, CAMEO, &[StepNow { force: 18, ..now() }]);
    let p = recall::use_params(&r).unwrap();
    assert_eq!(
        p["steps"][0],
        json!({ "id": 1, "speed": 3, "force": 14, "passes": 1 })
    );
    assert_eq!(recall::use_params(&[]), None);
}

#[test]
fn a_blade_difference_has_no_use_params() {
    let log = log_of(&[good("a")]);
    let deep = StepNow {
        blade: Some("deep".into()),
        ..now()
    };
    let r = recall_on(&log, CAMEO, std::slice::from_ref(&deep));
    assert_eq!(r.len(), 1);
    assert!(recall::blade_differs(&r));
    assert_eq!(recall::use_params(&r), None);
    // A blade difference in one step: no params for any step.
    let both = recall_on(
        &log,
        CAMEO,
        &[
            StepNow { force: 18, ..deep },
            StepNow {
                step_id: 2,
                force: 20,
                ..now()
            },
        ],
    );
    assert_eq!(both.len(), 2);
    assert!(recall::blade_differs(&both));
    assert_eq!(recall::use_params(&both), None);
    let force = recall_on(&log, CAMEO, &[StepNow { force: 18, ..now() }]);
    assert!(!recall::blade_differs(&force));
    assert!(recall::use_params(&force).is_some());
}

fn frozen(tool: Tool, ladder: Option<u8>) -> FrozenStep {
    let mut step = Step::new(StepId(7), "Cut", "felt");
    step.tool = tool;
    FrozenStep {
        step,
        material: "Felt".into(),
        speed: 4,
        force: 16,
        passes: 2,
        source: ValueSource::Suggestion,
        blade: (tool == Tool::Blade).then(|| "std".to_string()),
        blade_depth: (tool == Tool::Blade).then_some(3),
        cut_intent: (tool == Tool::Blade).then_some(CutIntent::Through),
        tool: if tool == Tool::Blade {
            ToolLine::Blade {
                setting: None,
                name: None,
            }
        } else {
            ToolLine::Pen { name: None }
        },
        payload: Payload::Export(Vec::new()),
        tool_id: None,
        offset_mm: None,
        values_note: None,
        tool_note: None,
        panel: None,
        pen_values: false,
        blade_cut_m: None,
        summary: JobSummary {
            toolpaths: 1,
            cut_mm: 1.0,
            travel_mm: 1.0,
            warnings: Vec::new(),
            speed: 4,
            force: 16,
            passes: 2,
        },
        estimate_s: 1.0,
        result: None::<Arc<_>>,
        stored: None,
        hidden: false,
        ladder,
        ladder_of: None,
        sim: None,
        sim_error: None,
        mirror: None,
        bounds: None,
        shapes: Vec::new(),
    }
}

#[test]
fn pen_steps_and_ladder_runs_are_left_out() {
    assert_eq!(StepNow::from_frozen(&frozen(Tool::Pen, None)), None);
    assert_eq!(StepNow::from_frozen(&frozen(Tool::Blade, Some(12))), None);
    assert_eq!(
        StepNow::from_frozen(&frozen(Tool::Blade, None)),
        Some(StepNow {
            step_id: 7,
            name: "Cut".into(),
            material_id: "felt".into(),
            speed: 4,
            force: 16,
            passes: 2,
            blade: Some("std".into()),
            blade_depth: Some(3),
            cut_intent: Some(CutIntent::Through),
            // The job's preset fills these in.
            language: CutLanguage::Gpgl,
            hpgl_speed: None,
        })
    );
}

fn hpgl_now() -> StepNow {
    StepNow {
        language: CutLanguage::Hpgl,
        ..now()
    }
}

#[test]
fn hpgl_steps_never_compare_force() {
    let log = log_of(&[Cut {
        hpgl: Some(None),
        ..good("a")
    }]);
    let step = StepNow {
        force: 18,
        ..hpgl_now()
    };
    assert!(recall_on(&log, CAMEO, std::slice::from_ref(&step)).is_empty());
    // Passes still count, and only they are put back.
    let r = recall_on(&log, CAMEO, &[StepNow { passes: 2, ..step }]);
    assert_eq!(r.len(), 1);
    assert_eq!(recall::line(&r[0], false), "Passes 2 (last good: 1)");
    let p = recall::use_params(&r).unwrap();
    assert_eq!(p["steps"][0], json!({ "id": 1, "passes": 1 }));
    // A cut in the other language is none to compare with.
    let gpgl = StepNow {
        force: 18,
        passes: 2,
        ..now()
    };
    assert!(recall_on(&log, CAMEO, std::slice::from_ref(&gpgl)).is_empty());
    let log = log_of(&[good("g")]);
    let hpgl = StepNow {
        language: CutLanguage::Hpgl,
        ..gpgl
    };
    assert!(recall_on(&log, CAMEO, &[hpgl]).is_empty());
}

#[test]
fn hpgl_speed_counts_only_as_a_sent_vs() {
    let log = log_of(&[Cut {
        hpgl: Some(Some(20)),
        ..good("a")
    }]);
    // The logged 1-10 speeds differ (5 and 3), but only the VS counts.
    let step = StepNow {
        speed: 5,
        hpgl_speed: Some(40),
        ..hpgl_now()
    };
    let r = recall_on(&log, CAMEO, std::slice::from_ref(&step));
    assert_eq!(r.len(), 1);
    assert_eq!(r[0].differences[0].what, What::Speed);
    assert_eq!(recall::line(&r[0], false), "Speed 40 (last good: 20)");
    // The VS belongs to the preset: nothing to put back on the step.
    assert_eq!(recall::use_params(&r), None);
    let r = recall_on(
        &log,
        CAMEO,
        &[StepNow {
            passes: 2,
            ..step.clone()
        }],
    );
    assert_eq!(
        recall::line(&r[0], false),
        "Speed 40 (last good: 20), passes 2 (last good: 1)"
    );
    let p: Value = recall::use_params(&r).unwrap();
    assert_eq!(p["steps"][0], json!({ "id": 1, "passes": 1 }));
    // No VS now: no speed part.
    let none_now = StepNow {
        hpgl_speed: None,
        ..step
    };
    assert!(recall_on(&log, CAMEO, &[none_now]).is_empty());
    // No VS sent then: no speed part.
    let log = log_of(&[Cut {
        hpgl: Some(None),
        ..good("a")
    }]);
    let step = StepNow {
        speed: 5,
        hpgl_speed: Some(40),
        ..hpgl_now()
    };
    assert!(recall_on(&log, CAMEO, &[step]).is_empty());
}
