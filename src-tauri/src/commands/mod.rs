//! Thin Tauri entry points.
//!
//! Each command validates its arguments, takes the app's state, and calls into
//! the module that owns the work. Nothing here holds business logic, so the
//! same functions stay testable without a window.

pub mod activity;
pub mod chat;
pub mod files;
pub mod gpu;
pub mod mcp;
pub mod models;
pub mod personal;
pub mod planner;
pub mod projects;
pub mod providers;
pub mod research;
pub mod runtime;
