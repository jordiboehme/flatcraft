//! What the person typed for a handwriting and did not write yet: one
//! draft for each, kept until it is written, typed back, thrown away or
//! its project closes. It lives in the window only.

use std::sync::Arc;

use flatcraft_core::document::{Document, Object, ObjectId};
use flatcraft_core::geometry::CutPath;
use flatcraft_engine::Session;
use flatcraft_engine::handwriting::was_stopped;

use super::draft::{Draft, Of};

/// The drafts of all open documents.
#[derive(Debug, Default)]
pub struct Drafts(Vec<Kept>);

#[derive(Debug)]
struct Kept {
    draft: Draft,
    /// The object it was typed for first, then its linked copies and
    /// projections, which share the words.
    members: Vec<Member>,
    /// The revision of the document the members are from.
    doc_rev: Option<u64>,
    /// The revision the reason of a failure is from.
    failed_rev: Option<u64>,
}

/// An object, also one that is gone and may come back with an undo.
#[derive(Debug)]
struct Member {
    id: u64,
    here: bool,
    /// The strokes it had. After an undo a new object can get the id of
    /// one that is gone; an object that came back has strokes from here.
    seen: Vec<Arc<Vec<CutPath>>>,
}

impl Member {
    fn new(id: u64) -> Self {
        Self {
            id,
            here: true,
            seen: Vec::new(),
        }
    }

    fn knows(&self, strokes: &Arc<Vec<CutPath>>) -> bool {
        self.seen.iter().any(|g| Arc::ptr_eq(g, strokes))
    }

    fn see(&mut self, strokes: &Arc<Vec<CutPath>>) {
        self.here = true;
        if !self.knows(strokes) {
            self.seen.push(Arc::clone(strokes));
        }
    }
}

impl Kept {
    fn new(draft: Draft) -> Self {
        let members = match draft.of {
            Of::New { .. } => Vec::new(),
            Of::Object(id) => vec![Member::new(id)],
        };
        Self {
            draft,
            members,
            doc_rev: None,
            failed_rev: None,
        }
    }

    fn is_for(&self, of: Of) -> bool {
        match of {
            // A document has one new handwriting at most.
            Of::New { .. } => matches!(self.draft.of, Of::New { .. }),
            Of::Object(id) => self.members.iter().any(|m| m.here && m.id == id),
        }
    }

    fn is_for_something(&self) -> bool {
        matches!(self.draft.of, Of::New { .. }) || self.members.iter().any(|m| m.here)
    }

    /// The object that has it now.
    fn shown_of(&self) -> Of {
        let here = self.members.iter().find(|m| m.here);
        here.map_or(self.draft.of, |m| Of::Object(m.id))
    }

    fn fail(&mut self, why: Option<String>) {
        self.draft.failed = why;
        self.failed_rev = None;
    }

    /// Finds its objects in `doc`.
    fn look(&mut self, doc: &Document) {
        for m in &mut self.members {
            let o = doc.get(ObjectId(m.id));
            match o.filter(|o| o.handwriting.is_some() && (m.here || m.knows(&o.geometry))) {
                Some(o) => m.see(&o.geometry),
                None => m.here = false,
            }
        }
        let first = self.members.iter().find(|m| m.here);
        let Some(first) = first.and_then(|m| original(doc, m.id)) else {
            return;
        };
        let (id, group) = (first.id, first.link_group);
        let shares = |o: &Object| {
            let source = original(doc, o.id.0);
            source.is_some_and(|s| s.id == id || (group.is_some() && s.link_group == group))
        };
        let shares_id = |id: u64| doc.get(ObjectId(id)).is_some_and(shares);
        self.members.retain(|m| !m.here || shares_id(m.id));
        let written = doc.objects.iter().filter(|o| o.handwriting.is_some());
        for o in written.filter(|o| shares(o)) {
            match self.members.iter_mut().find(|m| m.id == o.id.0) {
                Some(m) => m.see(&o.geometry),
                None => {
                    let mut m = Member::new(o.id.0);
                    m.see(&o.geometry);
                    self.members.push(m);
                }
            }
        }
    }
}

/// The object `id`, or the one it is a projection of.
fn original(doc: &Document, id: u64) -> Option<&Object> {
    let o = doc.get(ObjectId(id))?;
    o.projection.and_then(|p| doc.get(p.source)).or(Some(o))
}

impl Drafts {
    pub fn iter(&self) -> impl Iterator<Item = &Draft> {
        self.0.iter().map(|k| &k.draft)
    }

    /// The one typed for `of` itself comes before that of a linked copy.
    fn find(&mut self, doc_id: u64, of: Of) -> Option<&mut Kept> {
        let mine = |k: &Kept| k.draft.doc_id == doc_id && k.is_for(of);
        let own = self.0.iter().position(|k| mine(k) && k.draft.of == of);
        let at = own.or_else(|| self.0.iter().position(mine))?;
        self.0.get_mut(at)
    }

    /// The draft for `of`, also when it was typed for a linked copy.
    pub fn get(&self, doc_id: u64, of: Of) -> Option<&Draft> {
        let mine = |k: &&Kept| k.draft.doc_id == doc_id && k.is_for(of);
        let own = self.0.iter().filter(mine).find(|k| k.draft.of == of);
        own.or_else(|| self.0.iter().find(mine)).map(|k| &k.draft)
    }

