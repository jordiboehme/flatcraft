//! Auto-arrange groups: a group that keeps its members arranged inside a
//! frame on the mat. [`layout`] turns member boxes, obstacles and the
//! group's settings into places; [`pass`] arranges the groups after every
//! change of a document, [`shapes`] those that pack by shape; this module also holds the texts the
//! commands and the window share.

pub mod copies;
pub mod layout;
pub mod pass;
pub mod shapes;

pub use layout::{Arranged, Member, Place, arrange};

use flatcraft_core::auto_arrange::AutoArrange;
use flatcraft_core::document::{Document, ObjectId};
use flatcraft_core::nodes::Tree;

/// The kind of an auto group, as people and agents see it: an
/// Auto-arrange group, or an Auto-copy group (under the hood an
/// Auto-arrange value that carries copies). Every text about one group
/// names its kind ([`texts`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Kind {
    Arrange,
    Copy,
}

impl Kind {
    /// The kind of the group whose value is `a`.
    pub fn of(a: &AutoArrange) -> Kind {
        if a.copies.is_some() {
            Kind::Copy
        } else {
            Kind::Arrange
        }
    }

    /// The kind of the group `g` of `tree`; `None` when `g` is no auto
    /// group.
    pub fn of_group(tree: &Tree, g: ObjectId) -> Option<Kind> {
        tree.group(g)?.auto_arrange.as_ref().map(Kind::of)
    }

    /// The kind of the auto group a refusal about `unit` is about: `unit`
    /// itself when it is one, else the first auto group inside it.
    pub fn held_by(tree: &Tree, unit: ObjectId) -> Option<Kind> {
        Kind::of_group(tree, unit).or_else(|| {
            tree.groups()
                .iter()
                .filter_map(|g| g.auto_arrange.as_ref().map(|a| (g.id, a)))
                .find(|(g, _)| tree.ancestors(*g).contains(&unit))
                .map(|(_, a)| Kind::of(a))
        })
    }
}

/// The texts about one group, by its kind.
#[derive(Debug)]
pub struct Texts {
    /// What the group is called: "Auto-arrange group".
    pub name: &'static str,
    /// Why a member cannot be moved, aligned, distributed or packed on
    /// its own: the group places it.
    pub member_placed: &'static str,
    /// Why the group (or a group that holds it) cannot be turned or
    /// mirrored as a whole.
    pub no_turn: &'static str,
    /// Why a group that holds it, or a selection with it and other
    /// things, cannot be scaled.
    pub holds_scale: &'static str,
    /// Why members that do not fit are not cut or exported, when they are
    /// all a selection holds.
    pub overflow_only: &'static str,
    /// What to do about members that do not fit, when the layout is Grid.
    pub overflow_hint: &'static str,
    /// What to do about members that do not fit, when the layout is Pack
    /// tight.
    pub overflow_hint_packed: &'static str,
    /// What happens to the members that waited under the frame when the
    /// group turns into a normal group; `{n}` is how many.
    pub outside_frame: &'static str,
    /// The `document.check` code of members that do not fit.
    pub code: &'static str,
}

const ARRANGE: Texts = Texts {
    name: "Auto-arrange group",
    member_placed: MEMBER_PLACED,
    no_turn: NO_TURN,
    holds_scale: HOLDS_AUTO_SCALE,
    overflow_only: OVERFLOW_ONLY,
    overflow_hint: crate::report::OVERFLOW_HINT,
    overflow_hint_packed: crate::report::OVERFLOW_HINT_PACKED,
    outside_frame: "{n} objects sat outside the frame. They stay there and are cut now.",
    code: "auto_arrange_overflow",
};

const COPY: Texts = Texts {
    name: "Auto-copy group",
    member_placed: "The Auto-copy group places its copies. Move the whole group, or take a copy other than the original out of it.",
    no_turn: "An Auto-copy group places its copies itself. Turn or mirror one object inside it, and every copy follows.",
    holds_scale: "An Auto-copy group can only be scaled on its own. Select just the group, or one copy inside it.",
    overflow_only: "These copies don't fit their Auto-copy group. Make the frame bigger, or lower the count if you set one.",
    overflow_hint: "Make the frame bigger, lower the spacing, or lower the count if you set one.",
    overflow_hint_packed: "Make the frame bigger, lower the spacing, or lower the count if you set one.",
    outside_frame: "{n} copies sat outside the frame. They stay there and are cut now.",
    code: "auto_copy_overflow",
};

/// The texts about a group of `kind`.
pub fn texts(kind: Kind) -> &'static Texts {
    match kind {
        Kind::Arrange => &ARRANGE,
        Kind::Copy => &COPY,
    }
}

