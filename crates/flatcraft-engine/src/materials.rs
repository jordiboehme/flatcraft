//! Material data glue: which material machine a plotter profile uses.

use flatcraft_device::profile::imitated_or_self;
use flatcraft_device::store::ProfileStore;

/// The material machine of the plotter `plotter_id` (`material_machine`,
/// inherited), or `None` for an export-only profile, an unknown id or a
/// profile that does not load. A simulator gives its plotter's machine.
pub fn material_machine_of(profiles: &ProfileStore, plotter_id: &str) -> Option<String> {
    profiles
        .plotter(imitated_or_self(plotter_id))
        .ok()?
        .material_machine
}
