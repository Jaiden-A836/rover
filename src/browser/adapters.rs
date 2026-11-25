//! Browser adapters.
//!
//! Each adapter is independent. Shared application types stay in the parent
//! module; protocol messages stay under [`crate::browser::protocols`].

pub mod chromium;
pub mod firefox;
pub mod safari;