/// Why members of auto groups of both kinds that do not fit are not cut
/// or exported, when they are all a selection holds.
pub const OVERFLOW_ONLY_MIXED: &str =
    "These objects don't fit their group's frame. Make the frames bigger.";

/// Why the members of a selection that do not fit are not cut or
/// exported, when they are all it holds: the text of their groups' kind
/// when all are of one kind (`kinds` holds the kind of each), else
/// [`OVERFLOW_ONLY_MIXED`].
pub fn overflow_only(kinds: impl IntoIterator<Item = Kind>) -> &'static str {
    let mut kinds = kinds.into_iter();
    let Some(first) = kinds.next() else {
        return OVERFLOW_ONLY;
    };
    if kinds.all(|k| k == first) {
        texts(first).overflow_only
    } else {
        OVERFLOW_ONLY_MIXED
    }
}

/// Why an Auto-copy group cannot go into an Auto-arrange group.
pub const NO_NESTING_COPY: &str = "An Auto-copy group cannot go into an Auto-arrange group.";

/// True when `unit` is an Auto-copy group or holds one.
pub fn holds_copy(tree: &Tree, unit: ObjectId) -> bool {
    tree.is_auto_copy(unit)
        || tree
            .groups()
            .iter()
            .any(|g| tree.is_auto_copy(g.id) && tree.ancestors(g.id).contains(&unit))
}

/// The nesting refusal for one or two facts: the target is (in) an
/// Auto-copy group, or the units hold an Auto-copy group.
pub fn nesting_text(target_in_copy: bool, holds_copy: bool) -> &'static str {
    if target_in_copy {
        copies::ONLY_OWN
    } else if holds_copy {
        NO_NESTING_COPY
    } else {
        NO_NESTING
    }
}

/// Why `units` cannot go into the auto group `target` (or a group in
/// one): [`copies::ONLY_OWN`] when `target` is or lies in an Auto-copy
/// group, [`NO_NESTING_COPY`] when a unit is or holds an Auto-copy group,
/// [`NO_NESTING`] otherwise.
pub fn nesting_refusal(tree: &Tree, units: &[ObjectId], target: ObjectId) -> &'static str {
    nesting_text(
        tree.is_auto_copy(target) || tree.auto_copy_of(target).is_some(),
        units.iter().any(|u| holds_copy(tree, *u)),
    )
}

/// Why copies inside an Auto-copy group cannot become an Auto-arrange
/// group.
pub const COPIES_NOT_ARRANGED: &str = "Copies inside an Auto-copy group cannot become an Auto-arrange group. Turn the group into a normal group first.";

/// Why `units` cannot become (or join) a new Auto-arrange group because
/// one of them lies in an auto group or holds one:
/// [`COPIES_NOT_ARRANGED`] when one lies in an Auto-copy group, else the
/// nesting refusal for the auto group the first such unit lies in, or
/// for the units alone when none lies in one.
pub fn arrange_refusal(tree: &Tree, units: &[ObjectId]) -> &'static str {
    if units.iter().any(|u| tree.auto_copy_of(*u).is_some()) {
        return COPIES_NOT_ARRANGED;
    }
    match units.iter().find_map(|u| tree.auto_of(*u)) {
        Some(target) => nesting_refusal(tree, units, target),
        None => nesting_text(false, units.iter().any(|u| holds_copy(tree, *u))),
    }
}

/// Why objects cannot go into an Auto-arrange group, or become one: they
/// hold one or lie in one.
pub const NO_NESTING: &str = "An Auto-arrange group cannot go into another Auto-arrange group.";

/// Why a member of an Auto-arrange group cannot be moved, aligned,
/// distributed or packed on its own: the group places it.
pub const MEMBER_PLACED: &str =
    "The Auto-arrange group places this object. Move the group, or take the object out of it.";

/// Why an Auto-arrange group (or a group that holds one) cannot be turned
/// or mirrored as a whole.
pub const NO_TURN: &str =
    "An Auto-arrange group places its objects itself. Mirror or turn the objects inside it.";

/// Why a group that holds an Auto-arrange group (or a selection with one
/// and other things) cannot be scaled.
pub const HOLDS_AUTO_SCALE: &str = "An Auto-arrange group can only be scaled on its own. Select just the group, or the objects inside it.";

/// Why an Auto-arrange group cannot be made: nothing is selected.
pub const NEEDS_OBJECTS: &str = "Select one or more objects first.";

