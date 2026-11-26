//! Rover library.
//!
//! The terminal interface lives in the binary. This crate exposes the browser
//! boundary, local data, and page representation so they can be tested and
//! extended without the interface.

pub mod app;
pub mod bookmarks;
pub mod browser;
pub mod cache;
pub mod content;
#[cfg(debug_assertions)]
pub mod debug;
pub mod downloads;
pub mod error;
pub mod history;
pub mod import_export;
pub mod input;
pub mod interaction;
pub mod media;
pub mod navigation;
pub mod playback;
pub mod refresh;
pub mod render;
pub mod resource_cache;
pub mod security;
pub mod settings;
pub mod storage;
pub mod suggest;
pub mod tabs;
pub mod terminal;
pub mod ui;

pub use error::RoverError;
