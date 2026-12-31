//! The run driver (`docs/README.md#architecture`).
//!
//! The driver owns exactly three things: the terminal session, the wall
//! clock, and the event-pump loop. It reads input from a [`Backend`], hands
//! it with the elapsed time to a core-defined [`Driven`] runtime, and writes
//! back the output commands it returns. Dispatch, update, view, layout and
//! paint all stay in `jilva-core`:
//! the `D: Driven` parameter is opaque here and never inspected.

use std::io::{self, Write};
use std::time::{Duration, Instant};

use jilva_core::{Driven, OutputCommand, Result, TerminalCapabilities, Transcript};

use crate::backend::Backend;

/// Longest single wait for input while idle. Input wakes the loop at once;
/// this only bounds how often an idle loop re-checks that it should continue.
const IDLE_POLL: Duration = Duration::from_millis(250);

/// Runs `app` in the real terminal until it finishes, then restores the
/// terminal and returns the app.
///
/// Uses [`CrosstermBackend`](crate::CrosstermBackend) with default options
/// (alternate screen, hidden cursor). See [`run_with`] for the exit-path
/// guarantees and for choosing another backend.
///
/// # Errors
///
/// Returns the first error from the terminal session or the app; the
/// terminal is restored first.
#[cfg(feature = "crossterm")]
pub fn run<D: Driven>(app: D) -> Result<D> {
    run_with(&mut crate::CrosstermBackend::new(), app)
}

/// Runs `app` on `backend` until it finishes, then restores the terminal and
/// returns the app.
///
/// Each turn handles at most one input, then services due work. A ready
/// deadline or queue uses a non-blocking read. Otherwise the driver waits
/// for input up to the runtime's requested bound. Time is elapsed since
/// the session started. Empty frames produce no terminal writes.
///
/// The terminal is restored on every exit path the process survives: normal
/// return, an error from the app or the backend, and panic unwind (a guard
/// calls `leave`). A panic configured to abort cannot be intercepted.
///
/// # Example
///
/// Headless, with a scripted backend and a trivial runtime:
///
/// ```rust
/// use std::time::Duration;
/// use jilva_core::{Driven, InputEvent, OutputCommand, Result, TerminalCapabilities};
/// use jilva_terminal::{TestDoubleBackend, run_with};
///
/// /// Finishes on the first key.
/// struct UntilKey(bool);
///
/// impl Driven for UntilKey {
///     fn start(
///         &mut self,
///         _caps: &TerminalCapabilities,
///         _size: (u16, u16),
///         _now: Duration,
///     ) -> Result<Vec<OutputCommand>> {
///         Ok(vec![OutputCommand::print_segment("ready")])
///     }
///     fn handle(&mut self, input: InputEvent, _now: Duration) -> Result<Vec<OutputCommand>> {
///         self.0 = matches!(input, InputEvent::Key(_));
///         Ok(Vec::new())
///     }
///     fn is_finished(&self) -> bool {
///         self.0
///     }
/// }
///
/// let mut backend = TestDoubleBackend::default();
/// backend.script(TestDoubleBackend::key('q'));
/// backend.fail_poll_when_exhausted(); // a missing quit fails instead of spinning
/// let app = run_with(&mut backend, UntilKey(false))?;
/// assert!(app.is_finished());
/// assert!(!backend.is_entered());
/// # Ok::<(), jilva_core::Error>(())
/// ```
///
/// # Errors
///
/// Returns the first error from `enter`, the app, or the I/O loop; then any
/// error from restoring the terminal.
pub fn run_with<D: Driven, B: Backend + ?Sized>(backend: &mut B, app: D) -> Result<D> {
    drive(backend, app, None)
}

