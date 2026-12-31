//! Packs the ticked designs onto one sheet and plans its cut, each on a
//! thread with a private copy of the session.

use std::collections::HashMap;
use std::io;
use std::path::Path;
use std::sync::atomic::AtomicBool;
use std::sync::{Arc, Mutex, PoisonError};

use flatcraft_core::document::Document;
use flatcraft_engine::commands::effective_media;
use flatcraft_engine::cut_list::fits;
use flatcraft_engine::cut_list::send;
use flatcraft_engine::cut_list::sheet::{self, Options, Pick as Piece, Sheet};
use flatcraft_engine::cut_list::ticks::Row;
use flatcraft_engine::cut_list::{Entry, store};
use flatcraft_engine::earlier::Ghosts;
use flatcraft_engine::earlier::around::OnSheet;
use flatcraft_engine::jobs::draft::Draft;
use flatcraft_engine::jobs::{FrozenJob, stored};
use flatcraft_engine::machines::MachineId;
use flatcraft_engine::session::Session;

use crate::ui::canvas::MaterialFill;
use crate::ui::earlier::{Drawn, Place, material_of};
use crate::ui::jobs::cut_list::Job;
use crate::ui::jobs::preview;
use crate::ui::person_text;

/// Gives each packing, or each planning, its thread. Tests put their own in.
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
    /// The pieces where the job will cut them, for the preview, with their
    /// fills, or why Send refuses the sheet at the click.
    pub draft: Result<Draft, String>,
    pub fills: Vec<MaterialFill>,
    pub roll: bool,
    /// The rows nobody said yet of how to mirror them.
    pub asks: Vec<Row>,
    pub machine: MachineId,
    pub machine_name: String,
}

/// A sheet as its job would be planned now, for the preview.
pub(in crate::ui::jobs) struct Look {
    /// The job, or why the planning refuses the sheet.
    pub job: Result<Arc<FrozenJob>, String>,
    /// Its fills by step.
    pub fills: Vec<Vec<MaterialFill>>,
    /// `job` says only why there is no plan to look at. Nothing refused the
    /// sheet, so it can be cut.
    pub skipped: bool,
}

impl Look {
    pub fn refused(why: String) -> Self {
        Self {
            job: Err(why),
            fills: Vec::new(),
            skipped: false,
        }
    }

    /// The planning never ran.
    pub fn skipped(why: String) -> Self {
        Self {
            skipped: true,
            ..Self::refused(why)
        }
    }
}

/// Plans the cut of `sheet` with the private session `s`; `None` once `stop`
/// is set. Slow: seconds for a few hundred pieces.
pub(super) fn plan(s: &Session, sheet: &Sheet, stop: &Arc<AtomicBool>) -> Option<Look> {
    Some(match send::look_until(s, sheet, stop)? {
        Err(e) => Look::refused(person_text(&e)),
        Ok(job) => Look {
            fills: preview::fills_by_step(&job),
            job: Ok(Arc::new(job)),
            skipped: false,
        },
    })
}

/// The earlier cuts a sheet was packed around.
pub(super) struct Earlier {
    /// What was read, without its lines: those are in `drawn`.
    pub on_sheet: OnSheet,
    /// Each sheet the designs are cut from, in the order of
    /// [`OnSheet::read_for`], with its mat.
    pub places: Vec<(Place, flatcraft_device::Media)>,
    pub drawn: Option<Drawn>,
}

impl Earlier {
    /// Reads what is ticked for the sheets of `picks`. Slow.
    fn read(s: &Session, picks: &[Piece]) -> Self {
        let mut on_sheet = OnSheet::read(s, picks);
        let rings = std::mem::take(&mut on_sheet.rings);
        let drawn = (!rings.is_empty()).then(|| {
            Drawn::of(&Ghosts {
                rings,
                ..Ghosts::default()
            })
        });
        let steps = || picks.iter().flat_map(|p| &p.entry.job.steps);
        // All of them lie on the mat of the first one.
        let first = picks.iter().find(|p| p.count > 0).map(|p| &p.entry);
        let to = first.and_then(|e| {
            let to = s.destination_of(e.machine.as_ref(), &e.job.plotter_id);
            Some((to.ok()?, &e.job))
        });
        let mat = to.as_ref().and_then(|(to, job)| {
            let (mat, _) = effective_media(&to.plotter, job).ok()?;
            Some((&to.plotter, mat))
        });
        let place = |(key, _): &(flatcraft_engine::earlier::SheetKey, _)| {
            let (plotter, mat) = mat?;
            let machine = s.machines.get(&key.machine)?;
            let place = Place {
                machine: machine.name.clone(),
                mat: mat.name.clone(),
                material: material_of(s, steps(), key),
                key: key.clone(),
                media: preview::mat_media(plotter, mat),
                of_list: true,
            };
            Some((place, mat.clone()))
        };
        Self {
            places: on_sheet.read_for.iter().filter_map(place).collect(),
            drawn,
            on_sheet,
        }
    }
}

/// The answer to one request.
pub(super) struct Packed {
    pub number: u64,
    pub wants: Vec<Want>,
    /// `None` when it was not even read.
    pub earlier: Option<Arc<Earlier>>,
    pub made: Result<Made, String>,
}

/// The designs of the ticked rows once they are read. They never change.
pub(super) type Designs = Arc<Mutex<HashMap<Row, Arc<Document>>>>;

/// Packs `key` with the private session `s`, and puts the earlier cuts it goes
/// around into `earlier`, also when the designs make no sheet. Quick: nothing
/// is planned.
pub(super) fn pack(
    s: &Session,
    config_dir: &Path,
    key: &Key,
    known: &Designs,
    earlier: &mut Option<Arc<Earlier>>,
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
    let read = earlier.insert(Arc::new(Earlier::read(s, &picks)));
    let options = Options {
        gap_mm: key.gap_mm,
        may_turn: key.turn,
        earlier: read.on_sheet.clone(),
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
    let draft = send::draft(s, &sheet).map_err(|e| person_text(&e));
    Ok(Made {
        layout: sheet.clone().for_layout(),
        fills: draft
            .as_ref()
            .map_or_else(|_| Vec::new(), preview::draft_fills),
        draft,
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
