//! Packs the ticked designs onto one sheet, on a thread with a private copy
//! of the session.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::document::Document;
use flatcraft_engine::cut_list::fits;
use flatcraft_engine::cut_list::send;
use flatcraft_engine::cut_list::sheet::{self, Options, Pick as Piece, Sheet};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{Entry, store};
use flatcraft_engine::jobs::{FrozenJob, stored};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::Session;

use crate::ui::canvas::MaterialFill;
use crate::ui::jobs::cut_list::Job;
use crate::ui::jobs::preview;
use crate::ui::person_text;

/// Gives each packing its thread. Tests put their own in.
pub struct Packer(pub Arc<dyn Fn(Job) -> io::Result<()> + Send + Sync>);

impl Default for Packer {
    fn default() -> Self {
        Self(Arc::new(|job| {
            let name = "flatcraft-cut-together".to_string();
            std::thread::Builder::new().name(name).spawn(job).map(drop)
        }))
    }
}

/// One ticked row as it is to be packed.
#[derive(Debug, Clone)]
pub(super) struct Want {
    pub row: Row,
    pub name: String,
    pub count: u32,
    pub entry: Entry,
}

/// What a sheet is packed from.
#[derive(Debug, Clone)]
pub(super) struct Key {
    pub wants: Vec<Want>,
    pub gap_mm: f64,
    pub turn: bool,
}

impl PartialEq for Key {
    fn eq(&self, other: &Self) -> bool {
        let same = |a: &Want, b: &Want| {
            (&a.row, &a.name, a.count) == (&b.row, &b.name, b.count)
                && fits::same_facts(&a.entry, &b.entry)
        };
        (self.gap_mm, self.turn) == (other.gap_mm, other.turn)
            && self.wants.len() == other.wants.len()
            && self.wants.iter().zip(&other.wants).all(|(a, b)| same(a, b))
    }
}

/// A sheet that was packed.
pub(in crate::ui::jobs) struct Made {
    pub sheet: Sheet,
    /// For Edit in Layout.
    pub layout: Document,
    /// The job as it would be planned now, for the preview, with its fills,
    /// or why there is none.
    pub job: Result<Arc<FrozenJob>, String>,
    pub fills: Vec<Vec<MaterialFill>>,
    pub roll: bool,
    /// The rows nobody said yet of how to mirror them.
    pub asks: Vec<Row>,
    pub machine: MachineId,
    pub machine_name: String,
}

/// The answer to one request.
pub(super) struct Packed {
    pub number: u64,
    pub wants: Vec<Want>,
    pub made: Result<Made, String>,
}

/// The designs of the ticked rows once they are read. They never change.
pub(super) type Designs = Arc<Mutex<HashMap<Row, Arc<Document>>>>;

/// Packs `key` with the private session `s`.
pub(super) fn pack(
    s: &Session,
    config_dir: &Path,
    key: &Key,
    known: &Designs,
) -> Result<Made, String> {
    let held = |row: &Row| {
        let known = known.lock().unwrap_or_else(PoisonError::into_inner);
        known.get(row).cloned()
    };
    let mut picks = Vec::new();
    for want in &key.wants {
        let design = match held(&want.row) {
            Some(design) => design,
            None => {
                let read = match &want.row {
                    Row::Entry(id) => store::design(config_dir, id).map_err(|e| e.to_string()),
                    Row::Recent(id) => {
                        stored::design(config_dir, id).map_err(|e| e.text().to_string())
                    }
                };
                let design = Arc::new(read.map_err(|why| format!("{}: {why}", want.name))?);
                let mut known = known.lock().unwrap_or_else(PoisonError::into_inner);
                known.insert(want.row.clone(), Arc::clone(&design));
                design
            }
        };
        let name = want.name.clone();
        picks.push(Piece {
            entry: Entry {
                name,
                ..want.entry.clone()
            },
            design,
            count: want.count,
            recent: matches!(want.row, Row::Recent(_)),
        });
    }
    let options = Options {
        gap_mm: key.gap_mm,
        may_turn: key.turn,
    };
    let sheet = sheet::join(s, &picks, options).map_err(|e| person_text(&e))?;
    let first = &key.wants[0].entry;
    let machine = first.machine.clone().unwrap_or(MachineId(String::new()));
    let machine_name = s.machines.get(&machine).map(|m| m.name.clone());
    let settings = &sheet.document.job;
    let roll = s.profiles.plotter(&settings.plotter_id).is_ok_and(|p| {
        let media = p.media.iter().find(|m| m.id == settings.media_id);
        media.is_some_and(|m| m.is_roll())
    });
    let job = send::look(s, &sheet).map(Arc::new);
    let job = job.map_err(|e| person_text(&e));
    Ok(Made {
        layout: sheet.clone().for_layout(),
        fills: job
            .as_ref()
            .map_or_else(|_| Vec::new(), |job| preview::fills_by_step(job)),
        job,
        roll,
        asks: (key.wants.iter())
            .filter(|w| fits::asks_mirror(s, &w.entry))
            .map(|w| w.row.clone())
            .collect(),
        machine_name: machine_name.unwrap_or_else(|| first.machine_name.clone()),
        machine,
        sheet,
    })
}
