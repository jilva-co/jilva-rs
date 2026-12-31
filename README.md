<p align="center">
  <img src="https://raw.githubusercontent.com/jilva-co/.github/main/profile/jilva-logo.png" width="100" alt="Jilva logo" />
</p>

# jilva-rs

A Rust TUI framework for streaming CLIs, with an explicit update/view loop,
reusable components, and terminal-independent rendering.

![Jilva Studio: an actual 120 × 36 renderer frame](assets/studio-dark.svg)

Black-and-white defaults, visible keyboard focus, and working examples of
component state, responsive layout, and Unicode text.

**Unreleased (`0.0.0`).** The terminal backend, renderer, flex layout, app
runtime, components, and semantic dark/light themes work. Apps can opt into
bounded external messages and one-shot wakeups. A scrolling transcript and
multiline prompt are available. Inline mode supports shell scrollback and
plain text on redirected stdout. Opt-in session recording and replay are available.

**[Project guide and development plan](docs/README.md)** — current capabilities,
architecture, framework comparison, milestones, and design decisions in one file.
Detailed API contracts and runnable examples live beside the Rust code.

## Try it

Requires the pinned Rust **1.98.1** toolchain (edition 2024) and Git.

```sh
git clone https://github.com/jilva-co/jilva-rs.git
cd jilva-rs
cargo test --workspace --locked
cargo run -p jilva --example themes --locked
```

In Studio, `1` / `2` / `3` choose Counter, Layout, or Unicode. Press Tab to
focus the example, then `+` / `-` or Enter to interact; `r` resets it, `t`
switches dark/light, and `q` quits. Each example retains its component state
when switching examples, palettes, or terminal sizes. Everything runs offline.
Styles use semantic roles rather than app-defined RGB.
For smaller examples of state and focus:

```sh
cargo run -p jilva --example counters --locked
cargo run -p jilva --example counter --locked
```

Try the [streaming example](examples/streaming.rs) with a bounded transcript
and multiline editor. Enter inserts a newline, Ctrl+S submits, Ctrl+P/N
navigate history, Page Up/Down scroll, and Ctrl+C quits.

```sh
cargo run -p jilva --example streaming --locked
```

Pass `--inline` to keep a four-row prompt in the shell. Submitted lines
stay in terminal scrollback. Redirecting stdout writes plain UTF-8 text.

```sh
cargo run -p jilva --example streaming --locked -- --inline
cargo run -p jilva --example streaming --locked > transcript.txt
```

Try the [offline agent chat](examples/agent_chat.rs) in a full-screen terminal.
Type `Greet Ada` and press Ctrl+S. Press `y` to preview the patch or Enter
to decline. Enter keeps the preview in the session. Ctrl+T switches themes,
Page Up/Down browse earlier cards, Esc cancels and Ctrl+C quits.
Use `--inline` for shell scrollback.

```sh
cargo run -p jilva --example agent_chat --locked
cargo run -p jilva --example agent_chat --locked -- --inline
cargo run -p jilva --example agent_chat --locked -- --headless
```

Record a scripted session to a new file and replay it without a terminal.
The [recording guide](docs/README.md#session-recording-and-replay) covers
the file format, limits and redaction.

```sh
cargo run -p jilva --features recording --example agent_chat --locked -- --headless --record chat.jsonl
cargo run -p jilva --features recording --example agent_chat --locked -- --replay chat.jsonl
```

For CI or a shell without an interactive terminal:

```sh
cargo run -p jilva --no-default-features --example streaming --locked -- --headless
cargo run -p jilva --no-default-features --example headless_demo --locked
cargo run -p jilva --no-default-features --example view_demo --locked
cargo run -p jilva --no-default-features --example themes --locked -- --headless
```

Add `--snapshots target/studio` instead of `--headless` to export SVG/text frames
at 120×36, 80×24, and 40×18 across all four colour tiers, without a terminal.

Measure diffing, retained-frame updates, and paint + present locally:

```sh
cargo bench -p jilva --bench render_diff --locked
```

The [performance evidence](docs/README.md#performance-and-release-evidence)
records the workload and limits of these CPU measurements.

The default `crossterm` feature supplies the real terminal backend. Disabling
defaults keeps the headless backend and runtime without a terminal library.
Browse [examples](examples/) for rendering, motion, and backend demonstrations;
`cargo doc -p jilva --no-deps --open` opens the public API.

## Direction

Jilva is being developed around agent-style and other streaming CLIs:
the transcript, multiline prompt and [inline mode](docs/README.md#inline-mode-and-redirected-output)
are available alongside [agent cards and keyboard approval](docs/README.md#offline-agent-chat).
Replayable bug reports are planned.

For streaming data, [enable ingress](docs/README.md#external-messages-and-wakeups)
on the app and give the sender to a producer. Use a one-shot deadline to
advance an animation between inputs. The core stays synchronous and independent
of an async runtime. Applications own networking and model providers; the framework owns terminal interaction.
The [comparison and milestones](docs/README.md#framework-comparison) explain
what existing frameworks already provide and what Jilva still needs to prove.

## Repository

| Path | Purpose |
| --- | --- |
| [`crates/jilva`](crates/jilva/) | Public facade used by apps, examples, and integration tests |
| [`crates/jilva-core`](crates/jilva-core/) | State, components, layout, rendering, and pure data |
| [`crates/jilva-terminal`](crates/jilva-terminal/) | Terminal I/O, capability detection, driver, and test backend |
| [`examples/`](examples/) / [`tests/`](tests/) / [`benches/`](benches/) | Runnable usage, headless verification, and measurements |

Read [CONTRIBUTING.md](CONTRIBUTING.md) for checks and review rules.
[MIT license](LICENSE) · [Security reports](SECURITY.md) · [Changelog](CHANGELOG.md).
