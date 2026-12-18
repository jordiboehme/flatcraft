//! The Journal's filters, text search and sort over the entries of
//! [`cutlog::read_all`]. Pure: nothing here reads the clock, the time zone
//! or a file; the caller passes `now` and the zone.

use crate::cutlog::{CutEntry, JobEnd, LoggedStep, Target};
use crate::jobs::StepState;
use flatcraft_materials::record::CutResult;
use std::cmp::Ordering;

/// When a job was sent, by its day in the caller's time zone.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum When {
    #[default]
    Any,
    Today,
    /// This week, which starts on Monday.
    ThisWeek,
    ThisMonth,
    ThisYear,
    /// Both days count.
    Range {
        from: jiff::civil::Date,
        to: jiff::civil::Date,
    },
}

/// How a job ended.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum EndKind {
    Done,
    Failed,
    Stopped,
    CancelledAtPlotter,
}

/// How a job was rated.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum RatingKind {
    /// At least one step or square was rated.
    Rated,
    NotRated,
    /// Rated, and every rated step of the design worked.
    Good,
    /// Rated, and a rated step of the design did not work.
    NotGood,
}

/// A cut of a design, or a test cut (an offset series or a force ladder).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Designs,
    Calibration,
}

/// What to sort by.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SortBy {
    When,
    Document,
    Machine,
    Material,
    End,
    Rating,
}

/// A sort: the column and its direction. The default is newest first.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Sort {
    pub by: SortBy,
    pub descending: bool,
}

impl Default for Sort {
    fn default() -> Self {
        Sort {
            by: SortBy::When,
            descending: true,
        }
    }
}

/// What the Journal shows: an entry must pass every part that is set.
#[derive(Debug, Clone, Default)]
pub struct Filter {
    /// Every word must be found, in any case, in the document name, a
    /// material name (the entry's or a step's), the machine name or the
    /// rating note.
    pub text: String,
    pub when: When,
    /// A [`machine_name`].
    pub machine: Option<String>,
    /// A material id, the entry's or a step's.
    pub material: Option<String>,
    pub end: Option<EndKind>,
    pub rating: Option<RatingKind>,
    pub kind: Option<Kind>,
    /// Jobs on the test machine show only when true.
    pub developer: bool,
}

/// How the job ended. An entry without `end` counts as Done: 0.1.0 wrote
/// no `end` and logged only a send that finished, and every entry the job
/// runner writes since 0.2.0 has one.
pub fn end_kind(e: &CutEntry) -> EndKind {
    match e.end {
        Some(JobEnd::Stopped) => EndKind::Stopped,
        Some(JobEnd::CancelledAtPlotter) => EndKind::CancelledAtPlotter,
        Some(JobEnd::Failed { .. }) => EndKind::Failed,
        Some(JobEnd::Done) | None => EndKind::Done,
    }
}

/// The machine's name then, else the plotter's.
pub fn machine_name(e: &CutEntry) -> &str {
    e.machine.as_deref().unwrap_or(&e.plotter)
}

/// The entry's material id, then each step's, without repeats.
pub fn material_ids(e: &CutEntry) -> Vec<&str> {
    let mut ids: Vec<&str> = Vec::new();
    for id in std::iter::once(e.material_id.as_str())
        .chain(e.steps.iter().map(|s| s.material_id.as_str()))
    {
        if !ids.contains(&id) {
            ids.push(id);
        }
    }
    ids
}

/// A calibration cut, or a job whose every step is a run of a force
/// ladder.
pub fn kind(e: &CutEntry) -> Kind {
    if e.is_calibration() || (!e.steps.is_empty() && (0..e.steps.len()).all(|i| e.of_a_ladder(i))) {
        Kind::Calibration
    } else {
        Kind::Designs
    }
}

/// Whether the job's cut worked: `Some(true)` when it was rated and every
/// rated step that is not a ladder run worked. `None` when it was not
/// rated, or only ladder squares were (those are tries, not the cut).
pub fn good(e: &CutEntry) -> Option<bool> {
    let rating = e.rating.as_ref()?;
    let mut rated = rating
        .steps
        .iter()
        .filter(|(i, _)| !e.of_a_ladder(*i as usize))
        .peekable();
    rated.peek()?;
    Some(rated.all(|(_, r)| *r == CutResult::Worked))
}

/// The steps of the job as the Journal shows them: a force ladder counts
/// once (its first run). An entry without steps (the old shape) gives one
/// step built from its own fields.
///
/// The values are as logged. For an HPGL job (`language`) the speed and
/// force are the material's, not what was sent.
pub fn logged_steps(e: &CutEntry) -> Vec<LoggedStep> {
    if e.steps.is_empty() {
        return vec![LoggedStep {
            name: "Cut".into(),
            tool: flatcraft_core::document::Tool::Blade,
            material_id: e.material_id.clone(),
            material: e.material.clone(),
            speed: e.speed,
            force: e.force,
            passes: e.passes,
            state: match end_kind(e) {
                EndKind::Failed => StepState::Failed,
                EndKind::Stopped | EndKind::CancelledAtPlotter => StepState::Stopped,
                EndKind::Done => StepState::Done,
            },
            blade: e.blade.clone(),
            blade_depth: e.blade_depth,
            cut_intent: e.cut_intent,
            ladder: None,
            step_id: None,
            material_type: String::new(),
        }];
    }
    let mut seen: Vec<u32> = Vec::new();
    e.steps
        .iter()
        .filter(|s| match (s.ladder, s.step_id) {
            (Some(_), Some(id)) => {
                let first = !seen.contains(&id);
                seen.push(id);
                first
            }
            _ => true,
        })
        .cloned()
        .collect()
}