/// Runs a live footer on the normal screen, committing completed lines
/// above it. Redirected stdout uses [run_plain_with] without entering a
/// terminal session. The default interactive backend requests bracketed paste.
///
/// # Errors
///
/// Returns setup, application, output or cleanup errors. A zero footer
/// height is invalid.
#[cfg(feature = "crossterm")]
pub fn run_inline<D: Driven>(app: D, max_rows: u16) -> Result<D> {
    use std::io::IsTerminal;
    let stdout = io::stdout();
    if !stdout.is_terminal() {
        return run_plain_with(&mut stdout.lock(), app, max_rows);
    }
    let mut backend = crate::CrosstermBackend::with_options(crate::BackendOptions {
        alternate_screen: false,
        bracketed_paste: true,
        ..Default::default()
    });
    run_inline_with(&mut backend, app, max_rows)
}

/// Runs an inline session on an explicit backend. The application sees the
/// live footer dimensions, never the entire physical screen.
///
/// # Errors
///
/// Returns an error for an unsupported backend, zero rows, or any session
/// failure. As with [run_with], cleanup is attempted on panic unwind.
pub fn run_inline_with<D: Driven, B: Backend + ?Sized>(
    backend: &mut B,
    app: D,
    max_rows: u16,
) -> Result<D> {
    if max_rows == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "footer height must be positive",
        )
        .into());
    }
    drive(backend, app, Some(max_rows))
}

/// Writes a retained transcript as plain UTF-8, preserving logical line
/// breaks and omitting terminal controls. No viewport, wrapping or ANSI
/// styling is applied. Does not append a newline to an unfinished line.
///
/// # Errors
///
/// Propagates write and flush failures without retrying a partial record.
pub fn write_plain(writer: &mut (impl Write + ?Sized), transcript: &Transcript) -> io::Result<()> {
    for (index, line) in transcript.lines().enumerate() {
        if index != 0 {
            writer.write_all(b"\n")?;
        }
        let text: String = line.chars().filter(|ch| !ch.is_control()).collect();
        writer.write_all(text.as_bytes())?;
    }
    writer.flush()
}

/// Processes the initial frame and immediately ready batches with no
/// terminal input, clock waits or control sequences. Only committed lines
/// are written. Producers should queue a finite script before calling this
/// adapter. It returns the app when it finishes or would need to wait.
///
/// # Errors
///
/// Returns errors from the app, invalid committed text or the writer.
pub fn run_plain_with<D: Driven>(
    writer: &mut (impl Write + ?Sized),
    mut app: D,
    max_rows: u16,
) -> Result<D> {
    if max_rows == 0 {
        return Err(io::Error::new(
            io::ErrorKind::InvalidInput,
            "footer height must be positive",
        )
        .into());
    }
    let mut caps = TerminalCapabilities::conservative(0);
    caps.color = jilva_core::ColorProfile::mono_no_color();
    caps.screen = jilva_core::ScreenProfile::conservative()
        .with_size(80, max_rows)
        .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidInput, "invalid output dimensions"))?;
    let mut frame = app.start(&caps, (80, max_rows), Duration::ZERO)?;
    loop {
        crate::backend::validate_batch(&[], &frame, (80, max_rows), true)?;
        for command in &frame {
            if let OutputCommand::CommitLine { text } = command {
                writer.write_all(text.as_bytes())?;
                writer.write_all(b"\n")?;
            }
        }
        if app.is_finished() || app.poll_timeout(Duration::ZERO) != Some(Duration::ZERO) {
            break;
        }
        frame = app.handle_pending(Duration::ZERO)?;
    }
    writer.flush()?;
    Ok(app)
}

fn drive<D: Driven, B: Backend + ?Sized>(
    backend: &mut B,
    mut app: D,
    inline: Option<u16>,
) -> Result<D> {
    let entered = match inline {
        Some(rows) => backend.enter_inline(rows),
        None => backend.enter(),
    };
    if let Err(error) = entered {
        // A failed rollback keeps pending cleanup; `leave` retries it.
        let _ = backend.leave();
        return Err(error.into());
    }
    let mut session = SessionGuard {
        backend,
        left: false,
    };
    let started = Instant::now();
    let pumped = pump(session.backend, &mut app, || started.elapsed());
    session.left = true;
    let restored = session.backend.leave();
    pumped?;
    restored?;
    Ok(app)
}

