//! The list of handwriting models a person added, each picked like a font.
//! The list is in the preferences ([`HandwritingPrefs`]). The model of a
//! hand is a file beside it ([`super::own`]), and so is its sample: one
//! line in that hand, written once and kept as strokes.

use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::Arc;

use flatcraft_core::fsio;
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::Strokes;
use super::own::{self, ENDING, NO_NAME, SAMPLE};

/// So many hands can be added.
pub const MAX_HANDS: usize = 20;
/// The hand that ships with FlatCraft. No other one gets this name.
pub const BUILT_IN_NAME: &str = "Built-in";
/// The line a sample shows.
pub const SAMPLE_WORDS: &str = "Made by hand, sort of.";

/// The first letters of the sha256 that name a hand.
const ID_LETTERS: usize = 12;
const MAX_NAME_CHARS: usize = 60;
/// No sample FlatCraft wrote is near this.
const MAX_SAMPLE_BYTES: u64 = 4 << 20;

/// Which hand it is: the start of the sha256 of the file it was made from.
/// So the same file is the same hand on every computer.
#[derive(Debug, Clone, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize)]
pub struct HandId(String);

impl HandId {
    /// The id of what the person picked, the files one after the other.
    pub fn of(files: &[&[u8]]) -> Self {
        let mut sum = Sha256::new();
        files.iter().for_each(|f| sum.update(f));
        let mut text: String = (sum.finalize().iter())
            .map(|b| format!("{b:02x}"))
            .collect();
        text.truncate(ID_LETTERS);
        Self(text)
    }

    /// `None` when `text` is no id. An id names a file, so nothing else
    /// may pass here.
    pub fn parse(text: &str) -> Option<Self> {
        let hex = |b: u8| matches!(b, b'0'..=b'9' | b'a'..=b'f');
        (text.len() == ID_LETTERS && text.bytes().all(hex)).then(|| Self(text.into()))
    }

    pub fn as_str(&self) -> &str {
        &self.0
    }

    /// The name of its model file.
    pub fn file(&self) -> String {
        format!("{}.{ENDING}", self.0)
    }
}

impl fmt::Display for HandId {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(&self.0)
    }
}

/// One handwriting of the list.
#[derive(Clone, Serialize)]
pub struct Hand {
    pub id: HandId,
    /// What the person calls it.
    pub name: String,
    /// How many of the test words could be read, of how many. 0 when it is
    /// not known.
    pub passed: u32,
    pub tries: u32,
    /// [`SAMPLE_WORDS`] in this hand, for one that was just added. It is not
    /// in the preferences: [`load_sample`] reads it.
    #[serde(skip)]
    pub sample: Option<Strokes>,
    /// The name the model has in its file, which every line it writes keeps.
    /// It finds the hand of a handwriting from before there was a list.
    pub letters_from: String,
}

/// Without the names: they are nobody's business in a log.
impl fmt::Debug for Hand {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("Hand")
            .field("id", &self.id)
            .field("passed", &self.passed)
            .field("tries", &self.tries)
            .finish_non_exhaustive()
    }
}

/// The sample does not count: it may not be loaded.
impl PartialEq for Hand {
    fn eq(&self, other: &Self) -> bool {
        let all = |h: &Self| {
            let Self {
                id,
                name,
                passed,
                tries,
                sample: _,
                letters_from,
            } = h.clone();
            (id, name, passed, tries, letters_from)
        };
        all(self) == all(other)
    }
}

/// The hands the person added, in the preferences.
#[derive(Debug, Clone, PartialEq, Default, Serialize)]
pub struct HandwritingPrefs {
    /// The hand used last, `None` for the built-in one. It is in the list.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub last: Option<HandId>,
    pub hands: Vec<Hand>,
}

impl HandwritingPrefs {
    /// The hand with this id, if it is in the list.
    pub fn find(&self, id: &HandId) -> Option<&Hand> {
        self.hands.iter().find(|h| h.id == *id)
    }

    /// The hand used last; `None` for the built-in one.
    pub fn chosen(&self) -> Option<&Hand> {
        self.find(self.last.as_ref()?)
    }

    /// `name` as a hand can have it: on one line, not too long, and with a
    /// number when another one has it already.
    pub fn unique_name(&self, name: &str) -> String {
        let name = clean_name(name);
        let taken = |name: &str| {
            let name = name.to_lowercase();
            let mut all = self.hands.iter().map(|h| &*h.name);
            name == BUILT_IN_NAME.to_lowercase() || all.any(|n| n.to_lowercase() == name)
        };
        if !taken(&name) {
            return name;
        }
        let numbered = |n: usize| {
            let number = format!(" {n}");
            let room = MAX_NAME_CHARS - number.len();
            let start: String = name.chars().take(room).collect();
            format!("{}{number}", start.trim_end())
        };
        // The list ends, so one of them is free.
        (2..).map(numbered).find(|n| !taken(n)).unwrap_or(name)
    }

    /// Puts `hand` into the list, in the place of the one with its id.
    pub fn add(&mut self, hand: Hand) {
        match self.hands.iter_mut().find(|h| h.id == hand.id) {
            Some(old) => *old = hand,
            None => self.hands.push(hand),
        }
    }

    /// Takes a hand out of the list. Once that is stored
    /// ([`crate::prefs::Preferences::update`]), [`own::sweep`] deletes its
    /// files.
    pub fn remove(&mut self, id: &HandId) {
        self.hands.retain(|h| h.id != *id);
        self.last.take_if(|last| last == id);
    }

