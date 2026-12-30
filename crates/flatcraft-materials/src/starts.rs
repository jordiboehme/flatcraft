//! The start values of a machine. A type or product has them for a few
//! machines only; for the others they come from the machine a machine file
//! names, with the same numbers (`starts_like`) or worked out through grams
//! and mm/s (`starts_from`).

use crate::mapping::Mapping;
use crate::model::{AxisFile, MachineFile, Start};

/// How far above the wanted value a unit may lie and still count as not above
/// it, as a share of one step of the machine: the scales are rounded numbers,
/// and force 20 at 0.7 of the pressure is 14, not 13.
const SLACK: f64 = 0.01;

/// The start values among `starts` that count on `machine`:
///
/// 1. those made for it;
/// 2. else those of the machine it names, taken over or worked out, which may
///    have them from another machine itself;
/// 3. else those of the machine with a force scale whose value presses the
///    least, worked out: a material of the person's own has them for the
///    plotters it was made on.
///
/// They are all of `machine` then. Without a force scale (a cutter whose panel
/// sets the force) only its own count. `find` gives a machine by its id.
pub fn starts_on<'a>(
    machine: &'a MachineFile,
    find: impl Fn(&str) -> Option<&'a MachineFile>,
    starts: &[Start],
) -> Vec<Start> {
    let of = |m: &MachineFile| -> Vec<Start> {
        let there = starts.iter().filter(|s| s.machine == m.id);
        there.cloned().collect()
    };
    let mut found = of(machine);
    if !found.is_empty() || machine.force.is_none() {
        return found;
    }
    let mut chain = vec![machine];
    while found.is_empty() {
        let next = chain[chain.len() - 1].starts_of().and_then(&find);
        let Some(next) = next.filter(|n| chain.iter().all(|c| c.id != n.id)) else {
            break;
        };
        chain.push(next);
        found = of(next);
    }
    if found.is_empty() {
        let grams = |s: &Start| {
            let m = find(&s.machine)?;
            let map = Mapping::force(m.force.as_ref()?).ok()?;
            Some((m, map.forward(f64::from(s.force)).value))
        };
        let from = starts
            .iter()
            .filter_map(grams)
            .min_by(|a, b| a.1.total_cmp(&b.1))
            .map(|(m, _)| m);
        return from.map_or_else(Vec::new, |from| {
            let there = of(from);
            there
                .iter()
                .filter_map(|s| worked_out(s, from, machine))
                .collect()
        });
    }
    // Back from the machine that has them, one step after the other.
    for pair in chain.windows(2).rev() {
        let [to, from] = pair else { break };
        found = found
            .into_iter()
            .filter_map(|s| match to.starts_from {
                Some(_) => worked_out(&s, from, to),
                None => Some(Start {
                    machine: to.id.clone(),
                    ..s
                }),
            })
            .collect();
    }
    found
}

/// The start value `s` of `from` on `to`: the same pressure and the same
/// speed, rounded down to a whole step, so never more than on `from`. The
/// blade, its depth and the passes stay. `None` without both force scales.
fn worked_out(s: &Start, from: &MachineFile, to: &MachineFile) -> Option<Start> {
    let scales = |build: fn(&AxisFile) -> Result<Mapping, String>,
                  a: &Option<AxisFile>,
                  b: &Option<AxisFile>| {
        Some((build(a.as_ref()?).ok()?, build(b.as_ref()?).ok()?))
    };
    let (there, here) = scales(Mapping::force, &from.force, &to.force)?;
    let force = unit_at_most(&here, there.forward(f64::from(s.force)).value);
    let speed = match scales(Mapping::speed, &from.speed, &to.speed) {
        Some((there, here)) => unit_at_most(&here, there.forward(f64::from(s.speed)).value),
        None => s.speed,
    };
    Some(Start {
        machine: to.id.clone(),
        speed,
        force,
        worked_out_from: Some(from.short_name().to_string()),
        ..s.clone()
    })
}

/// The highest unit of `map` that is not above `target` ([`SLACK`]), else its
/// lowest one.
fn unit_at_most(map: &Mapping, target: f64) -> u8 {
    let [lo, hi] = map.range;
    let value = |u: u8| map.forward(f64::from(u)).value;
    let fits = |u: &u8| {
        let step = map.forward(f64::from(*u) + 1.0).value - value(*u);
        value(*u) <= target + SLACK * step
    };
    (lo..=hi).rev().find(fits).unwrap_or(lo)
}
