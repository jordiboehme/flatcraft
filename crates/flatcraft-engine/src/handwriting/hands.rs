//! The list of handwriting models a person added, each picked like a font.
//! The list is in the preferences ([`HandwritingPrefs`]). The model of a
//! hand is a file beside it ([`super::own`]), and so is its sample: one
//! line in that hand, written once and kept as strokes.

use std::borrow::Cow;
use std::collections::BTreeSet;
use std::fmt;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::Path;
use std::sync::Arc;

use flatcraft_core::document::Document;
use flatcraft_core::fsio;
use flatcraft_core::handwriting::{HandRef, Handwriting};
use serde::{Deserialize, Serialize};
use sha2::{Digest as _, Sha256};

use super::own::{self, ENDING, NO_NAME, SAMPLE};
use super::{Ready, Strokes};

/// So many hands can be added.
pub const MAX_HANDS: usize = 20;
/// The hand that ships with FlatCraft. No other one gets this name.
pub const BUILT_IN_NAME: &str = "Built-in";
/// Its id. It is no [`HandId`], so no file ever has it.
pub const BUILT_IN_ID: &str = "built-in";
/// The line a sample shows.
pub const SAMPLE_WORDS: &str = "Made by hand, sort of.";

/// The first letters of the sha256 that name a hand.
const ID_LETTERS: usize = 12;
/// No hand has a longer name.
pub const MAX_NAME_CHARS: usize = 60;
/// No sample FlatCraft wrote is near this.
const MAX_SAMPLE_BYTES: u64 = 4 << 20;
/// What a line says instead of a file name that several hands came from: one
/// of them wrote it, and nobody knows which. It fits no hand.
const ONE_OF_SEVERAL: &str = "own hand";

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
    /// The name the model has in its file, often a file name. It finds the
    /// hand of a handwriting from before there was a list, and stays in the
    /// preferences: no line written now has it.
    pub letters_from: String,
    /// The id of its finished model file, when that is another one than
    /// `id`. 0.5.0 took that for the id of the hand. `None` in a list from
    /// before it was noted.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub model: Option<HandId>,
}

impl Hand {
    /// It as a handwriting keeps it.
    pub fn to_ref(&self) -> HandRef {
        HandRef {
            id: self.id.as_str().into(),
            name: self.name.clone(),
        }
    }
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
                model,
            } = h.clone();
            (id, name, passed, tries, letters_from, model)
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

    /// Calls the hand `id` `name`, cleaned and with a number when another one
    /// has it ([`unique_name`](Self::unique_name)). `false` when there is no
    /// such hand or nothing to see in `name`: then nothing changes.
    pub fn rename(&mut self, id: &HandId, name: &str) -> bool {
        let others = Self {
            last: None,
            hands: (self.hands.iter().filter(|h| h.id != *id))
                .cloned()
                .collect(),
        };
        let hand = self.hands.iter_mut().find(|h| h.id == *id);
        let Some(hand) = hand.filter(|_| !visible(name).is_empty()) else {
            return false;
        };
        hand.name = others.unique_name(name);
        true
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

/// One hand there is on this computer.
#[derive(Clone, PartialEq)]
pub struct HandNow {
    pub hand: HandRef,
    /// The name its model gives the lines ([`Hand::letters_from`]).
    pub letters_from: String,
    /// The id of its finished model file ([`Hand::model`]).
    pub model: Option<HandId>,
    /// Whether FlatCraft can write with it.
    pub ready: Ready,
}

/// Without the names, as with [`Hand`].
impl fmt::Debug for HandNow {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_struct("HandNow")
            .field("hand", &self.hand)
            .finish_non_exhaustive()
    }
}

impl HandNow {
    fn is_built_in(&self) -> bool {
        self.hand.id == BUILT_IN_ID
    }

    pub(super) fn built_in(letters_from: &str, ready: Ready) -> Self {
        Self {
            hand: HandRef {
                id: BUILT_IN_ID.into(),
                name: BUILT_IN_NAME.into(),
            },
            letters_from: letters_from.into(),
            model: None,
            ready,
        }
    }

