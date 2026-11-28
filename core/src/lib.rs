//! SnipDesk core: snippet library, keystroke matcher, template engine, storage, sync and backups.

pub mod backup;
pub mod calc;
pub mod crypto;
pub mod datefmt;
pub mod engine;
pub mod formats;
pub mod matcher;
pub mod model;
pub mod stats;
pub mod store;
pub mod sync;
pub mod template;

pub use engine::{Engine, Env};
