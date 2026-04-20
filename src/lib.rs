//! Library surface for [`amp-animator`].
//!
//! The binary entrypoint in `main.rs` is kept thin: it parses CLI flags and
//! delegates to the modules exposed here. All modules except `ui` are pure
//! and property-tested; `ui` is the only place that owns the terminal.

pub mod fetch;
pub mod orb;
pub mod palette;
pub mod ui;
