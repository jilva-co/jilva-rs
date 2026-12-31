//! Framework foundations for `jilva-rs`.
//!
//! Typed events, capabilities, output instructions, a grapheme-aware [`Buffer`],
//! pure [`diff`], flex [`Layout`], and owned [`View`] descriptions.
//! [`Model`] and the sans-IO [`App`] runtime run through [`Driven`];
//! [`Component`]s have framework-owned slots, identity, and focus.
//! Semantic [`Theme`] palettes resolve roles and states across terminal tiers.
//! [Transcript] and [Prompt] provide bounded streaming text and multiline editing.
//!
//! Platform-agnostic: this crate performs no terminal I/O and names no
//! backend. See `docs/README.md#architecture` for the boundary contract.

#![forbid(unsafe_code)]
#![deny(missing_docs)]

pub mod agent;
pub mod capabilities;
pub mod component;
pub mod error;
pub mod events;
pub mod layout;
pub mod lifecycle;
pub mod motion;
pub mod output;
pub mod prompt;
#[cfg(feature = "recording")]
pub mod recording;
pub mod renderer;
pub mod style;
mod text;
pub mod transcript;
pub mod view;

pub use agent::{AgentCard, Approval, Decision, Reply};
pub use capabilities::{
    AttrSupport, BackgroundHint, ColorProfile, ColorTier, InputProfile, KeyEncoding, ScreenProfile,
    TerminalCapabilities, background_from_colorfgbg, color_tier_from_env, no_color_active,
};
pub use component::{Component, ComponentId, Key};
pub use error::{Error, Result};
pub use events::{
    Change, Event, InputEvent, KeyCode, KeyEvent, KeyEventKind, KeyModifiers, MouseButton,
    MouseEvent, MouseKind, Outcome, SpecialKey,
};
pub use layout::{Align, Constraint, Direction, Layout, Rect};
pub use lifecycle::{App, Context, Driven, Effects, LifecycleState, Model, Sender, TrySendError};
pub use motion::{Easing, Lerp, Transition};
pub use output::{Ansi16Color, OutputCommand, ResolvedAttributes, ResolvedColor};
pub use prompt::{Prompt, PromptAction, PromptLimits};
pub use renderer::{Buffer, Cell, Damage, DiffOptions, Renderer, diff, redraw};
pub use style::{ResolvedStyle, ResolvedTheme, SemanticToken, StyleState, Theme};
pub use transcript::{Transcript, TranscriptLimits};
pub use view::{Backdrop, BorderStyle, Span, View};