    /// The new handwriting of the document that is not written yet.
    pub fn new_one(&self, doc_id: u64) -> Option<&Draft> {
        let new = |d: &&Draft| d.doc_id == doc_id && matches!(d.of, Of::New { .. });
        self.iter().find(new)
    }

    /// Sets where the new handwriting of the document starts. Its words and
    /// settings stay.
    pub fn place(&mut self, doc_id: u64, at: [f64; 2]) {
        let of = Of::New { at };
        match self.find(doc_id, of) {
            Some(k) => k.draft.of = of,
            None => self.0.push(Kept::new(Draft::new(doc_id, of))),
        }
    }

    /// Forgets the new handwritings without words, but the one of the
    /// document `keep`.
    pub(super) fn forget_unused(&mut self, keep: Option<u64>) {
        self.0.retain(|k| {
            let d = &k.draft;
            !matches!(d.of, Of::New { .. }) || d.has_words() || Some(d.doc_id) == keep
        });
    }

    /// The handwritings of the document with words that are lost when it
    /// closes. Those of a deleted object are lost already.
    pub fn with_words(&self, doc_id: u64) -> Vec<Of> {
        let there =
            |k: &&Kept| k.draft.doc_id == doc_id && k.draft.has_words() && k.is_for_something();
        self.0.iter().filter(there).map(Kept::shown_of).collect()
    }

    /// The objects of the document with changes that are not written.
    pub fn changed(&self, doc_id: u64) -> Vec<u64> {
        let kept = self.0.iter();
        let mine = kept.filter(|k| k.draft.doc_id == doc_id && k.draft.has_changes());
        let here = mine.flat_map(|k| k.members.iter().filter(|m| m.here));
        here.map(|m| m.id).collect()
    }

    /// Keeps `draft` in place of the one there is. `strokes` are those of
    /// its object as the window shows it: by them the draft finds it again
    /// after a delete and an undo.
    pub fn keep(&mut self, draft: Draft, strokes: Option<&Arc<Vec<CutPath>>>) {
        let (doc_id, of) = (draft.doc_id, draft.of);
        match self.find(draft.doc_id, draft.of) {
            Some(k) => {
                if k.draft.failed != draft.failed {
                    k.failed_rev = None;
                }
                let of = k.draft.of;
                k.draft = Draft { of, ..draft };
            }
            None => self.0.push(Kept::new(draft)),
        }
        if let (Some(k), Some(strokes), Of::Object(id)) = (self.find(doc_id, of), strokes, of) {
            for m in k.members.iter_mut().filter(|m| m.id == id) {
                m.see(strokes);
            }
        }
        self.drop_empty();
    }

    /// Forgets what was typed for `of`.
    pub fn discard(&mut self, doc_id: u64, of: Of) {
        self.0.retain(|k| k.draft.doc_id != doc_id || !k.is_for(of));
    }

    /// Changes the draft for `of`, when there is one.
    pub(in crate::ui) fn change(&mut self, doc_id: u64, of: Of, change: impl FnOnce(&mut Draft)) {
        if let Some(k) = self.find(doc_id, of) {
            change(&mut k.draft);
        }
        self.drop_empty();
    }

    /// The last try to write `of` did not work.
    pub(super) fn fail(&mut self, doc_id: u64, of: Of, why: String) {
        match (self.find(doc_id, of), of) {
            (Some(k), _) => k.fail(Some(why)),
            // Write it again has nothing typed; the reason shows anyway.
            (None, Of::Object(_)) => {
                let mut k = Kept::new(Draft::new(doc_id, of));
                k.fail(Some(why));
                self.0.push(k);
            }
            // Thrown away meanwhile.
            (None, Of::New { .. }) => {}
        }
    }

    /// Written, typed back or taken over by the object: nothing is left. A
    /// new handwriting waits for its first words.
    fn drop_empty(&mut self) {
        self.0.retain(|k| {
            let d = &k.draft;
            matches!(d.of, Of::New { .. }) || d.failed.is_some() || d.has_changes()
        });
    }

    /// Follows the documents of `s`: a closed one takes its drafts along,
    /// and objects go and come back. Gives the closed ones that had words.
    pub(super) fn follow(&mut self, s: &Session) -> Vec<u64> {
        let mut closed = Vec::new();
        self.0.retain_mut(|k| {
            let Ok(i) = s.doc_index(k.draft.doc_id) else {
                if k.draft.has_words() && k.is_for_something() {
                    closed.push(k.draft.doc_id);
                }
                return false;
            };
            let rev = s.docs[i].revision();
            if k.doc_rev != Some(rev) {
                k.look(&s.docs[i].document);
                k.doc_rev = Some(rev);
            }
            // The person stopped it and went on. A reason with nothing typed
            // beside it goes too.
            let old = *k.failed_rev.get_or_insert(rev) != rev;
            let passes =
                k.draft.failed.as_deref().is_some_and(was_stopped) || !k.draft.has_changes();
            if old && passes {
                k.fail(None);
            }
            true
        });
        self.drop_empty();
        closed
    }
}
