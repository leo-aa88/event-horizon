//! Event Horizon core: audio engine, canonical parameter schema, state and
//! preset format, mutation/morph/undo model and the lock-free transport
//! between plugin threads.
//!
//! This crate has no host SDK, UI or platform dependency. Both plugin
//! adapters and the editor are thin layers over it.

#![forbid(unsafe_code)]

pub mod analysis;
pub mod dsp;
pub mod edit;
pub mod engine;
pub mod modes;
pub mod params;
pub mod presets;
pub mod rt;
pub mod state;

pub use engine::{Engine, FreezeStatus, Meter, PrepareError, PrepareSpec, Tail};
pub use params::{ParamDesc, ParamId, ParamValues, DESCRIPTORS, MODE_COUNT, MODE_NAMES, PARAM_COUNT};

/// Product name shown by hosts.
pub const PRODUCT_NAME: &str = "Event Horizon";
/// Stable CLAP plugin ID. Immutable once released.
pub const CLAP_ID: &str = "com.leo-aa88.event-horizon";
/// Vendor string.
pub const VENDOR: &str = "leo-aa88";
/// Project URL.
pub const URL: &str = "https://github.com/leo-aa88/event-horizon";
/// Plugin version.
pub const VERSION: &str = env!("CARGO_PKG_VERSION");
