//! The guard of the hover cards. Every window of `common::harness_sized`
//! collects the cards it draws, the open ones and the others, and checks
//! their length when the test ends: [`Watch`].

use std::sync::{Arc, Mutex};

use flatcraft::ui::groups::{self, CardLog, full, parts};

/// The most words of both parts of a card together. The short part has at
/// most [`groups::SHORT_WORDS`].
pub const BOTH_WORDS: usize = 60;

/// The most words of one note: a short text about the state now. The
/// longest one says that the mat is not calibrated yet.
pub const NOTE_WORDS: usize = 20;

/// The most words of the short part and its notes together: what shows at
/// once.
pub const NOW_WORDS: usize = groups::SHORT_WORDS + NOTE_WORDS;

/// The most words of a card with the data of a material: its rest has the
/// tips and what the mat and the backing do.
pub const MATERIAL_WORDS: usize = 160;

/// Lists of facts, by the words they start with, each with the reason why
/// they have no limit. Only the list has none: the words of the card before
/// and after it count.
const FACT_SHEETS: &[(&str, &str)] = &[(
    "Machine: ",
    "a row in Jobs or on the cut list is cut short, so its card has every fact of it, a line each: the machine, the material, the size, the state, the day",
)];

/// The end of the card of a document's tab. Before it stands what the
/// person wrote about the project, or the whole path of the file: the tab
/// has room for neither.
const OF_A_DOCUMENT: &str = "\u{2028}A click shows this document.";

/// The start of texts of the engine whose first sentence is longer than a
/// short part. Agents read these texts too, so their words stay.
pub const ENGINE_NO_REST: &[&str] = &[
    "Where the shapes of a merged outline touch",
    "Two 25 mm squares: the left one (the right one",
    "Adds a test pattern with the peel test only (two",
    "Sets the strategy of this document to Outlines last:",
    "Install the font, restart FlatCraft and reload the file,",
    "To write them with a pen, set Tool to Pen in the",
];

/// The start of texts of the engine with more words than a card has.
pub const ENGINE_LONG: &[&str] = &[
    "Both edges of such a thin strip lie inside",
    "Both edges of a part that is left out",
    "Where the shapes of a merged outline touch",
];

/// A word is what stands between two spaces.
pub fn words(text: &str) -> usize {
    text.split_whitespace().count()
}

/// The notes of `text`, one by one.
pub fn notes(text: &str) -> Vec<&str> {
    text.split('\u{fdd0}')
        .skip(1)
        .map(|n| n.split('\u{fdd1}').next().unwrap_or(n))
        .collect()
}

/// The words of the short part of `text` and of both parts, without the
/// notes: they show at once, and [`NOTE_WORDS`] and [`NOW_WORDS`] count them.
pub fn counted(text: &str) -> (usize, usize) {
    let text = groups::without_notes(text);
    (words(parts(&text).0), words(&full(&text)))
}

/// Whether `text` is the card of a material: it says how the mat holds it.
fn of_material(text: &str) -> bool {
    text.contains("The mat's tack is how sticky it is")
}

/// `text` without its list of facts: from the first fact to the end of the
/// note or the part it stands in.
fn without_facts(text: &str) -> String {
    if let Some(at) = text.find(OF_A_DOCUMENT) {
        return text[at..].to_string();
    }
    let starts = FACT_SHEETS.iter().filter_map(|(first, _)| {
        let line = format!("\u{2028}{first}");
        let later = || text.find(&line);
        (text.starts_with(first).then_some(0)).or_else(later)
    });
    let Some(at) = starts.min() else {
        return text.to_string();
    };
    let end = text[at..].find(['\u{fdd1}', '\n']);
    let after = end.map_or("", |e| &text[at + e..]);
    format!("{}{after}", &text[..at])
}

