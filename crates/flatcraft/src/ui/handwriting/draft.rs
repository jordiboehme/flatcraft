//! What a person changed in the Handwriting section and did not write yet.
//! It is window state: the document changes only when Apply wrote it.

use flatcraft_core::handwriting::{HandRef, Handwriting};
use flatcraft_core::text::Align;
use flatcraft_engine::handwriting::hands::{self, Hands, Whose};
use flatcraft_engine::handwriting::{Ask, HandwritingDefaults, Target, size_of};

use crate::ui::prepare::{ObjView, Snapshot};
use flatcraft_core::document::ObjectId;

/// The most characters the Words field holds and shows. All that can be
/// written fits; a line of a file may be longer, and laying out all of it
/// would hold up the window.
pub const MAX_SHOWN: usize = 20_000;

/// What a draft is for.
#[derive(Debug, Clone, Copy, PartialEq)]
pub enum Of {
    /// A new handwriting that starts at this point of the mat, mm.
    New { at: [f64; 2] },
    /// This object, and its linked copies.
    Object(u64),
}

/// The fields a person changed. A field that is `None` was not touched and
/// follows the object, also when an agent or an undo changes that; for a
/// new handwriting it is the setting used last.
#[derive(Debug, Clone, PartialEq)]
pub struct Draft {
    pub doc_id: u64,
    pub of: Of,
    pub words: Option<String>,
    pub size_mm: Option<f64>,
    pub line_spacing: Option<f64>,
    pub align: Option<Align>,
    pub neatness: Option<f64>,
    /// The hand that is picked in place of the one it has; for a new
    /// handwriting every pick, also of the one used last.
    pub hand: Option<HandRef>,
    /// Why the last try to write it did not work.
    pub failed: Option<String>,
}

impl Draft {
    /// Nothing changed yet.
    pub fn new(doc_id: u64, of: Of) -> Self {
        Self {
            doc_id,
            of,
            words: None,
            size_mm: None,
            line_spacing: None,
            align: None,
            neatness: None,
            hand: None,
            failed: None,
        }
    }

    /// Whether there are words that would be lost.
    pub fn has_words(&self) -> bool {
        let words = self.words.as_deref();
        words.is_some_and(|w| !w.trim().is_empty())
    }

    /// Whether the person changed a field.
    pub fn has_changes(&self) -> bool {
        self.words.is_some()
            || self.size_mm.is_some()
            || self.line_spacing.is_some()
            || self.align.is_some()
            || self.neatness.is_some()
            || self.hand.is_some()
    }

    /// Forgets the fields that are the same in `sent`, which was written.
    pub(super) fn written(&mut self, sent: &Draft) {
        self.words = self.words.take().filter(|w| Some(w) != sent.words.as_ref());
        self.size_mm = self.size_mm.filter(|v| Some(*v) != sent.size_mm);
        self.line_spacing = self.line_spacing.filter(|v| Some(*v) != sent.line_spacing);
        self.align = self.align.filter(|v| Some(*v) != sent.align);
        self.neatness = self.neatness.filter(|v| Some(*v) != sent.neatness);
        let same = |h: &HandRef| sent.hand.as_ref().is_some_and(|s| s.id == h.id);
        self.hand = self.hand.take().filter(|h| !same(h));
        self.failed = None;
    }

    /// What Apply asks for: only what differs from `o`, the object it is
    /// for. `None` when nothing does. A new handwriting is always asked for,
    /// with the hand it shows: another one may be the last by the time it is
    /// written.
    pub fn ask(&self, o: Option<&ObjView>, hands: &Hands) -> Option<Ask> {
        let lines = |words: &str| lines_of(words).map(str::to_owned).collect();
        match self.of {
            Of::New { at } => Some(Ask {
                lines: Some(lines(self.words.as_deref().unwrap_or(""))),
                size_mm: self.size_mm,
                line_spacing: self.line_spacing,
                align: self.align,
                neatness: self.neatness,
                hand: Some(match &self.hand {
                    Some(hand) => hand.clone(),
                    None => hands.last().hand.clone(),
                }),
                ..Ask::new(Target::New { at })
            }),
            Of::Object(id) => {
                let o = o?;
                let h = o.handwriting.as_ref()?;
                let size = size_of(h, &o.transform);
                let none = Ask::new(Target::Change(ObjectId(id)));
                let words = self.words.as_deref().filter(|w| !says(h, w));
                let ask = Ask {
                    lines: words.map(lines),
                    size_mm: self.size_mm.filter(|v| *v != size),
                    line_spacing: self.line_spacing.filter(|v| *v != h.line_spacing),
                    align: self.align.filter(|v| *v != h.align),
                    neatness: self.neatness.filter(|v| *v != h.neatness),
                    hand: self.hand.clone(),
                    ..none.clone()
                };
                (ask != none).then_some(ask)
            }
        }
    }