/// Why "Turn into a normal group" does not apply: the group is no
/// Auto-arrange or Auto-copy group, or the id is an object.
pub const NOT_AUTO: &str = "Select one Auto-arrange or Auto-copy group first.";

/// Turns the Auto-arrange or Auto-copy group `g` into a normal group: its
/// settings go, so it neither arranges nor makes copies any more, and a
/// group left with one member dissolves. Nothing moves: the units the
/// group turned keep their angle (the pass's turn-back leaves the units
/// of a group that is still there alone), and copies stay linked.
/// Returns the units that waited in overflow; they stay where they wait
/// and are cut again.
pub(crate) fn make_plain(doc: &mut Document, g: ObjectId) -> Vec<ObjectId> {
    let waiting = doc
        .group_node_mut(g)
        .and_then(|n| n.auto_arrange.take())
        .map(|a| a.overflow)
        .unwrap_or_default();
    // A normal group needs 2 members; one left alone dissolves.
    doc.normalize_groups();
    waiting
}

/// Why objects that do not fit their Auto-arrange group are not cut or
/// exported, when they are all a selection holds.
pub const OVERFLOW_ONLY: &str = "These objects don't fit their Auto-arrange group. Make the frame bigger, or take them out of the group.";

/// The frames a free spot keeps clear of: the frame of every shown
/// Auto-arrange group (one with an object `shown` says is shown) that
/// keeps clear of other objects (Arrange around others on), grown by its
/// spacing. Something placed outside them makes no group arrange again,
/// so all "free spot" searches agree with Place beside
/// (`placement::beside_boxes`).
pub fn taken_frames(tree: &Tree, shown: impl Fn(ObjectId) -> bool) -> Vec<kurbo::Rect> {
    tree.groups()
        .iter()
        .filter_map(|g| {
            let a = g.auto_arrange.as_ref()?;
            (a.around_others && tree.leaves_of(g.id).into_iter().any(&shown))
                .then(|| a.frame.inflate(a.spacing_mm, a.spacing_mm))
        })
        .collect()
}

/// What the inspector, the group's hover card and `document.check` say
/// when `n` members of a group of `kind` do not fit in the frame: objects
/// for an Auto-arrange group, copies for an Auto-copy group.
pub fn overflow_note(kind: Kind, n: usize) -> String {
    match (kind, n) {
        (Kind::Arrange, 1) => "1 object doesn't fit. Make the frame bigger.".into(),
        (Kind::Arrange, n) => format!("{n} objects don't fit. Make the frame bigger."),
        (Kind::Copy, 1) => {
            "1 copy doesn't fit. Make the frame bigger, or lower the count if you set one.".into()
        }
        (Kind::Copy, n) => {
            format!(
                "{n} copies don't fit. Make the frame bigger, or lower the count if you set one."
            )
        }
    }
}

/// The kind's `outside_frame` text with `n` filled in, in the singular
/// for 1.
pub fn outside_frame_note(kind: Kind, n: usize) -> String {
    match (kind, n) {
        (Kind::Arrange, 1) => {
            "1 object sat outside the frame. It stays there and is cut now.".into()
        }
        (Kind::Copy, 1) => "1 copy sat outside the frame. It stays there and is cut now.".into(),
        _ => texts(kind).outside_frame.replace("{n}", &n.to_string()),
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_overflow_note_counts() {
        use super::Kind::{Arrange, Copy};
        assert_eq!(
            super::overflow_note(Arrange, 1),
            "1 object doesn't fit. Make the frame bigger."
        );
        assert_eq!(
            super::overflow_note(Arrange, 3),
            "3 objects don't fit. Make the frame bigger."
        );
        assert_eq!(
            super::overflow_note(Copy, 1),
            "1 copy doesn't fit. Make the frame bigger, or lower the count if you set one."
        );
        assert_eq!(
            super::overflow_note(Copy, 3),
            "3 copies don't fit. Make the frame bigger, or lower the count if you set one."
        );
    }

    #[test]
    fn the_outside_frame_note_counts() {
        use super::Kind::{Arrange, Copy};
        use super::outside_frame_note as note;
        assert_eq!(
            note(Arrange, 1),
            "1 object sat outside the frame. It stays there and is cut now."
        );
        assert_eq!(
            note(Arrange, 3),
            "3 objects sat outside the frame. They stay there and are cut now."
        );
        assert_eq!(
            note(Copy, 1),
            "1 copy sat outside the frame. It stays there and is cut now."
        );
        assert_eq!(
            note(Copy, 3),
            "3 copies sat outside the frame. They stay there and are cut now."
        );
    }
}