/// What is too long in `text`, with the count and the limit.
pub fn too_long(text: &str) -> Option<String> {
    let text = without_facts(text);
    let text = text.as_str();
    let of_engine = |list: &[&str]| list.iter().any(|s| text.starts_with(s));
    let (short, both) = counted(text);
    let limit = groups::SHORT_WORDS;
    if short > limit && !of_engine(ENGINE_NO_REST) {
        return Some(format!("a short part of {short} words, at most {limit}"));
    }
    // On Linux it ends in the lines of the udev rule and a command, which
    // are longer than a card and cannot be shorter.
    let linux = text == flatcraft::ui::devices::not_connected_card(true);
    let limit = if of_material(text) {
        MATERIAL_WORDS
    } else {
        BOTH_WORDS
    };
    if both > limit && !linux && !of_engine(ENGINE_LONG) {
        return Some(format!("{both} words in both parts, at most {limit}"));
    }
    if let Some(n) = notes(text)
        .iter()
        .map(|n| words(n))
        .find(|n| *n > NOTE_WORDS)
    {
        return Some(format!("a note of {n} words, at most {NOTE_WORDS}"));
    }
    let now = words(parts(text).0);
    (now > NOW_WORDS && !of_engine(ENGINE_NO_REST))
        .then(|| format!("{now} words at once, at most {NOW_WORDS}"))
}

/// What a window collects: its cards, and the long names of the test.
#[derive(Clone, Default)]
struct Seen {
    log: CardLog,
    names: Arc<Mutex<Vec<String>>>,
}

fn seen_id() -> egui::Id {
    egui::Id::unique("flatcraft-tests-cards")
}

/// Lives as long as the window of a test and checks its cards at the end.
/// The window's own closure holds it, so a card that is too long fails the
/// test like any other check.
#[derive(Default)]
pub struct Watch(Seen);

impl Watch {
    /// What collects the cards once the window is there.
    pub fn started(&self) -> Started {
        Started(self.0.clone())
    }
}

pub struct Started(Seen);

impl Started {
    /// Collects the cards of the window of `ctx` from now on.
    pub fn on(self, ctx: &egui::Context) {
        groups::log_cards(ctx, self.0.log.clone());
        ctx.data_mut(|d| d.insert_temp(seen_id(), self.0));
    }
}

/// The cards the window of `ctx` drew so far.
pub fn drawn(ctx: &egui::Context) -> std::collections::BTreeSet<(String, String)> {
    let seen: Seen = ctx
        .data(|d| d.get_temp(seen_id()))
        .expect("a watched window");
    let log = seen.log.lock().unwrap();
    log.clone()
}

/// For a test with a long name on purpose: `name` counts as one word on the
/// cards of this window. All other names count with every word.
pub fn long_name(ctx: &egui::Context, name: &str) {
    let seen: Seen = ctx
        .data(|d| d.get_temp(seen_id()))
        .expect("a watched window");
    seen.names.lock().unwrap().push(name.to_string());
}

/// The cards of `seen` that are too long, as the test says it.
fn wrong(seen: &Seen) -> Vec<String> {
    let cards = seen.log.lock().unwrap_or_else(|e| e.into_inner());
    let names = seen.names.lock().unwrap_or_else(|e| e.into_inner());
    cards
        .iter()
        .filter_map(|(title, text)| {
            let short = names.iter().fold(text.clone(), |t, n| t.replace(n, "Name"));
            let why = too_long(&short)?;
            Some(format!("{why}\n  title: {title}\n  text: {text:?}"))
        })
        .collect()
}

impl Drop for Watch {
    fn drop(&mut self) {
        // The real failure stays the one to read.
        if std::thread::panicking() {
            return;
        }
        let wrong = wrong(&self.0);
        assert!(
            wrong.is_empty(),
            "{} hover cards are too long:\n\n{}\n\nSay in the short part what the thing does, put a state into a note (groups::with_note) and all else into the rest, behind the first line break. The rules are in docs/design/ui-rules.md, \"The text of a hover card\".",
            wrong.len(),
            wrong.join("\n\n")
        );
    }
}
