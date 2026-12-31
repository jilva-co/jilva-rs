# Changelog — jilva-rs

All notable changes to this project will be documented in this file.

The format is based on [Keep a Changelog](https://keepachangelog.com/en/1.1.0/).
This project is pre-`1.0`: minor versions may break with migration notes,
patch versions never break. Any breaking change while in `0.x` still requires
a design amendment (see [design decisions](docs/README.md#design-decisions)).

## [Unreleased]

### Changed

- Black-and-white built-in palettes with neutral surfaces, readable contrast,
  and structural focus/selection indicators across all colour tiers.
- Renderer presentation combines diffing and front-buffer synchronization in
  one pass over damaged rows, skipping unchanged spans and their grapheme
  clones. `Buffer::clone_from` reuses existing cell storage.
- 256-colour RGB conversion chooses the nearest stable cube/gray entry, with
  lower-index ties, preserving neutral depth instead of collapsing to black.
- Theme integration: `Context` is now `Clone` instead of `Copy`; `new` and
  `with_focused` are no longer const. Use `.clone()` to retain a context.
- Mono profile resolution suppresses decorative flags even when an explicit
  capability override claims them; supported structural reverse remains.
- Consolidated design, roadmap, research, audits, and experiment notes into
  `docs/README.md`; shortened setup/community docs, corrected implementation
  status, and added a sourced comparison and measurable development plan.
- `App::new` is no longer `const` (the component tree needs a hash map).

- Breaking (unreleased placeholder): the Phase-1 `Event { Tick, Resized,
  Custom(String) }` is replaced by `Event<M>` with `Key`, `Mouse`, `Paste`,
  `Resize`, `TerminalFocus` and `Message(M)`.

### Added

- Milestone 6: the opt-in `recording` feature adds `Recorder`, `Recording`,
  `MessageCodec` and `ReplayError`. Versioned fixtures retain input, time,
  message deliveries, commands and cells. Replay locates the first mismatch.
  The offline agent supports `--record PATH` and `--replay PATH`.

- Milestone 5: the offline [agent chat](examples/agent_chat.rs) streams a
  bounded `Reply` and displays Markdown, code, tool and diff blocks with
  `AgentCard`. `Approval` handles explicit keyboard decisions. The example
  supports cancellation and a deterministic `--headless` script. The
  full-screen layout retains styled cards and adapts to terminal size.
  Use `--inline` for shell scrollback.

- Milestone 4: `run_inline` and `run_inline_with` manage a live footer on the
  normal screen. `Effects::commit` sends completed lines to shell scrollback.
  Redirected stdout uses `run_plain_with` for committed UTF-8 text.
  `write_plain` exports a retained transcript. Try the
  [streaming example](examples/streaming.rs) with `--inline`.

- Milestone 3: `Transcript` retains bounded UTF-8 text and caches visual
  row ranges. It follows the tail or keeps a source anchor across appends,
  eviction and reflow. Only visible rows become spans.
- `Prompt` provides grapheme editing, bounded paste and history, multiline
  input, and a themed caret. `View::text_height` measures text with the same
  wrapping rules used by painting. `Effects::size` supplies the screen size
  during updates. See the [streaming example](examples/streaming.rs).

- Milestone 2: opt-in bounded external messages via `App::enable_ingress`
  and `Sender::try_send`. Queue limits cover count and measured payload bytes.
  Full and disconnected results return the message. Cancellation disconnects
  producers and stops the app. A driver turn checks input, then handles a due
  wakeup and up to 64 external messages with a single paint.
- One-shot deadlines via `App::with_wakeup`, `Effects::wake_at` and
  `Effects::cancel_wakeup`. `Event::Wakeup` delivers injected session time.
  `Driven` has default methods for wait bounds and pending work. Existing
  drivers can opt in by using these methods. See the [runtime guide](docs/README.md#external-messages-and-wakeups).

- `View::wrap` with span-preserving ASCII-space/grapheme wrapping;
  `View::padding_xy` and `Rect::inner_xy` for balanced terminal-cell spacing.
- Offline Jilva Studio is a working framework playground: a component-owned
  counter, adjustable flex split, Unicode wrapping, keyboard focus, and reset.
  State survives example switches, theme changes, and small-window resizing.
  `--snapshots` exports SVG/text frames anchored to actual terminal columns.
- Rendering benchmarks now cover retained presentation, heap-backed emoji,
  and paint + present, reporting medians of five warmed batches. Regressions
  cover raw colour synchronization, disjoint damage and wide/heap graphemes.
- Semantic themes: 14 canonical roles (original `Selected` spelling preserved),
  `Theme::{dark,light}`, partial overrides/extensions, `StyleState` overlays,
  shared `ResolvedTheme` caches, `Context::{style,style_with}`,
  `App::with_theme`, and model/component `Effects::set_theme`.
  `themes` showcase with a headless mode and cross-tier regression tests.
- Components, RFC-0008 slice B (Draft): the `Component` trait (required
  `init`, `update`, `view`; defaulted `cleanup` and `focusable`),
  `View::component`, `View::key` and `Key`. The runtime gives each mounted
  component a framework-owned state slot in a generational table, keyed by
  its path or key; expansion is all-or-nothing on errors. Keys go to the
  focused component, its ancestors, then the model; resizes reach every
  component. Tab / Shift+Tab move focus when nothing consumed them;
  `Context::is_focused`. `counters` example; `tests/components.rs`.
- App runtime slice A (RFC-0008 Draft): the `Model` trait, `Event<M>`
  dispatch taxonomy with `KeyEvent::{is_text, is_special, is_ctrl,
  plain_text}`, `Outcome`/`Change`, `Effects` (quit, FIFO follow-ups, 1024
  cap with `Error::UpdateOverflow`), `Context`, and the sans-IO `App` runtime
  behind the `Driven` trait. `jilva::run` / `run_with` drive it from
  `jilva-terminal`, restoring the terminal on return, error and panic unwind.
  Defaults: key releases dropped, Ctrl+C quits when ignored. `counter`
  example; `tests/app_runtime.rs`; `TestDoubleBackend::fail_poll_when_exhausted`
  so a script without a quit fails instead of spinning.

- Colour blending and motion (RFC-0007 Draft): `ResolvedColor::{to_rgb, blend}`,
  `Buffer::map_attrs`, `View::{gradient, gradient_text, tint}` with `Backdrop`,
  and `Easing`, `Lerp`, `Transition` (injected time, retargeting, reduced
  motion); `motion_demo` example. ADR-0004 records the beauty-first product
  direction, amended by the owner on 2026-10-17: AI-agent and streaming CLIs
  first, reproducibility as the second headline, an offline agent-chat demo
  instead of the dashboard.
- RFC-0008 Draft: design for the runtime and first component slice, now
  implemented above; design acceptance remains pending (see
  [design decisions](docs/README.md#design-decisions)).
- `View` (RFC-0006 Draft): an owned, geometry-free frame description with text
  and spans, row/column, overlay, padding and borders; `View::paint` and
  `Renderer::render` (describe → paint → diff); `view_demo` example.
- Phase 4 first slice (RFC-0005 Draft): `Layout` flex row/column solver with
  `Constraint`, `Direction`, `Align`, gap, a deterministic remainder rule and a
  never-panic overflow policy; `Rect::{right, bottom, intersection, inner}`.
- Phase 3 rendering engine (`jilva-core::renderer`, RFC-0004 Draft): a
  grapheme-cluster `Cell`, a bounds-disciplined `Buffer` that keeps
  double-width glyphs whole, damage tracking (`Damage`), a pure `diff` /
  `redraw` producing `OutputCommand` streams (coalescing, attribute tracking,
  cursor minimisation, capability-effective equality), and a double-buffered
  `Renderer`. Width and segmentation use `unicode-width` (no `cjk`) and
  `unicode-segmentation`. Facade re-exports, `render_demo` example, golden and
  round-trip property tests, and a std-only diff benchmark.

- Phase 2 synchronous terminal engine: optional Crossterm backend, tracked
  session cleanup, typed input/output, capability snapshots, and deterministic
  headless failure injection. The public facade exposes the backend contract.
- Real terminal and headless examples, multi-platform headless CI, terminal
  implementation/testing guides, and independent audit records.
- Maintainer-authorized RFC acceptance revalidation dated 2026-10-17, preserving
  earlier Discussion history and deferred implementation decisions.
- Foundation documentation: system boundaries, crate structure, and dependency
  rules, API principles, facade contract, roadmap, and contributor setup
  (now consolidated in [the project guide](docs/README.md)).
- Project README with status, quick start, product direction, and repository map.
- Workspace contribution rules and everyday `cargo` commands (`CONTRIBUTING.md`).

### Changed

- **Breaking (pre-release):** `Cell` is no longer `{ symbol: char }`.
  `Cell::new(char)` is replaced by `Cell::try_new(&str, attrs)` /
  `Cell::from_char(char, attrs)`; the symbol is read with `Cell::symbol()`.
  `jilva-core` gains two third-party dependencies (`unicode-width`,
  `unicode-segmentation`; no transitive dependencies).