    /// Forgets the changes that `o` has by now.
    pub(super) fn settle(&mut self, o: &ObjView, hands: &Hands) {
        let Some(h) = &o.handwriting else { return };
        self.words = self.words.take().filter(|w| !says(h, w));
        let size = size_of(h, &o.transform);
        self.size_mm = self.size_mm.filter(|v| *v != size);
        self.line_spacing = self.line_spacing.filter(|v| *v != h.line_spacing);
        self.align = self.align.filter(|v| *v != h.align);
        self.neatness = self.neatness.filter(|v| *v != h.neatness);
        let its_own = |x: &HandRef| matches!(hands::of(h, hands), Whose::Here(y) if y.id == x.id);
        self.hand = self.hand.take().filter(|x| !its_own(x));
    }

    /// The hand of `o` with this draft, or of a new handwriting: the one
    /// that is picked, else the one it has.
    pub fn whose(&self, o: Option<&ObjView>, hands: &Hands) -> Whose {
        match (&self.hand, o.and_then(|o| o.handwriting.as_ref())) {
            // It may be removed since it was picked, or have a new name.
            (Some(hand), _) => match hands.find(&hand.id) {
                Some(now) => Whose::Here(now.hand.clone()),
                None => Whose::NotHere(hand.name.clone()),
            },
            (None, Some(h)) => hands::of(h, hands),
            (None, None) => Whose::Here(hands.last().hand.clone()),
        }
    }
}

/// The lines of the words in the field.
fn lines_of(words: &str) -> impl Iterator<Item = &str> {
    // A paste from Windows ends its lines with two characters.
    words.split('\n').map(|l| l.strip_suffix('\r').unwrap_or(l))
}

/// Whether `words` are the lines of `h`.
fn says(h: &Handwriting, words: &str) -> bool {
    h.lines.iter().map(|l| l.words.as_str()).eq(lines_of(words))
}

/// What the fields of the section show.
#[derive(Debug, Clone, PartialEq)]
pub struct Fields {
    pub words: String,
    /// The object has more words than [`MAX_SHOWN`], these are the first.
    pub cut_short: bool,
    pub size_mm: f64,
    pub line_spacing: f64,
    pub align: Align,
    pub neatness: f64,
}

impl Fields {
    /// Those of the object `o`; of a new handwriting without one.
    pub fn of(o: Option<&ObjView>, defaults: HandwritingDefaults) -> Self {
        let Some((o, h)) = o.and_then(|o| Some((o, o.handwriting.as_ref()?))) else {
            return Self {
                words: String::new(),
                cut_short: false,
                size_mm: defaults.size_mm,
                line_spacing: defaults.line_spacing,
                align: defaults.align,
                neatness: defaults.neatness,
            };
        };
        let (words, cut_short) = shown_words(h);
        Self {
            words,
            cut_short,
            size_mm: size_of(h, &o.transform),
            line_spacing: h.line_spacing,
            align: h.align,
            neatness: h.neatness,
        }
    }

    /// These with the changes of `d` in their place.
    pub fn with(mut self, d: &Draft) -> Self {
        if let Some(words) = &d.words {
            self.words.clone_from(words);
            self.cut_short = false;
        }
        self.size_mm = d.size_mm.unwrap_or(self.size_mm);
        self.line_spacing = d.line_spacing.unwrap_or(self.line_spacing);
        self.align = d.align.unwrap_or(self.align);
        self.neatness = d.neatness.unwrap_or(self.neatness);
        self
    }
}

/// The words of `h`, at most [`MAX_SHOWN`] characters of them, and whether
/// that cut them short.
fn shown_words(h: &Handwriting) -> (String, bool) {
    let mut out = String::new();
    let mut room = MAX_SHOWN;
    for (i, line) in h.lines.iter().enumerate() {
        if i > 0 {
            if room == 0 {
                return (out, true);
            }
            out.push('\n');
            room -= 1;
        }
        match line.words.char_indices().nth(room) {
            Some((end, _)) => {
                out.push_str(&line.words[..end]);
                return (out, true);
            }
            None => {
                out.push_str(&line.words);
                room -= line.words.chars().count();
            }
        }
    }
    (out, false)
}

/// The one handwriting that is selected alone: the section is for it.
pub fn picked(snap: &Snapshot) -> Option<&ObjView> {
    if snap.selection.len() != 1 || snap.inside.is_some() {
        return None;
    }
    let mut selected = snap.selected();
    selected.next().filter(|o| o.handwriting.is_some())
}

/// The handwritings that are selected together, and nothing else: the
/// section gives them one hand. Empty for one alone.
pub fn several(snap: &Snapshot) -> Vec<&ObjView> {
    if snap.selection.len() < 2 || snap.inside.is_some() {
        return Vec::new();
    }
    let all: Vec<&ObjView> = snap.selected().collect();
    let only = all.len() == snap.selection.len() && all.iter().all(|o| o.handwriting.is_some());
    if only { all } else { Vec::new() }
}
