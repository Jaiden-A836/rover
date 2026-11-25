//! Browser discovery, launch, and the adapter boundary.
//!
//! The interface depends on [`adapter::BrowserAdapter`]. Concrete browsers and
//! their protocols are selected in [`factory`].

pub mod adapter;
pub mod adapters;
pub mod capabilities;
pub mod discovery;
pub mod factory;
pub mod process;
pub mod profile;
pub mod protocols;
pub mod runtime;
pub mod types;
pub mod update;

pub use capabilities::Capabilities;
pub use types::{BrowserFamily, BrowserRecord, BrowserSource, LaunchRequest, PageState};