    /// Does here what made `draft` out of `base`, hand by hand: what another
    /// window stored meanwhile stays. Two windows together may put more than
    /// [`MAX_HANDS`] into the list: no hand is thrown away for that.
    pub fn merge(&mut self, draft: &Self, base: &Self) {
        for old in &base.hands {
            if draft.find(&old.id).is_none() {
                self.remove(&old.id);
            }
        }
        for new in &draft.hands {
            let was = base.find(&new.id);
            // Another window removed it.
            let gone = was.is_some() && self.find(&new.id).is_none();
            if was == Some(new) || gone {
                continue;
            }
            let others = Self {
                last: None,
                hands: (self.hands.iter().filter(|h| h.id != new.id))
                    .cloned()
                    .collect(),
            };
            let mut new = new.clone();
            new.name = others.unique_name(&new.name);
            self.add(new);
        }
        if draft.last != base.last {
            self.last.clone_from(&draft.last);
        }
        if self.chosen().is_none() {
            self.last = None;
        }
    }

    pub(crate) fn is_default(&self) -> bool {
        *self == Self::default()
    }

    /// The list in the preferences file, or the one model of 0.5.0 (`own`
    /// and `model`). A broken entry loses only itself, and what is missing
    /// in an entry only that: the id is all it needs. [`own::sweep`] keeps
    /// the files of what could not be read.
    pub(crate) fn from_toml(value: &toml::Value) -> Self {
        let mut list = Self::default();
        let hands = value.get("hands").and_then(toml::Value::as_array);
        for entry in hands.into_iter().flatten() {
            let id = entry.get("id").and_then(toml::Value::as_str);
            if let Some(id) = id.and_then(HandId::parse)
                && list.find(&id).is_none()
            {
                list.hands.push(hand_from(id, entry));
            }
        }
        let last = value.get("last").and_then(toml::Value::as_str);
        list.last = last.and_then(HandId::parse);
        if let Some(old) = value.get("model")
            && let Some(file) = old.get("file").and_then(toml::Value::as_str)
            && let Some(id) = own::stem(file, ENDING).and_then(HandId::parse)
            && list.find(&id).is_none()
        {
            list.hands.push(hand_from(id.clone(), old));
            if value.get("own").and_then(toml::Value::as_bool) == Some(true) {
                list.last = Some(id);
            }
        }
        if list.chosen().is_none() {
            list.last = None;
        }
        list
    }
}

fn hand_from(id: HandId, entry: &toml::Value) -> Hand {
    let text = |key| entry.get(key).and_then(toml::Value::as_str);
    let number = |key| {
        let n = entry.get(key).and_then(toml::Value::as_integer);
        n.and_then(|n| u32::try_from(n).ok()).unwrap_or(0)
    };
    let name = text("name").unwrap_or(NO_NAME);
    Hand {
        id,
        name: name.into(),
        passed: number("passed"),
        tries: number("tries"),
        sample: None,
        letters_from: text("letters_from").unwrap_or(name).into(),
    }
}

/// `name` on one line, without signs nobody can see and not too long.
pub(super) fn clean_name(name: &str) -> String {
    let unseen = |c: char| {
        matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let seen: String = (name.chars().filter(|c| !unseen(*c)))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = seen.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(MAX_NAME_CHARS).collect();
    match name.trim_end() {
        "" => NO_NAME.into(),
        name => name.into(),
    }
}

/// A sample as it is in its file.
#[derive(Serialize, Deserialize)]
struct SampleFile {
    paths: Vec<Vec<[f64; 2]>>,
    hard_to_read: bool,
}

/// The sample of the hand `id`, `None` when there is none that can be
/// read. It reads a file: not for the thread of the window.
pub fn load_sample(config_dir: &Path, id: &HandId) -> Option<Strokes> {
    let path = own::beside(config_dir, id, SAMPLE);
    // Asked before it is opened: a pipe would wait for ever.
    if !fs::metadata(&path).ok()?.is_file() {
        return None;
    }
    let mut text = String::new();
    let file = File::open(path).ok()?;
    file.take(MAX_SAMPLE_BYTES).read_to_string(&mut text).ok()?;
    let sample: SampleFile = serde_json::from_str(&text).ok()?;
    let finite = sample
        .paths
        .iter()
        .flatten()
        .flatten()
        .all(|v| v.is_finite());
    finite.then(|| Strokes {
        paths: Arc::new(sample.paths),
        hard_to_read: sample.hard_to_read,
    })
}

/// Keeps `sample` as the one of the hand `id`, beside its model.
///
/// # Errors
///
/// The file cannot be written.
pub fn keep_sample(config_dir: &Path, id: &HandId, sample: &Strokes) -> io::Result<()> {
    write_sample(config_dir, id, sample, &fsio::write_atomic)
}

pub(super) fn write_sample(
    config_dir: &Path,
    id: &HandId,
    sample: &Strokes,
    write: &own::Write<'_>,
) -> io::Result<()> {
    let file = SampleFile {
        paths: sample.paths.to_vec(),
        hard_to_read: sample.hard_to_read,
    };
    let bytes = serde_json::to_vec(&file).map_err(io::Error::other)?;
    write(&own::beside(config_dir, id, SAMPLE), &bytes)
}
