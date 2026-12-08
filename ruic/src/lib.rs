//! RUIC library crate.
//!
//! The binary in `main.rs` is a thin CLI over these modules. Keeping everything
//! in a library also lets the TypeScript Control Deck integration tests and the
//! Phase 0 evaluation harness call the pipeline directly.

pub mod bridge;
pub mod cli;
pub mod commons;
pub mod config;
pub mod context;
pub mod contracts;
pub mod doctor;
pub mod eval;
pub mod eventlog;
pub mod gui;
pub mod memory;
pub mod messaging;
pub mod model;
pub mod okf;
pub mod packs;
pub mod pager;
pub mod pipeline;
pub mod questionary;
pub mod react;
pub mod report;
pub mod scaffold;
pub mod security;
pub mod tools;
pub mod verify;
