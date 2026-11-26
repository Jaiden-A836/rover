//! Rover's own page renderer.
//!
//! The browser engine is a data source. A script reads the document's boxes,
//! text runs, images, and clickable elements into a [`scene::Scene`]. Rover
//! lays that scene out as pixels itself ([`paint`]) and draws it into the
//! terminal. The browser never shows a window. In graphics terminals the
//! pixels can instead be the browser's own picture of the same band of the
//! page ([`paint::compose_capture`]); the scene still drives links, hover and
//! video, and half blocks and browsers that cannot take pictures use the
//! painter.

pub mod fonts;
pub mod paint;
pub mod scene;
pub mod script;