    pub(super) fn of(hand: &Hand, ready: Ready) -> Self {
        Self {
            hand: hand.to_ref(),
            letters_from: hand.letters_from.clone(),
            model: hand.model.clone(),
            ready,
        }
    }
}

/// The hands there are on this computer, the built-in one first
/// ([`crate::Session::hands`]).
#[derive(Debug, Clone, PartialEq)]
pub struct Hands {
    built_in: HandNow,
    own: Vec<HandNow>,
    /// The index in `own` of the one used last, `None` for the built-in one.
    last: Option<usize>,
}

impl Hands {
    pub(super) fn new(
        built_in: HandNow,
        own: impl Iterator<Item = HandNow>,
        last: Option<&HandId>,
    ) -> Self {
        let own: Vec<HandNow> = own.collect();
        let last = last.and_then(|id| own.iter().position(|h| h.hand.id == id.as_str()));
        Self {
            built_in,
            own,
            last,
        }
    }

    /// All of them, the built-in one first.
    pub fn iter(&self) -> impl Iterator<Item = &HandNow> {
        std::iter::once(&self.built_in).chain(&self.own)
    }

    /// The one used last: a new handwriting starts with it.
    pub fn last(&self) -> &HandNow {
        let own = self.last.and_then(|i| self.own.get(i));
        own.unwrap_or(&self.built_in)
    }

    /// The one with this id, or the one whose finished model file has it: a
    /// hand of 0.5.0 that was removed and added again.
    pub fn find(&self, id: &str) -> Option<&HandNow> {
        let model = |h: &&HandNow| h.model.as_ref().is_some_and(|m| m.as_str() == id);
        (self.iter().find(|h| h.hand.id == id)).or_else(|| self.iter().find(model))
    }

    /// Who wrote a line that says `model`.
    fn wrote(&self, model: &str) -> Wrote<'_> {
        if HandId::parse(model).is_some()
            && let Some(hand) = self.find(model)
        {
            return Wrote::One(hand);
        }
        if model == ONE_OF_SEVERAL {
            return Wrote::NotKnown;
        }
        let mut fit = self.iter().filter(|h| h.letters_from == model);
        match (fit.next(), fit.next()) {
            (None, _) => Wrote::NotKnown,
            (Some(one), None) => Wrote::One(one),
            // The name of the built-in model is no secret.
            (Some(one), Some(_)) if one.is_built_in() => Wrote::NotKnown,
            _ => Wrote::OneOfSeveral,
        }
    }

    /// The one an agent calls `text`: its id, or its name.
    ///
    /// # Errors
    ///
    /// There is none, or there are several. It says which there are.
    pub fn named(&self, text: &str) -> Result<HandRef, String> {
        let text = text.trim();
        if let Some(h) = self.find(text) {
            return Ok(h.hand.clone());
        }
        let lower = text.to_lowercase();
        let mut all: Vec<&HandRef> = (self.iter().map(|h| &h.hand))
            .filter(|h| h.name.to_lowercase() == lower)
            .collect();
        if all.iter().any(|h| h.name == text) {
            all.retain(|h| h.name == text);
        }
        let asked: String = text.chars().take(MAX_NAME_CHARS).collect();
        let list = |of: &mut dyn Iterator<Item = &str>| of.collect::<Vec<_>>().join(", ");
        match all[..] {
            [hand] => Ok(hand.clone()),
            [] => Err(format!(
                "There is no hand called \"{asked}\". These are here: {}.",
                list(&mut self.iter().map(|h| &*h.hand.name))
            )),
            _ => Err(format!(
                "Several hands are called \"{asked}\". Take the id of the one you mean: {}.",
                list(&mut all.iter().map(|h| &*h.id))
            )),
        }
    }
}

/// The hand a line says it is from.
enum Wrote<'a> {
    One(&'a HandNow),
    /// Hands the person added from files with the same name.
    OneOfSeveral,
    NotKnown,
}

