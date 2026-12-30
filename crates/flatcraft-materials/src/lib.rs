//! The material database: the data model, the embedded tree and the checks
//! that keep it sound.

pub mod check;
pub mod database;
pub mod facts;
pub mod fit;
pub mod layers;
pub mod mapping;
pub mod model;
pub mod observe;
pub mod own;
pub mod record;
pub mod resolved;
pub mod setting;
pub mod starts;
pub mod suggest;
pub mod tuning;
pub mod validate;

pub use database::Database;
pub use jiff::Timestamp;
pub use layers::Materials;
pub use own::OwnLayer;
pub use resolved::{MaterialProfile, ValueSource};
pub use validate::DataError;

/// The data schema this build reads. A tree with a higher schema is refused.
pub const SCHEMA: u32 = 1;

/// The shipped `materials/` tree, embedded by `build.rs`: relative path and text.
pub(crate) mod shipped {
    include!(concat!(env!("OUT_DIR"), "/shipped.rs"));
}
