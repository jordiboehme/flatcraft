//! Auto-arrange groups: a group that keeps its members arranged inside a
//! frame on the mat. [`layout`] turns member boxes, obstacles and the
//! group's settings into places; this module also holds the texts the
//! commands and the window share.

pub mod layout;

pub use layout::{Arranged, Member, Place, arrange};