/// The hand of a handwriting, seen from this computer.
#[derive(Clone, PartialEq)]
pub enum Whose {
    /// It is here, with the name it has here now.
    Here(HandRef),
    /// The one with this name wrote it, and it is not on this computer.
    NotHere(String),
    /// Nobody knows: its lines are from before a handwriting kept its hand,
    /// and no hand or several fit them.
    NotKnown,
}

/// Without the names, as with [`Hand`].
impl fmt::Debug for Whose {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        match self {
            Self::Here(hand) => f.debug_tuple("Here").field(hand).finish(),
            Self::NotHere(_) => f.write_str("NotHere"),
            Self::NotKnown => f.write_str("NotKnown"),
        }
    }
}

/// Whose hand `h` is. The id counts, not the name: another hand with the
/// same name never takes its place. Lines without a hand say only what
/// their model is called, and one hand alone must fit all of them.
pub fn of(h: &Handwriting, hands: &Hands) -> Whose {
    if let Some(hand) = &h.hand {
        return match hands.find(&hand.id) {
            Some(here) => Whose::Here(here.hand.clone()),
            None => Whose::NotHere(clean_name(&hand.name)),
        };
    }
    let mut all: Option<&HandNow> = None;
    for line in h.lines.iter().filter(|l| !l.model.is_empty()) {
        match (hands.wrote(&line.model), all) {
            (Wrote::One(one), None) => all = Some(one),
            (Wrote::One(one), Some(all)) if one.hand.id == all.hand.id => {}
            _ => return Whose::NotKnown,
        }
    }
    all.map_or(Whose::NotKnown, |one| Whose::Here(one.hand.clone()))
}

/// Whether the lines of `h` come from different models. A line from before
/// a hand was noted and a new one of the same hand do not.
pub fn is_mixed(h: &Handwriting, hands: &Hands) -> bool {
    let now = named_now(h, hands);
    let mut models = (now.as_ref().unwrap_or(h).lines.iter())
        .map(|l| &l.model)
        .filter(|m| !m.is_empty());
    let first = models.next();
    models.any(|m| Some(m) != first)
}

/// `h` as others may see it: its hand has the name the person gave it last,
/// and no line says the name of a file. `None` when there is nothing to
/// change, as for a hand that is not in `hands`: only its own computer
/// knows better.
fn named_now(h: &Handwriting, hands: &Hands) -> Option<Handwriting> {
    let mut now = h.clone();
    if let Some(hand) = &mut now.hand {
        let here = hands.find(&hand.id).filter(|h| !h.is_built_in())?;
        hand.name.clone_from(&here.hand.name);
        // One hand wrote all of them.
        for line in now.lines.iter_mut().filter(|l| !l.model.is_empty()) {
            line.model.clone_from(&here.hand.id);
        }
    } else {
        for line in &mut now.lines {
            match hands.wrote(&line.model) {
                Wrote::One(one) if !one.is_built_in() => line.model.clone_from(&one.hand.id),
                Wrote::OneOfSeveral => line.model = ONE_OF_SEVERAL.into(),
                _ => {}
            }
        }
        if let Whose::Here(hand) = of(&now, hands)
            && hand.id != BUILT_IN_ID
        {
            now.hand = Some(hand);
        }
    }
    (now != *h).then_some(now)
}

/// A hand somebody removed while this FlatCraft runs, as it was then.
#[derive(Debug, Clone)]
pub(crate) struct Gone {
    hand: Hand,
    /// The documents that were open. In others it is a hand that is not
    /// here, like any other.
    docs: BTreeSet<u64>,
}

/// Keeps in `gone` what `list` had and `now` does not have any more. `docs`
/// are the documents that may still hold it.
pub(crate) fn note_gone(
    gone: &mut Vec<Gone>,
    list: &HandwritingPrefs,
    now: &HandwritingPrefs,
    docs: impl Iterator<Item = u64> + Clone,
) {
    let new = (list.hands.iter()).filter(|h| now.find(&h.id).is_none());
    for hand in new {
        gone.retain(|g| g.hand.id != hand.id);
        gone.push(Gone {
            hand: hand.clone(),
            docs: docs.clone().collect(),
        });
    }
    gone.retain(|g| now.find(&g.hand.id).is_none());
}