/// The indexes into `entries` that pass `filter`, in `sort` order. `now`
/// and `tz` give "today"; an entry's day is its date in `tz`.
pub fn select(
    entries: &[CutEntry],
    filter: &Filter,
    sort: Sort,
    now: jiff::Timestamp,
    tz: &jiff::tz::TimeZone,
) -> Vec<usize> {
    let today = tz.to_datetime(now).date();
    let words: Vec<String> = filter
        .text
        .split_whitespace()
        .map(str::to_lowercase)
        .collect();
    let mut picked: Vec<usize> = (0..entries.len())
        .filter(|&i| passes(&entries[i], filter, &words, today, tz))
        .collect();
    picked.sort_by(|&a, &b| {
        let (a, b) = (&entries[a], &entries[b]);
        let primary = compare(a, b, sort.by);
        let primary = if sort.descending {
            primary.reverse()
        } else {
            primary
        };
        // The tie-break does not flip with the direction.
        primary
            .then_with(|| b.date.cmp(&a.date))
            .then_with(|| a.id.cmp(&b.id))
    });
    picked
}

fn passes(
    e: &CutEntry,
    f: &Filter,
    words: &[String],
    today: jiff::civil::Date,
    tz: &jiff::tz::TimeZone,
) -> bool {
    (f.developer || e.target != Target::Test)
        && when_matches(e, f.when, today, tz)
        && f.machine.as_deref().is_none_or(|m| machine_name(e) == m)
        && f.material
            .as_deref()
            .is_none_or(|m| material_ids(e).contains(&m))
        && f.end.is_none_or(|k| end_kind(e) == k)
        && f.rating.is_none_or(|k| rating_matches(e, k))
        && f.kind.is_none_or(|k| kind(e) == k)
        && text_matches(e, words)
}

fn when_matches(
    e: &CutEntry,
    when: When,
    today: jiff::civil::Date,
    tz: &jiff::tz::TimeZone,
) -> bool {
    if when == When::Any {
        return true;
    }
    let Ok(ts) = e.date.parse::<jiff::Timestamp>() else {
        return false;
    };
    let day = tz.to_datetime(ts).date();
    match when {
        When::Any => true,
        When::Today => day == today,
        When::ThisWeek => {
            let back = i64::from(today.weekday().to_monday_zero_offset());
            let Ok(monday) = today.checked_sub(jiff::Span::new().days(back)) else {
                return false;
            };
            let sunday = monday
                .checked_add(jiff::Span::new().days(6))
                .unwrap_or(today);
            (monday..=sunday).contains(&day)
        }
        When::ThisMonth => day.year() == today.year() && day.month() == today.month(),
        When::ThisYear => day.year() == today.year(),
        When::Range { from, to } => (from..=to).contains(&day),
    }
}

fn rated(e: &CutEntry) -> bool {
    e.rating.as_ref().is_some_and(|r| !r.steps.is_empty())
}

fn rating_matches(e: &CutEntry, k: RatingKind) -> bool {
    match k {
        RatingKind::Rated => rated(e),
        RatingKind::NotRated => !rated(e),
        RatingKind::Good => good(e) == Some(true),
        RatingKind::NotGood => good(e) == Some(false),
    }
}

fn text_matches(e: &CutEntry, words: &[String]) -> bool {
    if words.is_empty() {
        return true;
    }
    let mut hay = String::new();
    let mut add = |t: &str| {
        hay.push_str(&t.to_lowercase());
        hay.push('\n');
    };
    add(&e.document);
    add(&e.material);
    for s in &e.steps {
        add(&s.material);
    }
    add(machine_name(e));
    if let Some(r) = &e.rating {
        add(&r.note);
    }
    words.iter().all(|w| hay.contains(w.as_str()))
}

/// The order of `a` and `b` by one column, ascending.
fn compare(a: &CutEntry, b: &CutEntry, by: SortBy) -> Ordering {
    match by {
        SortBy::When => a.date.cmp(&b.date),
        SortBy::Document => a.document.to_lowercase().cmp(&b.document.to_lowercase()),
        SortBy::Machine => machine_name(a)
            .to_lowercase()
            .cmp(&machine_name(b).to_lowercase()),
        SortBy::Material => a.material.to_lowercase().cmp(&b.material.to_lowercase()),
        SortBy::End => end_rank(a).cmp(&end_rank(b)),
        SortBy::Rating => rating_rank(a).cmp(&rating_rank(b)),
    }
}

fn end_rank(e: &CutEntry) -> u8 {
    match end_kind(e) {
        EndKind::Done => 0,
        EndKind::Failed => 1,
        EndKind::Stopped => 2,
        EndKind::CancelledAtPlotter => 3,
    }
}

/// Not rated (and rated only on ladder squares), then not good, then
/// Worked.
fn rating_rank(e: &CutEntry) -> u8 {
    match good(e) {
        None => 0,
        Some(false) => 1,
        Some(true) => 2,
    }
}
