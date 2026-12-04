//! Auto-arrange groups: a group that keeps its members arranged inside a
//! frame on the mat. [`layout`] turns member boxes, obstacles and the
//! group's settings into places; [`pass`] arranges the groups after every
//! change of a document; this module also holds the texts the
//! commands and the window share.

pub mod layout;
pub mod pass;

pub use layout::{Arranged, Member, Place, arrange};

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

/// Why objects that do not fit their Auto-arrange group are not cut or
/// exported, when they are all a selection holds.
pub const OVERFLOW_ONLY: &str = "These objects don't fit their Auto-arrange group. Make the frame bigger, or take them out of the group.";

/// What the inspector and the group's hover card say when `n` objects do
/// not fit in the frame.
pub fn overflow_note(n: usize) -> String {
    if n == 1 {
        "1 object doesn't fit. Make the frame bigger.".into()
    } else {
        format!("{n} objects don't fit. Make the frame bigger.")
    }
}

#[cfg(test)]
mod tests {
    #[test]
    fn the_overflow_note_counts() {
        assert_eq!(
            super::overflow_note(1),
            "1 object doesn't fit. Make the frame bigger."
        );
        assert_eq!(
            super::overflow_note(3),
            "3 objects don't fit. Make the frame bigger."
        );
    }
}