/// The names the hands have now, for all that leaves the memory: a project,
/// a copy of it, an answer to an agent ([`crate::Session::names`]). The
/// documents in memory stay as they are, so a new name changes none of them.
#[derive(Debug)]
pub(crate) struct Names {
    here: Hands,
    gone: Hands,
}

impl Names {
    /// For the document `doc`. It asks nobody for a model or a lock: the
    /// panic hook needs it too.
    pub(crate) fn new(built_in: &str, list: &HandwritingPrefs, gone: &[Gone], doc: u64) -> Self {
        let hands = |own: &mut dyn Iterator<Item = &Hand>| {
            let own = own.map(|h| HandNow::of(h, Ready::NotLoaded));
            Hands::new(HandNow::built_in(built_in, Ready::NotLoaded), own, None)
        };
        let gone = gone.iter().filter(|g| g.docs.contains(&doc));
        Self {
            here: hands(&mut list.hands.iter()),
            gone: hands(&mut gone.map(|g| &g.hand)),
        }
    }

    /// `h` with the names of now.
    pub(crate) fn of<'a>(&self, h: &'a Handwriting) -> Cow<'a, Handwriting> {
        match named_now(h, &self.here).or_else(|| named_now(h, &self.gone)) {
            Some(now) => Cow::Owned(now),
            None => Cow::Borrowed(h),
        }
    }

    /// The same for all of `doc`.
    pub(crate) fn put_into(&self, doc: &mut Document) {
        for h in (doc.objects.iter_mut()).filter_map(|o| o.handwriting.as_mut()) {
            if let Cow::Owned(now) = self.of(h) {
                *h = now;
            }
        }
    }
}

/// `doc` for a debug report: numbers in place of what the person calls the
/// hands, and of the names their models give the lines, which come from a
/// file name. The built-in model is called `built_in` and stays.
pub(crate) fn unnamed(doc: &Document, built_in: &str) -> Document {
    fn number(seen: &mut Vec<String>, what: &str) -> usize {
        let at = seen.iter().position(|s| s == what);
        1 + at.unwrap_or_else(|| {
            seen.push(what.into());
            seen.len() - 1
        })
    }
    let mut doc = doc.clone();
    let (mut hands, mut models) = (Vec::new(), Vec::new());
    for h in doc
        .objects
        .iter_mut()
        .filter_map(|o| o.handwriting.as_mut())
    {
        if let Some(hand) = h.hand.as_mut().filter(|h| h.id != BUILT_IN_ID) {
            hand.name = format!("own hand {}", number(&mut hands, &hand.id));
        }
        let own = |m: &String| !m.is_empty() && m != built_in;
        for line in h.lines.iter_mut().filter(|l| own(&l.model)) {
            line.model = format!("own model {}", number(&mut models, &line.model));
        }
    }
    doc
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
        model: text("model").and_then(HandId::parse),
    }
}

/// [`visible`], and never empty.
pub(super) fn clean_name(name: &str) -> String {
    match visible(name) {
        name if name.is_empty() => NO_NAME.into(),
        name => name,
    }
}

/// `name` on one line, without signs nobody can see and not too long.
fn visible(name: &str) -> String {
    let unseen = |c: char| {
        matches!(c, '\u{ad}' | '\u{200b}'..='\u{200f}' | '\u{202a}'..='\u{202e}'
            | '\u{2060}'..='\u{206f}' | '\u{feff}')
    };
    let seen: String = (name.chars().filter(|c| !unseen(*c)))
        .map(|c| if c.is_control() { ' ' } else { c })
        .collect();
    let words: Vec<&str> = seen.split_whitespace().collect();
    let name: String = words.join(" ").chars().take(MAX_NAME_CHARS).collect();
    name.trim_end().into()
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
