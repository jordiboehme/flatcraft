//! Text set in fonts: the font handle a session has, shaping, and the
//! single-line pen fonts.

pub mod layout;
pub mod library;
pub mod single_line;
#[cfg(feature = "testing")]
pub mod testing;