/// Calls `leave` if the loop unwinds before the normal teardown.
struct SessionGuard<'a, B: Backend + ?Sized> {
    backend: &'a mut B,
    left: bool,
}

impl<B: Backend + ?Sized> Drop for SessionGuard<'_, B> {
    fn drop(&mut self) {
        if !self.left {
            // Best effort during unwind; there is no caller to report to.
            let _ = self.backend.leave();
        }
    }
}

/// Check input between batches even under a continuous stream of messages.
fn pump<D: Driven, B: Backend + ?Sized>(
    backend: &mut B,
    app: &mut D,
    now: impl Fn() -> Duration,
) -> Result<()> {
    let capabilities = backend.capabilities();
    let size = backend.size()?;
    let frame = app.start(&capabilities, size, now())?;
    present(backend, &frame)?;
    while !app.is_finished() {
        let timeout = app.poll_timeout(now()).unwrap_or(IDLE_POLL).min(IDLE_POLL);
        // read() is already non-blocking. Avoid a wait when work is ready.
        if (timeout.is_zero() || backend.poll(timeout)?)
            && let Some(input) = backend.read()?
        {
            let frame = app.handle(input, now())?;
            present(backend, &frame)?;
        }
        if !app.is_finished() {
            let time = now();
            if app.poll_timeout(time) == Some(Duration::ZERO) {
                let frame = app.handle_pending(time)?;
                present(backend, &frame)?;
            }
        }
    }
    Ok(())
}

