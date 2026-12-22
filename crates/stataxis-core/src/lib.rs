//! Core building blocks shared by every StatAxis crate.

pub mod compute;
pub mod error;
pub mod events;
pub mod expr;
pub mod format;
pub mod i18n;
pub mod lttb;
pub mod memory;
pub mod project;
pub mod recipe;
pub mod result;
pub mod rng;
pub mod table;

pub use compute::RunContext;
pub use error::{Result, StatError};
pub use events::{AppEvent, EventBus};
pub use i18n::Lang;
pub use memory::MemoryBudget;
pub use project::ProjectManifest;
pub use recipe::{DataSource, TransformStep};
pub use result::*;
pub use rng::{seeded_rng, StatRng, DEFAULT_SEED};
pub use table::{Column, ColumnData, Factor, Table};

/// Points above which a series must be reduced before leaving the engine.
pub const DOWNSAMPLE_TRIGGER: usize = 5_000;
/// Number of points kept once a series is reduced.
pub const DOWNSAMPLE_TARGET: usize = 2_000;
