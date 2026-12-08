//! Adaptive Planner.
//!
//! [`scheduler`] decides when work fits. It does not read the clock or the
//! database. [`Planner`] loads tasks and hours, calls that engine, and stores
//! the plan. The web UI, JSON API, and CLI are thin callers of `Planner`.

mod cli;
mod error;
mod http;
mod input;
mod models;
mod planner;
mod present;
mod repo;
mod scheduler;
mod time;
mod view;

#[cfg(test)]
mod flow_tests;

pub use cli::run_cli;
pub use error::Error;
pub use http::{router, AppState};
pub use models::default_db_path;
pub use planner::Planner;
