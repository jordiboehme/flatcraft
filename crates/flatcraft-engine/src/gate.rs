//! The send gate: may this origin send a job to this transport?

use flatcraft_device::TransportSpec;

use crate::prefs::Preferences;
use crate::session::Origin;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum GateDecision {
    Allow,
    Refuse(String),
}

/// Text of the headless refusal.
pub const HEADLESS_REFUSAL: &str = "Agents may not start a job on a machine that moves a knife (a plotter or the test machine) in a headless session. Turn on 'Allow agents to start cuts' in the preferences.";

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
