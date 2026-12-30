//! The data check: every file of a material tree parses and validates, the
//! mappings are sound, the fit runs on every material and the machine files
//! agree with the plotter profiles.

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::Arc;

use jiff::Timestamp;
use serde::Serialize;

use crate::database::Database;
use crate::fit::{Prior, starts_prior};
use crate::layers::{MaterialRef, Materials};
use crate::mapping::Mapping;
use crate::model::{MachineFile, Start};
use crate::observe::{ObsContext, PoolKey, observations};
use crate::own::{Hidden, OwnLayer};
use crate::suggest::{SuggestInput, Suggestion, suggest};

/// One finding of the data check. A warning does not fail the check.
#[derive(Debug, Clone, PartialEq, Eq, Serialize)]
pub struct Problem {
    pub path: String,
    pub message: String,
    pub warning: bool,
}

impl Problem {
    fn error(path: impl Into<String>, message: impl Into<String>) -> Problem {
        Problem {
            path: path.into(),
            message: message.into(),
            warning: false,
        }
    }

    fn warning(path: impl Into<String>, message: impl Into<String>) -> Problem {
        Problem {
            warning: true,
            ..Problem::error(path, message)
        }
    }
}

/// The suggestion of `material` on `machine` with no cuts of the person: in
/// the pool of the given start value, or, with no start, in the machine's
/// default blade at one pass. This is what the fit gives a material nobody
/// has cut yet, and what the data check runs on everything.
pub fn suggestion_at(
    materials: &Materials,
    machine: &MachineFile,
    material: &MaterialRef,
    start: Option<&Start>,
) -> Option<Suggestion> {
    let force = machine.force.as_ref().and_then(|a| Mapping::force(a).ok());
    let speed = machine.speed.as_ref().and_then(|a| Mapping::speed(a).ok());
    let key = match start {
        Some(s) => PoolKey {
            blade: s.blade.clone(),
            depth: s.blade_depth,
            passes: s.passes,
            intent: material.facts.cut_intent,
        },
        None => PoolKey {
            blade: machine.blades.first().cloned().unwrap_or_default(),
            depth: None,
            passes: 1,
            intent: material.facts.cut_intent,
        },
    };
    let hidden = Hidden::default();
    let ctx = ObsContext {
        materials,
        own: &[],
        hidden: &hidden,
        this_machine_id: "data-check",
        this_model: &machine.id,
        now: Timestamp::now(),
    };
    let pool = observations(&ctx, material, &key);
    let prior = Prior {
        normals: starts_prior(materials, start).into_iter().collect(),
    };
    suggest(&SuggestInput {
        pool: &pool,
        prior: &prior,
        start,
        force: force.as_ref(),
        speed: speed.as_ref(),
        key: &key,
        model: &machine.id,
        machine_name: machine.short_name(),
    })
}

fn fold(alias: &str) -> String {
    alias
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

/// Checks the tree below `root`. `profiles` holds (plotter preset id,
/// `material_machine` as written in its own file) of every system plotter
/// preset; an empty slice skips the profile rule.
pub fn check_tree(root: &Path, profiles: &[(String, Option<String>)]) -> Vec<Problem> {
    let db = match Database::from_dir(root) {
        Ok(db) => db,
        Err(e) => return vec![Problem::error(e.path, e.message)],
    };
    let mut problems = Vec::new();

    // Aliases are unique across products.
    let mut owners: BTreeMap<String, BTreeSet<&str>> = BTreeMap::new();
    for p in db.products.values() {
        for a in &p.aliases {
            owners.entry(fold(a)).or_default().insert(&p.id);
        }
    }
    for (alias, ids) in owners.iter().filter(|(_, ids)| ids.len() > 1) {
        let ids: Vec<&str> = ids.iter().copied().collect();
        problems.push(Problem::warning(
            format!("products/{}.toml", ids[0]),
            format!(
                "the alias \"{alias}\" is on more than one product: {}",
                ids.join(", ")
            ),
        ));
    }

    // Mappings.
    for (id, m) in &db.machines {
        let path = format!("machines/{id}.toml");
        if let Some(a) = &m.force
            && let Err(e) = Mapping::force(a)
        {
            problems.push(Problem::error(&path, format!("[force] {e}")));
        }
        if let Some(a) = &m.speed
            && let Err(e) = Mapping::speed(a)
        {
            problems.push(Problem::error(&path, format!("[speed] {e}")));
        }
    }

    // The fit runs on every type and product for every machine with a mapping.
    let materials = Materials::new(vec![Arc::new(db.clone())], OwnLayer::default());
    let all: Vec<MaterialRef> = materials
        .types()
        .into_iter()
        .chain(materials.products())
        .collect();
    for machine in db.machines.values() {
        if machine.force.is_none() && machine.speed.is_none() {
            continue;
        }
        for material in &all {
            let starts = materials.starts_on(machine, &material.start);
            let runs: Vec<Option<&Start>> = if starts.is_empty() {
                vec![None]
            } else {
                starts.iter().map(Some).collect()
            };
            for start in runs {
                let got = suggestion_at(&materials, machine, material, start);
                if start.is_some() && got.is_none() {
                    problems.push(Problem::error(
                        material.id.clone(),
                        format!("the fit gives no suggestion on {}", machine.id),
                    ));
                }
            }
        }
    }

    // A panel value is for a plotter profile that is there and that no
    // machine with a force scale drives.
    if !profiles.is_empty() {
        for (id, t) in &db.types {
            for p in t.panel.iter().flat_map(|p| &p.profiles) {
                let what = match profiles.iter().find(|(preset, _)| preset == p) {
                    Some((_, None)) => continue,
                    Some((_, Some(_))) => "takes its force from FlatCraft",
                    None => "does not exist",
                };
                problems.push(Problem::error(
                    format!("types/{id}.toml"),
                    format!("panel: the plotter profile \"{p}\" {what}"),
                ));
            }
        }
    }

    // The machines' profile lists agree with the plotter profiles.
    if !profiles.is_empty() {
        for (preset, machine) in profiles {
            if let Some(m) = machine
                && !db.machines.contains_key(m)
            {
                problems.push(Problem::error(
                    preset,
                    format!("the plotter profile names the machine \"{m}\", which does not exist"),
                ));
            }
        }
        for (id, m) in &db.machines {
            let path = format!("machines/{id}.toml");
            let listed: BTreeSet<&str> = m.profiles.iter().map(String::as_str).collect();
            let actual: BTreeSet<&str> = profiles
                .iter()
                .filter(|(_, mm)| mm.as_deref() == Some(id.as_str()))
                .map(|(p, _)| p.as_str())
                .collect();
            for p in actual.difference(&listed) {
                problems.push(Problem::error(
                    &path,
                    format!(
                        "the plotter profile \"{p}\" sets this machine but is not in `profiles`"
                    ),
                ));
            }
            for p in listed.difference(&actual) {
                problems.push(Problem::error(
                    &path,
                    format!("`profiles` lists \"{p}\", but no plotter profile of that id sets this machine"),
                ));
            }
        }
    }
    problems
}