/// Submits and flushes one frame; an empty frame costs no backend call.
fn present<B: Backend + ?Sized>(backend: &mut B, frame: &[OutputCommand]) -> std::io::Result<()> {
    if frame.is_empty() {
        return Ok(());
    }
    backend.submit(frame)?;
    backend.flush()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::TestDoubleBackend;
    use crate::test_double::FailOp;
    use jilva_core::{Error, InputEvent, KeyCode, TerminalCapabilities};
    use std::io;
    use std::panic::{AssertUnwindSafe, catch_unwind};

    /// A runtime stand-in: prints each key, finishes on `q`, fails on `e`,
    /// panics on `p`.
    #[derive(Debug, Default)]
    struct Echo {
        started_with: Option<(u16, u16)>,
        keys: Vec<String>,
        finished: bool,
    }

    impl Driven for Echo {
        fn start(
            &mut self,
            _capabilities: &TerminalCapabilities,
            size: (u16, u16),
            _now: Duration,
        ) -> Result<Vec<OutputCommand>> {
            self.started_with = Some(size);
            Ok(vec![
                OutputCommand::move_to(0, 0),
                OutputCommand::print_segment("start"),
            ])
        }

        fn handle(&mut self, input: InputEvent, _now: Duration) -> Result<Vec<OutputCommand>> {
            let InputEvent::Key(key) = input else {
                return Ok(Vec::new());
            };
            let KeyCode::Text(text) = key.code else {
                return Ok(Vec::new());
            };
            match text.as_str() {
                "q" => {
                    self.finished = true;
                    Ok(Vec::new())
                }
                "e" => Err(Error::Callback("echo failed".to_string())),
                "p" => panic!("echo panicked"),
                _ => {
                    self.keys.push(text.clone());
                    Ok(vec![OutputCommand::print_segment(text)])
                }
            }
        }

        fn is_finished(&self) -> bool {
            self.finished
        }
    }

    fn scripted(keys: &str) -> TestDoubleBackend {
        let mut backend = TestDoubleBackend::with_size(TestDoubleBackend::full_profile(), 10, 3);
        for key in keys.chars() {
            backend.script(TestDoubleBackend::key(key));
        }
        backend.fail_poll_when_exhausted();
        backend
    }

    #[test]
    fn a_deadline_wakes_the_driver_without_input_and_stops_after_quit() {
        use jilva_core::{App, Context, Effects, Event, Model, Outcome, View};
        use std::cell::Cell;

        struct Timer(Vec<Duration>);
        impl Model for Timer {
            type Message = ();

            fn update(&mut self, event: Event, effects: &mut Effects) -> Result<Outcome> {
                let Event::Wakeup(now) = event else {
                    return Ok(Outcome::Ignored);
                };
                self.0.push(now);
                if self.0.len() == 2 {
                    effects.quit();
                } else {
                    effects.wake_at(now + Duration::from_millis(10));
                }
                Ok(Outcome::repaint())
            }

            fn view(&self, _: &Context) -> Result<View> {
                Ok(View::text(&self.0.len().to_string()))
            }
        }

        let mut backend = TestDoubleBackend::default();
        backend.enter().unwrap();
        backend.inject_at(FailOp::Poll, 4, io::ErrorKind::TimedOut);
        let mut app = App::new(Timer(Vec::new())).with_wakeup(Duration::from_millis(10));
        let clock = Cell::new(Duration::ZERO);
        pump(&mut backend, &mut app, || {
            let now = clock.get();
            clock.set(now + Duration::from_millis(5));
            now
        })
        .unwrap();
        assert_eq!(
            app.model().0,
            [Duration::from_millis(10), Duration::from_millis(20)]
        );
        assert_eq!(backend.op_calls(FailOp::Poll), 2);
        assert_eq!(backend.op_calls(FailOp::Read), 0);
        assert_eq!(backend.flush_count(), 2);
        assert_eq!(app.next_wakeup(), None);
        backend.leave().unwrap();
    }

    #[test]
    fn drives_until_finished_and_restores() {
        let mut backend = scripted("abq");
        let echo = run_with(&mut backend, Echo::default()).expect("runs");
        assert_eq!(echo.started_with, Some((10, 3)));
        assert_eq!(echo.keys, ["a", "b"]);
        assert!(!backend.is_entered());
        // First frame plus one frame per printed key; `q` paints nothing.
        assert_eq!(backend.flushed_command_batches().len(), 3);
    }

    #[test]
    fn an_app_error_restores_the_terminal_and_returns_the_error() {
        let mut backend = scripted("ae");
        let error = run_with(&mut backend, Echo::default()).expect_err("app fails");
        assert!(matches!(error, Error::Callback(_)));
        assert!(!backend.is_entered());
    }

    #[test]
    fn a_panic_unwinds_through_the_guard_and_restores_the_terminal() {
        let mut backend = scripted("ap");
        let unwound = catch_unwind(AssertUnwindSafe(|| {
            let _ = run_with(&mut backend, Echo::default());
        }));
        assert!(unwound.is_err(), "the app panic propagates");
        assert!(!backend.is_entered());
    }

    #[test]
    fn a_script_without_quit_fails_instead_of_spinning() {
        let mut backend = scripted("ab");
        let error = run_with(&mut backend, Echo::default()).expect_err("exhausted");
        assert!(matches!(error, Error::Io(ref io) if io.kind() == io::ErrorKind::UnexpectedEof));
        assert!(!backend.is_entered());
    }

    #[test]
    fn an_enter_failure_never_starts_the_app() {
        let mut backend = scripted("q");
        backend.fail_enter(io::ErrorKind::PermissionDenied);
        let error = run_with(&mut backend, Echo::default()).expect_err("enter fails");
        assert!(matches!(error, Error::Io(_)));
        assert!(!backend.is_entered());
    }

    #[test]
    fn a_flush_failure_stops_the_loop_and_still_leaves() {
        let mut backend = scripted("aq");
        backend.inject_at(FailOp::Flush, 2, io::ErrorKind::BrokenPipe);
        let error = run_with(&mut backend, Echo::default()).expect_err("flush fails");
        assert!(matches!(error, Error::Io(ref io) if io.kind() == io::ErrorKind::BrokenPipe));
        assert!(!backend.is_entered());
    }
}
