//! Rover's own page renderer.
//!
//! The browser engine is a data source. A script reads the document's boxes,
//! text runs, images, and clickable elements into a [`scene::Scene`]. Rover
//! lays that scene out as pixels itself ([`paint`]) and draws it into the
//! terminal. The browser never shows a window and never supplies screenshots.

pub mod fonts;
pub mod paint;
pub mod scene;
pub mod script;
