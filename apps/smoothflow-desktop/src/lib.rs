//! SmoothFlow Desktop's toolkit-free core (th-032792): everything the window
//! does that isn't drawing. The GPUI binary (`src/main.rs`, `view`,
//! `workspace`) wraps [`app_core::Core`], and the end-to-end test
//! (`tests/e2e.rs`) drives the very same `Core` against a real daemon, so the
//! test exercises the code the GUI runs, not a copy of it.

// It plays clicks from a file and takes the update key from the environment.
#[cfg(all(feature = "drive", not(debug_assertions)))]
compile_error!("the feature `drive` is for development and can't be in a release build");

pub mod app_core;
pub mod board_store;
pub mod diff;
pub mod discovery;
pub mod find;
pub mod frames;
pub mod ghostty;
pub mod http;
pub mod install;
pub mod keys;
pub mod layout;
pub mod links;
pub mod net;
pub mod own_daemon;
pub mod pages;
pub mod paste;
pub mod pearls;
pub mod sheet;
pub mod talking;
pub mod terminal;
pub mod theme;
pub mod updates;
