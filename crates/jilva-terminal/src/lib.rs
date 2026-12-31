//! Terminal backends and driver (`docs/README.md#terminal`).
//!
//! [`Backend`] is implemented by `CrosstermBackend` (the default
//! `crossterm` feature) and [`TestDoubleBackend`] for headless tests.
//!
//! Shared vocabulary ([`InputEvent`], [`OutputCommand`],
//! [`TerminalCapabilities`], …) is core-owned and
//! re-exported through [`backend`]; this crate adds detection plus the two
//! backends, and the run [`driver`] ([`run_with`], plus `run` with the
//! `crossterm` feature) that pumps a
//! core-defined [`Driven`](jilva_core::Driven) runtime.
//!
//! The only crate in the workspace allowed to touch terminal I/O or depend
//! on a terminal library. It depends on `jilva-core` for shared types and
//! the `Driven` seam only, and never sees app state, components, or style
//! tokens.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod backend;
pub mod capabilities;
#[cfg(feature = "crossterm")]
pub mod crossterm_backend;
pub mod driver;
pub mod test_double;

pub use backend::{
    Ansi16Color, AttrSupport, Backend, BackgroundHint, ColorProfile, ColorTier, InputEvent,
    InputProfile, KeyCode, KeyEncoding, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEvent, MouseKind, OutputCommand, Rect, ResolvedAttributes, ResolvedColor, ScreenProfile,
    SpecialKey, TerminalCapabilities,
};
pub use capabilities::{
    CapabilitySource, DetectionReport, EnvSnapshot, detect, detect_from_env,
    detect_report_from_env, detect_with_overrides, refresh,
};
#[cfg(feature = "crossterm")]
pub use crossterm_backend::{BackendOptions, CrosstermBackend, decode_event};
#[cfg(feature = "crossterm")]
pub use driver::{run, run_inline};
pub use driver::{run_inline_with, run_plain_with, run_with, write_plain};
pub use test_double::TestDoubleBackend;
