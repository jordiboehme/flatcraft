//! The notice about a `machines.toml` that cannot be read. It stays until
//! it is closed or the file can be read again.

use std::path::PathBuf;
use std::time::Duration;

use flatcraft_engine::machines::FILE_NAME;
use flatcraft_engine::machines_problem::{MachinesProblem, ProblemKind};

use super::toasts::{Toast, ToastAction};
use super::{FlatCraftApp, lock};

/// Its title.
pub const TITLE: &str = "Your machines could not be read";

/// How soon the window looks again while the file cannot be read.
const LOOK_AGAIN: Duration = Duration::from_secs(2);

/// The notice this window showed last: the problem it was about, and the
/// toast, which the person may have closed since.
#[derive(Debug, Clone, Copy)]
pub(crate) struct Shown {
    episode: u64,
    toast: u64,
}

/// The text under [`TITLE`].
fn text(problem: &MachinesProblem) -> String {
    let shown = if problem.defaults {
        "the default ones"
    } else {
        "the ones from before"
    };
    let what = match problem.kind {
        ProblemKind::Damaged => format!(
            "The file with your machines is damaged, so you see {shown}. Your file is still there: repair it or put back a copy."
        ),
        ProblemKind::NoAccess => format!(
            "FlatCraft cannot open the file with your machines, so you see {shown}. Your file is still there: check that you may read it."
        ),
        ProblemKind::Folder => format!(
            "There is a folder where the file with your machines should be, so you see {shown}. Move that folder away and put your file back."
        ),
    };
    let kept = (problem.kept.as_ref())
        .map(|name| format!(" A copy of the damaged file is beside it: {name}"))
        .unwrap_or_default();
    format!("{what}\n\nChanges to machines are not saved until then.{kept}")
}

/// The button that shows the file, with the technical reason in its card.
fn show_file(problem: &MachinesProblem, file: PathBuf) -> ToastAction {
    let card = super::groups::kept(&format!(
        "Shows {FILE_NAME} in your file manager.\n\nWhat is wrong: {}",
        problem.reason
    ));
    ToastAction::ShowFile { file, card }
}

impl FlatCraftApp {
    /// Shows, changes or takes away the notice as the session says.
    pub(crate) fn follow_machines_problem(&mut self, ctx: &egui::Context) {
        let (problem, file) = {
            let s = lock(&self.session);
            let file = s.config_dir.join(FILE_NAME);
            (s.machines_problem().cloned(), file)
        };
        let Some(problem) = problem else {
            if let Some(shown) = self.machines_notice.take() {
                self.ui.toasts.retain(|t| t.id != shown.toast);
            }
            return;
        };
        // Frames are what look at the file again (`follow_tools`).
        ctx.request_repaint_after(LOOK_AGAIN);
        match self.machines_notice {
            // Closed stays closed; an open one follows the problem.
            Some(shown) if shown.episode == problem.episode => {
                if let Some(t) = self.ui.toasts.iter_mut().find(|t| t.id == shown.toast) {
                    t.detail = Some(text(&problem));
                    t.action = Some(show_file(&problem, file));
                }
            }
            before => {
                if let Some(shown) = before {
                    self.ui.toasts.retain(|t| t.id != shown.toast);
                }
                let toast = Toast::error(TITLE)
                    .with_detail(text(&problem))
                    .with_action(show_file(&problem, file));
                self.machines_notice = Some(Shown {
                    episode: problem.episode,
                    toast: toast.id,
                });
                self.toast(toast);
            }
        }
    }
}
