# Jilva project guide

Updated **2026-12-31** for opt-in session recording and replay. This is the single maintained
design and planning document. [Quick start](../README.md#try-it) ·
[Architecture](#architecture) · [Comparison](#framework-comparison) ·
[Plan](#development-plan) · [Decisions](#design-decisions).

## Current implementation

| Area | Working now | Missing |
| --- | --- | --- |
| [Terminal](../crates/jilva-terminal/src/backend.rs) | Optional Crossterm, typed input/output, cleanup, capability snapshots, fault-injecting test backend, inline footer, shell scrollback and plain text | Physical emulator verification |
| [Renderer](../crates/jilva-core/src/renderer.rs) | Grapheme cells, wide-glyph repair, clipping, diff, explicit damage regions, colour degradation | Runtime-generated damage; `Renderer::render` still paints and compares the whole viewport |
| [Layout and views](../crates/jilva-core/src/view.rs) | Flex rows/columns, constraints, spans, opt-in grapheme-safe wrapping, overlays, axis padding, borders, gradients | General container measurement, language-specific line breaking, grid |
| [Runtime](../crates/jilva-core/src/lifecycle/app.rs) | `Model`, `App`, FIFO follow-ups, ignored-event fast path, injected time, bounded ingress, one-shot wakeups, cancellation and opt-in recording and replay | Application-specific codecs and replay factories |
| [Streaming text](../crates/jilva-core/src/transcript.rs) | Text height measurement, bounded transcript, cached reflow, anchored scrolling, [multiline prompt](../crates/jilva-core/src/prompt.rs), bounded replies, agent cards and keyboard approval | Additional Markdown formats |
| [Components](../crates/jilva-core/src/component.rs) | Framework-owned slots, keys, cleanup, Tab focus, bubbling | Parent messages, focus events/scopes, mouse hit-testing; configurations are boxed per description |
| [Style](../crates/jilva-core/src/style.rs) | 14 semantic roles, dark/light themes, partial overrides, extensions, composed states, cached tier resolution, runtime switching | Configurable overlay definitions, theme-file adapters |
| [Motion](../crates/jilva-core/src/motion.rs) | Easing, retargetable transitions, injected time, reduced-motion sampling | Automatic component and theme animation |

Studio exercises component-owned state, adjustable layout, Unicode wrapping,
focus, and resizing in a monochrome workbench; counters provide smaller examples.
The optional `recording` feature captures driver batches and verifies typed commands and rendered cells.
See [app tests](../tests/app_runtime.rs), [component tests](../tests/components.rs),
and [render tests](../tests/render_pipeline.rs) for executable evidence.

## Architecture

```text
app -> jilva -> jilva-core
            -> jilva-terminal -> jilva-core
                              -> optional Crossterm
```

- `jilva` curates the public API; behaviour belongs in core or terminal.
- Core has no terminal I/O, environment reads, OS branching, clock reads, or
  executor. Its default build depends on the two Unicode authorities. The optional
  recording feature uses Serde and serde_json for versioned session files.
- Terminal owns detection, session resources, the clock, and the event pump.
  It drives the opaque `Driven` interface; it never inspects app/component state.
- State and capability data flow explicitly. Models and slots need no universal
  `Send`/`Sync`; only messages crossing a thread boundary need to be `Send`.
- Examples, benches, and integration tests import the facade. Their targets are
  declared in `crates/jilva/Cargo.toml`; the root manifest is a virtual workspace.
- Keep three crates until a measured need justifies extraction. Dependencies
  need a stated purpose; safe Rust, edition 2024, and MIT remain workspace rules.

### Runtime

App domain state belongs to `Model`; ephemeral component state belongs to
framework slots. Pure `view` returns an owned, geometry-free `View`.
One input or pending batch drains FIFO follow-ups before at most one submitted
frame. A shared 1024 follow-up budget reports `Error::UpdateOverflow`. The limit
counts processed follow-ups. The external queue has separate capacity limits.
No partial frame is submitted after an update/view error; model mutation is
not rolled back. Focus settling can describe a frame again before submission.

Keys and paste route focused component -> ancestors -> model until consumed.
Unconsumed Tab / Shift+Tab traverse focus; unconsumed Ctrl+C quits. Releases
are dropped. Resize reaches model then all components and forces repaint.
Mouse and terminal-focus events currently reach only the model.
`Effects::send` sends local follow-ups, not cross-thread or parent messages.

Use keys on the outermost view of dynamic siblings. State follows a key;
unkeyed state follows position. Mixed siblings fall back to position; duplicate
keys keep the first slot and give extras fresh ephemeral state. Both misuse
cases assert in debug builds. Replacement changes type => cleanup and remount.
Failed expansion removes new slots while preserving the previous identity map.

### External messages and wakeups

Before startup call `app.enable_ingress(max_messages, max_bytes, payload_bytes)`
once. The returned `Sender` can be cloned for workers. The size function must
cover the payload, including owned data. For text, `String::len` counts UTF-8
bytes. The limits cover queued messages, excluding queue metadata, app state
and messages already being processed. Use a conservative measure for buffers
with spare capacity. Only cross-thread messages need `Send`.

`try_send` returns the original value on `Full` or `Disconnected`. Retry a
full chunk before sending later chunks to preserve order. A message larger
than the byte limit must be split or rejected by the producer. The queue
orders accepted messages by insertion, including across producers. Dropping
a sender does not quit the app. `Sender::cancel` disconnects all producers,
discards queued work and requests shutdown at the next dispatch boundary.
An in-flight update can finish. Quitting or dropping the app disconnects
senders and releases pending messages.

Each driver turn checks one terminal input, then a due `Event::Wakeup(now)`,
then up to 64 external `Event::Message` values already queued at the start
of the pending batch. Each message drains its own local follow-ups before the
next message. The pending batch shares a follow-up budget and paints once
at most. No text is dropped to coalesce paints. Quit stops further dispatch.
For reproducibility use the same ordered inputs, batch boundaries and times.

`App::with_wakeup` sets an initial deadline. `Effects::wake_at` replaces the
single app deadline and `Effects::cancel_wakeup` clears it. The last request
in a successful batch wins. Component requests use the same deadline. Only
the model receives the wakeup, with actual elapsed time, even for late
delivery. To animate, request repaint and rearm for the next sample only
while the transition is active. Use `Transition::value_at_reduced` and skip
rearming when reduced motion is active.

The driver limits its input wait to the next deadline and, with ingress
enabled, to 10 ms because terminal polling cannot be interrupted by a
producer. This is a wait bound, not a latency guarantee. Ready work uses
a non-blocking read. With no deadline or ingress, the original 250 ms idle
bound applies. Idle waits generate no animation events or frames. Custom
drivers can use `Driven::poll_timeout(now)` and `Driven::handle_pending(now)`
with an injected clock. See [ingress tests](../tests/ingress.rs) and the
[driver tests](../crates/jilva-terminal/src/driver.rs).

### Terminal

`Backend` owns `enter/leave`, `size/poll/read`, `submit/flush`, and cached
capabilities. One live session per instance; `leave` is idempotent; operations
requiring a session fail outside it. Setup failures roll back acquired modes,
and cleanup retries failed steps. The driver attempts restoration on normal
return, errors, and panic unwind; cleanup failures can still leave modes active.
Abort, forced termination, and physical emulator behaviour need separate care.

Submissions validate the entire batch before buffering. Control bytes in
printed text are rejected; a failed flush discards the attempted batch rather
than replaying possibly written bytes. Resize invalidates stale geometry.
Capabilities have independent colour/input/screen versions; consumers compare
their relevant domains. Detection is cached, conservative, and overrideable.
Unknown colour evidence defaults to ANSI16; any present `NO_COLOR`, including
empty or `0`, selects mono. Optional input modes require explicit support/options.
### Inline mode and redirected output

Use `run_inline(app, 4)` for a live footer up to four rows high. The
interactive path needs terminal input, terminal output and cursor position
reports. It uses the normal screen and reserves rows below the shell prompt.
The app sees the footer dimensions, including after a resize. `run_inline_with`
accepts an explicit backend for tests or custom terminal options.

Call `effects.commit(text)` from an update when a line or multiline block
is complete. A trailing newline finishes the last line. Empty lines survive
and terminal control characters are removed. Commits precede the next footer
frame in update order, including on quit. The terminal wraps the committed
text and owns its scrollback. Keep drafts in the view and let the driver own
stdout. A resize repositions the footer using the parked cursor. Cleanup
clears its rows and restores terminal modes.

When stdout is redirected, `run_inline` uses `run_plain_with`. This adapter
writes committed lines as UTF-8 with LF endings and skips the live footer.
It processes the initial frame and immediately ready work until the app
finishes or would wait. Queue finite input before running it. For a retained
`Transcript`, `write_plain` writes logical lines with their original line
breaks. Both writer APIs work without Crossterm. See the
[inline tests](../tests/inline.rs) and [streaming example](../examples/streaming.rs).

### Rendering and layout

The pipeline is describe -> expand components -> layout/paint -> diff -> backend.
`unicode-segmentation` defines clusters; `unicode-width` without `cjk` defines
cell widths (ambiguous characters use one cell). Terminal width disagreement
remains possible. Clip/truncate without splitting graphemes or wide-cell pairs.
Text is data, never raw ANSI. Layout consumes measured cell sizes.
`View::wrap` preserves span styles and explicit text lines, prefers ASCII-space
breaks, and splits long words at grapheme boundaries. A two-cell glyph in a
one-column region becomes a styled blank. Parents still allocate row counts.
`View::padding_xy` and `Rect::inner_xy` separate horizontal/vertical spacing.
Flex remainders use largest fraction, earlier item wins ties; overflow makes
later items yield first. Tiny regions clip safely; a running app rejects zero size.
`Change::None < Repaint < Layout` is the invalidation contract, but repaint/layout
currently share the full paint path. Damage regions help only when supplied by
a lower-level caller; sparse terminal output alone does not prove cheap updates.

### Streaming text and editing

The [streaming example](../examples/streaming.rs) uses app-owned
`Transcript` and `Prompt` values. `Effects::size()` supplies screen geometry
during updates, including initial input and follow-ups after a resize.
`Context::size()` supplies it during description. The app allocates a
viewport explicitly and uses `View::text_height(width)` for intrinsic text
height. This measures text, including styled spans, with the same breaks as
painting. General container measurement remains open.

`Transcript::append` joins chunks verbatim. A newline finishes a logical
line and starts another, including an empty trailing line. The default
limits are 1 MiB of UTF-8 including separators, 10,000 logical lines and
32,768 cached row ranges. The oldest complete lines leave first. An oversized
unfinished line retains a grapheme-safe suffix. `TranscriptLimits` sets the
three caps. A zero cache budget retains counts for navigation and computes
ranges as needed. The logical index is bounded by the line limit.

The first layout and width changes may scan retained text. Appending
invalidates only the unfinished line and indexes new lines. Each cached
line holds source ranges, independent of theme. If there is insufficient
space for a line's ranges, its count remains indexed and the visible part
is rewrapped on demand. The viewport describes only visible rows and
resolves styles from the current context. A single very long unfinished
line can still require a full scan of that line.

`Transcript::scroll(width, height, delta)` moves by visual rows. A negative
delta shows older content. Scrolling back pins a logical line and byte
offset. Reflow chooses the row containing that position. If retention
evicts the anchor, it clamps to the oldest surviving text. Scrolling to the
bottom or calling `follow_tail` resumes automatic following.

`Prompt::handle` consumes text, paste and navigation events. Enter inserts
a newline, Ctrl+S submits, Ctrl+P/N navigate bounded history, and Tab and
Ctrl+C remain available to the app. Recall restores the unsent draft and its
caret when moving past the newest entry. Edits preserve grapheme boundaries
and spaces. Paste normalizes CRLF and CR to LF and rejects other control
characters or oversized edits atomically. The defaults are 16 KiB per draft,
8 KiB per paste and 64 history entries. The themed caret stays visible in
a clipped viewport. Enable bracketed paste explicitly on the terminal
backend. See [streaming tests](../tests/streaming.rs) for retention,
anchor, wrapping and editing examples.

### Offline agent chat

The [agent chat example](../examples/agent_chat.rs) streams a greeting into
a full-screen conversation. Try `Greet Ada` and press Ctrl+S. Finished cards
retain their styles in a bounded history. Page Up/Down browse earlier cards
and Ctrl+T switches between light and dark themes. Wide terminals show a
side panel with the in-memory file and shortcuts. `--inline` uses an eight-row
footer and commits completed blocks to shell scrollback.

The multiline `Prompt` and one-shot wakeups drive both layouts. Esc cancels
the current reply and its deadline. The example runs entirely in memory.

`Reply::new(max_bytes)` accepts UTF-8 chunks up to the byte limit. An oversized
chunk leaves the earlier text intact. `AgentCard::markdown` recognizes a single
hash heading, dash list items and block quotes at the start of lines. The
`code`, `tool` and `diff` constructors provide labeled blocks. Use `view` for
themed wrapping, `panel` for a surface with an emphasized heading and
`plain_text` for unwrapped text in scrollback.

While an `Approval` is visible, the model routes keys exclusively to its
decision handler. A fresh unmodified `y` approves a simulated patch preview.
Enter, Esc and `n` decline. Paste and repeats cannot approve. The application
owns the action. Enter keeps the resulting diff in the session and updates
the in-memory file. Esc dismisses the preview.

The same model and script run under an injected clock in the headless tests.
`--headless` explicitly exercises the approval and preview keys. Redirected
stdout without that flag stops at the pending request. See the
[agent tests](../tests/agent.rs) for Unicode splits, theme roles and key handling.

### Session recording and replay

Enable the `recording` feature on `jilva`. The adapter wraps an unstarted
`App` and implements `Driven`, so it works with the existing drivers and
the headless backend. The app supplies a build identifier, initial fixture
bytes and a `MessageCodec` for external messages. Include any seeds or
initial service results in the fixture. The factory must restore the initial
model and theme without starting workers or connecting to live services.

`Recorder::finish` returns a `Recording`. The application chooses where to
store `as_bytes()`. The UTF-8 JSON lines contain a versioned header with
the build, width policy, initial fixture, theme, capabilities, dimensions
and deadline. Each subsequent batch records time, typed input or delivered
messages, wakeups, cancellation, output commands, the resulting cell grid,
the next deadline and shutdown state. A footer checks the batch count.
Cell runs share a style table. Local follow-ups run again through the model.

`Recording::from_bytes` validates the file and resource limits before the
factory runs. `replay` feeds the same runtime with recorded time and messages
without terminal I/O, system clock reads or live producers. It returns the
verified app or a `ReplayError::Divergence` with the first batch, event and
cell when applicable. Batch zero is startup. Coordinates are zero-based.
The replay factory and callbacks must be deterministic and side-effect free.

The default ceilings are 16 MiB, 10,000 batches and 200,000 cells per viewport.
Capture failures surface at `finish` while the live session continues.
Recordings can contain pasted text, prompts, messages and rendered output.
`Recording::redact` lets an app replace fixture bytes, input or message
payloads and regenerate the expected commands and cells in a new session.

The [offline agent](../examples/agent_chat/recording.rs) records a real
interactive session with `--record PATH` or a deterministic script with
`--headless --record PATH`. It creates a new file only. `--replay PATH`
checks the file without a terminal. See the [replay tests](../tests/replay.rs)
for repeated playback, cancellation, malformed data and divergence reports.

### Theming contract

The implementation provides 14 roles: Background, Surface, Overlay, Border,
Text, Muted, Accent, Success, Warning, Danger, Info, Selection, Cursor, Highlight.
Two built-ins (`jilva-dark`, `jilva-light`) have automatic mono
resolution. App deltas override a base, with dark filling missing tokens.
Merge tokens first, apply state overlays, then degrade to terminal capabilities.
Overlay order is Hovered < Active < Focused < Selected; Disabled overrides all.
Focus/selection must remain distinguishable without colour. Missing extension
tokens fall back to Text with a debug marker. Theme switches invalidate paint,
not geometry. Merged palettes and resolved caches are separate values: the app's
theme revision changes only for a different palette; input, time, and resize
reuse resolution. Use `App::with_theme`, `Context::style/style_with`, and
`Effects::set_theme`. Requests commit after successful update/follow-up dispatch,
last request wins; a repeated palette needs no repaint. Raw `View::text` remains
terminal-default text; pass semantic attributes to styled text, spans, and borders.
Missing extensions return Text plus an explicit `missing_extension` diagnostic.
Disabled is visual state, so widgets must still reject disabled interaction.
Mono retains supported reverse video; widgets need structural markers for
independent focus/selection indications. Studio uses a filled row for selection;
its live component uses a heavy border and a `>` marker for focus.

`SemanticToken::Selected` retains its original name and resolves as Selection.
Migration: `Context` is now cheaply `Clone` rather than `Copy`, sharing the
resolved cache; use `.clone()` when retaining a context. Its `new` and
`with_focused` are no longer const; the latter borrows the source context.
The initial overlays have fixed transforms; configurable transforms remain
follow-up work. [Theming tests](../tests/theming.rs) cover switching/state/focus
and all terminal tiers. `themes --headless` exercises three working examples and sizes
across all tiers. `--snapshots DIR` exports actual renderer commands as SVG/text;
SVG pixels assume a monospace font and the documented standard ANSI palette,
so physical emulator/font checks remain separate.
The value-based overrides and role vocabulary take cues from
[Cursive palettes](https://docs.rs/cursive/latest/cursive/theme/index.html) and
[Textual theme variables](https://textual.textualize.io/guide/design/);
this implementation keeps resolution pure and adds no parser dependency.

The default visual language uses black, white, and neutral grays. Status roles
need explicit labels or symbols; colour is not their sole signal. Built-in text
roles meet a 4.5:1 contrast floor on
Background/Surface/Overlay in truecolor, 256-colour, and the standard ANSI16
table; user-remapped ANSI colours can differ. Selection/cursor/highlight pairs
are checked too. 256-colour conversion chooses the nearest stable cube or gray
entry, preserving near-neutral surface depth. The [Studio](../examples/themes.rs)
uses semantic attributes and stable keys. Counter, flex split, and wrapping
settings live in one framework-owned component state slot. Switching examples,
palettes, or viewport sizes preserves that state and focus, including the tiny
window fallback. Its geometry fixture covers 120×36, 80×24, and 40×18.

## Framework comparison

Primary sources checked **2026-10-17**. This is a documentation comparison,
not a benchmark or a claim that unlisted features are absent.

| Framework | Already documented | Implication for Jilva (our assessment) |
| --- | --- | --- |
| Ratatui (Rust) | [Inline/fixed/fullscreen viewports](https://docs.rs/ratatui/latest/ratatui/enum.Viewport.html), [test backend](https://ratatui.rs/concepts/backends/) | Diffing, inline mode, and headless tests are baseline capabilities |
| Cursive (Rust) | [Views, callbacks, themes](https://docs.rs/cursive/latest/cursive/) | A reusable component model and themes alone do not establish a difference |
| iocraft (Rust) | [Declarative flexbox, hooks, animation](https://docs.rs/iocraft/latest/iocraft/) | Readable layout and attractive defaults already have Rust alternatives |
| R3BL TUI (Rust) | [Tokio architecture, Markdown editor, partial/full TUIs](https://docs.rs/crate/r3bl_tui/latest) | Prove useful streaming primitives while retaining a synchronous core |
| Bubble Tea (Go) | [Elm model, inline/full-window apps, Bubbles components](https://github.com/charmbracelet/bubbletea) | Measure complete app ergonomics against an integrated ecosystem |
| Textual (Python) | [Pilot and SVG snapshots](https://textual.textualize.io/guide/testing/), [devtools](https://textual.textualize.io/guide/devtools/) | Regression debugging needs an easy user workflow, beyond a test double |
| OpenTUI (TS/Zig) | [Sticky scrolling/culling](https://opentui.com/docs/components/scrollbox/), [input/clock/frame testing helpers](https://opentui.com/docs/core-concepts/testing/) | Streaming scroll behaviour and test tools must be first-class |
| FrankenTUI (Rust) | [Agent harness and inline logs](https://github.com/Dicklesworthstone/frankentui/blob/main/docs/tutorials/agent-harness.md), [recorder/replayer and frame comparisons](https://github.com/Dicklesworthstone/frankentui/blob/main/CHANGELOG.md#deterministic-replay) | Replay and agent focus already overlap; compete on the complete small API |
| TachyonFX (Ratatui ecosystem) | [Composable effects and animation](https://github.com/ratatui/tachyonfx) | Motion alone is not a unique feature; prioritize purposeful, reduced motion |

## Product direction

**Proposed product promise: build a polished streaming CLI and turn a failing
session into a regression fixture using the same app.** This refines the existing
agent-CLI direction; it remains a hypothesis until real users validate it.

The three priorities are a virtualized transcript with stable scroll position,
consistent themed prompt/tool/approval components, and replay of all runtime
inputs with a useful first-divergence report. Inline scrollback and bounded
producer queues connect these into a usable shell workflow.
Networking, LLM providers, tool execution, and executors belong to the app.
No GUI, web renderer, plugin system, or sibling-language port before a usable
Rust alpha. General TUIs remain supported; the streaming demo sets priorities.

## Development plan

Each milestone is a small sequence of reviewable PRs, in dependency order.
Milestones 1–6 are implemented. Milestone 7 remains planned.
Visual quality is a release gate: review real renderer frames in dark/light and
mono at wide/compact sizes, preserve focus/state through resize, and keep the
primary action and exit visible. New widgets must meet the same baseline.

| Order | Deliverable and code area | Acceptance gate |
| --- | --- | --- |
| 1 | Theme resolver in `style.rs`, context/view integration, facade exports | Reconcile 4 vs 14 tokens; dark/light snapshots across truecolor/256/16/mono; partial overrides and Selected+Focused/Disabled cases; theme switch leaves geometry/focus intact |
| 2 | External typed messages and scheduled wakeups in runtime/driver | Bounded ingress with explicit full/disconnected results; per-turn fairness; deterministic ordering; cancellation/shutdown; fake-clock animation advances without keyboard input and stops waking when idle |
| 3 | Intrinsic text measurement, cached reflow, viewport, multiline prompt | Grapheme editing, paste limits, history; only visible transcript content painted; append preserves a scrolled-up anchor; resize reflows correctly; configurable byte/item/cache caps survive overflow |
| 4 | Managed inline mode plus plain transcript adapter in terminal/renderer | Interactive footer + committed scrollback; one terminal writer; resize does not duplicate/erase history; normal/error/unwind restoration; redirected mode emits text without cursor controls |
| 5 | Offline `agent_chat` example and reusable streaming components | Scripted replies, Markdown subset, code/tool/diff cards, approval; arbitrary chunk boundaries preserve final text; keyboard-only use, cancellation, no network/API key; same script drives headless tests |
| 6 | Opt-in recording/replay adapter and regression helper | Versioned initial state fixture + capabilities, dimensions, theme, width-policy/build identity, time, ordered input/messages/completions; replay runs no live effects; two replays match frames; report first mismatching event/cell |
| 7 | Alpha completion, measured performance, external use | Text/list/table/input/tabs/status bar and accepted grid scope; tested examples/package; platform/terminal evidence; two independently written downstream apps; migration notes and declared MSRV policy |

Milestone 7 covers alpha completion, performance measurements and external use.
The offline agent chat fixture covers input, deadlines, approval, cancellation and resize.
The example uses model-owned phases for exclusive keyboard routing. Reusable
modal dialogs inside component trees still need parent-message routing and
focus scopes. Generic grid and additional widgets remain alpha gates.
Moving inline/recording/approval work into alpha changes the old scope:
record that amendment before treating the expanded release plan as accepted.

Profile long unfinished lines and cache overflow before optimizing further.
The 100,000-append regression checks retained counts and viewport behavior.
It does not measure peak memory or satisfy the streaming latency targets.

Recording is explicitly enabled by the app and stored by the caller.
An app supplies its initial fixture and message codec; record external results
and nondeterministic inputs, including seeds when used. Exact replay applies to
the same build/profile and recorded boundary, not arbitrary user code or terminal
pixels. Redaction generates fresh expected frames for the edited inputs.

## Performance and release evidence

The [render benchmark](../benches/render_diff.rs) measures pure diffing,
retained `Renderer::present`, and paint + present. It does not include app update,
terminal I/O, or streaming. Proposed budgets below are engineering targets;
baseline them on a named reference machine before claiming success.

Presentation now emits and synchronizes each damaged row together. Raw-equal
spans skip both work and grapheme cloning; raw changes still synchronize when
their colours downgrade to an identical visible colour. Invalidation, resize,
and capability changes retain full redraw behavior. `Renderer::render` still
paints the full viewport; this is not cached layout or automatic damage tracking.

Local comparison on **2026-10-18**: Intel Core i5-12400, Windows build 26200,
Rust 1.98.1, release profile, 200×60 cells, truecolor test capabilities. The same
harness ran against `c74c345` and this optimization, offline and without terminal
I/O. Each value is the median of five batch means after 10% warmup; batches
contain 1,000 frames, except full restyling (100) and long emoji (400).

| Presentation workload | Before, µs/frame | After, µs/frame | Commands |
| --- | ---: | ---: | ---: |
| Unchanged mixed text, full damage | 118.7 | 64.8 | 0 |
| One-cell edit, full damage | 123.2 | 67.4 | 4 |
| One-cell edit, one-cell damage | 0.2 | 0.2 | 4 |
| Every cell restyled, including back-buffer copy | 677.5 | 538.2 | 181 |
| Unchanged heap-backed family emoji | 318.1 | 57.5 | 0 |
| Unchanged text view, paint + present | 280.2 | 74.8 | 0 |

Run `cargo bench -p jilva --bench render_diff --locked` to reproduce the scenes.
These are local CPU samples, not per-frame p95, allocation counts, interactive
terminal latency, or a comparison with other frameworks. Machine load changes
the absolute times; command equality and Unicode/damage round trips are tested
separately.

| Workload | Proposed gate |
| --- | --- |
| Idle, no animation | Zero output and zero animation wakeups; bounded input waits remain allowed |
| 10k fixed 80-cell messages, 100 text chunks/s, 80x24 and 200x60 | Warm update+paint+diff p95 <= 2 ms / 8 ms respectively; input-to-frame p95 <= 50 ms under load |
| Scrollback cap reached, then another 100k chunks | Retained text/items/caches stay within configured limits; no continuing memory growth; viewport and anchor stay correct |
| Same versioned session replayed twice | Identical typed commands and batch boundaries; saved fixture also checks expected cells |

Run release builds with fixed scenes, chunk sizes, capability tiers, and seeds.
Report compiler, dependency revisions, machine/OS/terminal, warmup/sample count,
p50/p95, allocations or peak memory, commands, and encoded bytes. Separate
paint/diff CPU cost from actual terminal latency. Compare Ratatui and FrankenTUI
only with equivalent scenes, features, and output correctness; publish harnesses
and raw results before any speed claim. No comparative measurement exists yet.

Before alpha, exercise Windows Terminal, a Linux terminal, a macOS terminal,
and tmux/SSH with resize, CJK/emoji, paste, reduced motion, and cleanup failures.
Headless CI covers Linux/macOS/Windows contracts; it is not visual validation.
Keep checks in [CONTRIBUTING.md](../CONTRIBUTING.md) and API examples in rustdoc.

## Design decisions

| Record | Preserved status | Meaning |
| --- | --- | --- |
| RFC-0001 | Accepted, recorded 2026-10-16; revalidated 2026-10-17 | Rust alpha scope includes runtime, flex/grid, themes, essential widgets |
| RFC-0002 | Accepted, same dates | Hybrid model, framework slots, explicit identity, pure descriptions, synchronous core |
| RFC-0003 | Accepted, same dates | Theme roles, palettes, overlays, fallbacks, and switching implemented; configurable transforms remain |
| RFC-0004–0007 | Draft | Rendering, flex, views, motion implemented; implementation is not design acceptance |
| RFC-0008 | Draft | Runtime/components implemented in slices; default cleanup and other amendments still need recorded decisions |
| ADR-0001–0004 | Accepted records retained | Rust first, three crates, Crossterm seam; agent/streaming CLIs with beauty and reproducibility |
| This plan | Proposed, 2026-10-17 | Priorities and gates above; no new feature acceptance implied |
| Theme integration | Implemented, review pending, 2026-10-17 | Preserve Selected alias; Context shares a resolved cache via Clone; fixed default transforms; no new dependencies |
| External messages and wakeups | Implemented, review pending, 2026-12-31 | Bounded ingress and model wakeups extend the runtime draft. No executor or new dependencies. |
| Session recording and replay | Implemented, review pending | Opt-in Serde JSON lines at the driver seam, versioned app fixtures, delivered messages and cell-level regression checks. |
| Streaming text and prompt | Implemented, review pending, 2026-12-31 | Text measurement, bounded source-indexed reflow, anchored scrolling, editor and update geometry. No new dependencies. |

Keep future proposals in PR descriptions: problem, contract, alternatives,
tests, and unresolved items with owners. Record dated maintainer decisions
here; retain independent technical review and cross-contract checks, with no
mandatory external waiting period. Public seam/error changes require two reviewers.
Breaking changes in `0.x` still need an explicit design amendment and migration
notes; patch releases do not break APIs. The pinned toolchain is not a declared
long-term MSRV promise.

The 43 former design/audit files and four experiment READMEs are consolidated
here; original discussions, rationale, and measurements remain in Git at
`43f285ab0df2945cc630a8bec9cc05e33bdc3e20`. For example:
`git show 43f285a:docs/RFC/0002-component-model.md`.
Historical [experiments](../experiments/rfc-0002/) are detached crates, outside
workspace checks: run `cargo test --manifest-path <experiment>/Cargo.toml`.
Their `negative_*.rs` files intentionally fail compilation; prototype allocation
results do not establish production performance. Update this guide in place;
keep implementation invariants in rustdoc and avoid new audit/report files.
