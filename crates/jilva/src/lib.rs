//! Public facade for `jilva-rs`: the only crate users depend on directly.
//!
//! Includes synchronous terminal sessions, typed input/output, capability
//! snapshots, and a headless backend. A grapheme-aware [`Buffer`], pure
//! [`diff`] / [`Renderer`], and flex [`Layout`] provide rendering.
//! [`Model`] and the sans-IO [`App`] runtime are driven by [`run_with`]
//! (or `run` with the default `crossterm` feature). [`Component`]s placed
//! with [`View::component`] get framework-owned state and Tab focus.
//! Semantic [`Theme`]s provide dark/light palettes and [`StyleState`] overlays.
//! Bounded external messages and scheduled wakeups are opt-in. [Transcript]
//! and [Prompt] provide scrolling and multiline editing. See `docs/README.md`
//! for the implementation and design status.
//!
//! # A whole app
//!
//! ```rust,no_run
//! use jilva::{Align, App, Context, Effects, Event, Model, Outcome, SemanticToken, View};
//!
//! struct Counter {
//!     count: i64,
//! }
//!
//! impl Model for Counter {
//!     type Message = ();
//!
//!     fn update(&mut self, event: Event, effects: &mut Effects) -> jilva::Result<Outcome> {
//!         match event.key_text() {
//!             Some("+") => self.count += 1,
//!             Some("-") => self.count -= 1,
//!             Some("q") => effects.quit(),
//!             _ => return Ok(Outcome::Ignored),
//!         }
//!         Ok(Outcome::repaint())
//!     }
//!
//!     fn view(&self, cx: &Context) -> jilva::Result<View> {
//!         Ok(View::styled_text(&format!("count: {}", self.count), cx.style(SemanticToken::Accent))
//!             .text_align(Align::Center))
//!     }
//! }
//!
//! # #[cfg(feature = "crossterm")]
//! fn main() -> jilva::Result<()> {
//!     let app = jilva::run(App::new(Counter { count: 0 }))?;
//!     println!("final count: {}", app.model().count);
//!     Ok(())
//! }
//! # #[cfg(not(feature = "crossterm"))]
//! # fn main() {}
//! ```
//!
//! The default `crossterm` feature provides the real terminal backend.
//! Disable default features for a terminal-library-free headless build.
//!
//! # Example
//!
//! ```rust
//! assert_eq!(jilva::version(), "0.0.0");
//! ```

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub use jilva_core::agent::{AgentCard, Approval, Decision, Reply};
pub use jilva_core::component::{Component, ComponentId, Key};
pub use jilva_core::error::{Error, Result};
pub use jilva_core::events::{
    Change, Event, InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, Outcome,
};
pub use jilva_core::events::{MouseButton, MouseEvent, MouseKind, SpecialKey};
pub use jilva_core::layout::{Align, Constraint, Direction, Layout, Rect};
pub use jilva_core::lifecycle::{
    App, Context, Driven, Effects, LifecycleState, Model, Sender, TrySendError,
};
pub use jilva_core::motion::{Easing, Lerp, Transition};
pub use jilva_core::output::{Ansi16Color, OutputCommand, ResolvedAttributes, ResolvedColor};
pub use jilva_core::prompt::{Prompt, PromptAction, PromptLimits};
#[cfg(feature = "recording")]
pub use jilva_core::recording::{
    MessageCodec, Recorder, Recording, RecordingLimits, Redaction, ReplayError,
};
pub use jilva_core::renderer::{
    Buffer, Cell, Damage, DiffOptions, Renderer, cluster_width, diff, graphemes, redraw,
    text_width, truncate_to_width,
};
pub use jilva_core::style::{ResolvedStyle, ResolvedTheme, SemanticToken, StyleState, Theme};
pub use jilva_core::transcript::{Transcript, TranscriptLimits};
pub use jilva_core::view::{Backdrop, BorderStyle, Span, View};
pub use jilva_core::{
    AttrSupport, BackgroundHint, ColorProfile, ColorTier, InputProfile, KeyEncoding, ScreenProfile,
    TerminalCapabilities,
};
pub use jilva_terminal::backend::Backend;
pub use jilva_terminal::capabilities::{
    CapabilitySource, DetectionReport, EnvSnapshot, detect, detect_from_env,
    detect_report_from_env, detect_with_overrides, refresh,
};
#[cfg(feature = "crossterm")]
pub use jilva_terminal::crossterm_backend::{BackendOptions, CrosstermBackend};
#[cfg(feature = "crossterm")]
pub use jilva_terminal::driver::{run, run_inline};
pub use jilva_terminal::driver::{run_inline_with, run_plain_with, run_with, write_plain};
pub use jilva_terminal::test_double::{FailOp, TestDoubleBackend};

/// Returns the facade version users see.
///
/// Still `0.0.0`: unreleased. Tracks the workspace package metadata so the
/// public version has one source of truth.
///
/// # Example
///
/// ```rust
/// assert_eq!(jilva::version(), "0.0.0");
/// ```
#[must_use]
pub const fn version() -> &'static str {
    env!("CARGO_PKG_VERSION")
}
