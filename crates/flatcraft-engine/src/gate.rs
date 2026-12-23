//! The send gate: may this origin send a job to this transport?

use std::path::Path;

use flatcraft_device::TransportSpec;

use crate::prefs::Preferences;
use crate::session::Origin;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    Refuse(String),
}

/// Text of the headless refusal.
pub const HEADLESS_REFUSAL: &str = "Agents may not start a job on a machine that moves a knife (a plotter or the test machine) in a headless session. Turn on 'Allow agents to start jobs' in the preferences.";

/// Text of the refusal of an agent's cut while the preferences file cannot
/// be read: agent jobs count as off until it is fixed (fail closed).
pub const PREFS_UNREADABLE: &str =
    "FlatCraft cannot read its preferences file, so agents may not start jobs until it is fixed.";

/// File Output, export machines and the simulator are always allowed:
/// nothing moves a knife. A job for a knife machine (a plotter over USB,
/// the test machine) is allowed for the person, and for an agent with the
/// preference `allow_agent_cuts`, or with a window open: the job then
/// waits at its start check until the person starts it there. A headless
/// session has nobody to start it, so it refuses.
pub fn check_send(
    origin: Origin,
    transport: &TransportSpec,
    prefs: &Preferences,
    has_ui: bool,
) -> GateDecision {
    match transport {
        TransportSpec::File { .. } | TransportSpec::Simulator => GateDecision::Allow,
        TransportSpec::Usb { .. } | TransportSpec::Test => match origin {
            Origin::User => GateDecision::Allow,
            Origin::Agent if prefs.allow_agent_cuts || has_ui => GateDecision::Allow,
            Origin::Agent => GateDecision::Refuse(HEADLESS_REFUSAL.into()),
        },
    }
}

/// Whether agents may start jobs, read now from the preferences file in
/// `config_dir`, not from a copy in memory: another FlatCraft may have
/// changed it. A file that cannot be read or parsed counts as off (fail
/// closed); a missing file gives the defaults, where it is off too.
pub fn agent_cuts_now(config_dir: &Path) -> Result<bool, String> {
    Preferences::read(config_dir)
        .map(|p| p.allow_agent_cuts)
        .map_err(|_| PREFS_UNREADABLE.to_string())
}

/// [`check_send`] with the preference read fresh ([`agent_cuts_now`]),
/// only where it decides: an agent's knife job without a window.
pub fn check_send_now(
    origin: Origin,
    transport: &TransportSpec,
    config_dir: &Path,
    has_ui: bool,
) -> GateDecision {
    let decides = origin == Origin::Agent
        && !has_ui
        && matches!(transport, TransportSpec::Usb { .. } | TransportSpec::Test);
    if !decides {
        return check_send(origin, transport, &Preferences::default(), has_ui);
    }
    match agent_cuts_now(config_dir) {
        Ok(allow_agent_cuts) => check_send(
            origin,
            transport,
            &Preferences {
                allow_agent_cuts,
                ..Preferences::default()
            },
            has_ui,
        ),
        Err(text) => GateDecision::Refuse(text),
    }
}
