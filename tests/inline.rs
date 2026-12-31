//! Exercise inline and redirected output through the public facade.

use std::io;
use std::panic::{AssertUnwindSafe, catch_unwind};

use jilva::{
    App, Backend, Context, Effects, Event, InputEvent, Model, Outcome, OutputCommand,
    TestDoubleBackend, Transcript, View, run_inline_with, run_plain_with, write_plain,
};

#[derive(Default)]
struct Log {
    sizes: Vec<(u16, u16)>,
}

impl Model for Log {
    type Message = String;

    fn update(
        &mut self,
        event: Event<String>,
        effects: &mut Effects<String>,
    ) -> jilva::Result<Outcome> {
        match event {
            Event::Message(text) => effects.commit(&text),
            Event::Key(key) if key.is_text("q") => {
                effects.commit("done");
                effects.quit();
            }
            Event::Key(key) if key.is_text("p") => panic!("unwind during update"),
            Event::Key(_) => effects.commit("one\n\n二"),
            Event::Resize { .. } => self.sizes.push(effects.size()),
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::unchanged())
    }

    fn view(&self, cx: &Context) -> jilva::Result<View> {
        assert!(!cx.capabilities().screen.alternate_screen);
        Ok(View::text("live"))
    }
}

fn backend() -> TestDoubleBackend {
    TestDoubleBackend::with_size(TestDoubleBackend::full_profile(), 20, 8)
}

#[test]
fn committed_lines_survive_resize_and_quit_once() {
    let mut backend = backend();
    backend.script_all(vec![
        TestDoubleBackend::key('a'),
        InputEvent::Resize { cols: 20, rows: 10 },
        InputEvent::Resize { cols: 8, rows: 1 },
        InputEvent::Resize { cols: 12, rows: 6 },
        TestDoubleBackend::key('q'),
    ]);
    backend.fail_poll_when_exhausted();
    let app = run_inline_with(&mut backend, App::new(Log::default()), 3).unwrap();
    assert_eq!(app.model().sizes, [(20, 3), (8, 1), (12, 3)]);
    let batches = backend.flushed_command_batches();
    let lines: Vec<_> = batches
        .iter()
        .flatten()
        .filter_map(|command| match command {
            OutputCommand::CommitLine { text } => Some(text.as_str()),
            _ => None,
        })
        .collect();
    assert_eq!(lines, ["one", "", "二", "done"]);
    assert_eq!(batches.last().unwrap().len(), 1);
    assert!(!backend.raw_mode_active());
    assert!(!backend.alternate_screen_active());
}

#[test]
fn failed_flush_and_unwind_restore_the_session() {
    let mut backend = backend();
    backend.script(TestDoubleBackend::key('a'));
    backend.fail_flush_at(2, io::ErrorKind::BrokenPipe);
    assert!(run_inline_with(&mut backend, App::new(Log::default()), 2).is_err());
    assert!(!backend.is_entered());
    assert!(!backend.raw_mode_active());
    backend.script(TestDoubleBackend::key('p'));
    backend.fail_poll_when_exhausted();
    assert!(
        catch_unwind(AssertUnwindSafe(|| {
            let _ = run_inline_with(&mut backend, App::new(Log::default()), 2);
        }))
        .is_err()
    );
    assert!(!backend.is_entered());
    assert!(!backend.raw_mode_active());
}

#[test]
fn commits_require_inline_mode_and_a_valid_prefix() {
    let mut backend = backend();
    assert!(backend.enter_inline(0).is_err());
    backend.enter().unwrap();
    assert!(
        backend
            .submit(&OutputCommand::commit_lines("wrong mode"))
            .is_err()
    );
    backend.leave().unwrap();
    backend.enter_inline(2).unwrap();
    assert_eq!(backend.size().unwrap(), (20, 2));
    assert!(!backend.alternate_screen_active());
    let invalid = OutputCommand::CommitLine {
        text: "\x1b[2J".into(),
    };
    assert!(
        backend
            .submit(&[OutputCommand::move_to(0, 0), invalid])
            .is_err()
    );
    backend
        .submit(&OutputCommand::commit_lines("safe"))
        .unwrap();
    backend.submit(&[OutputCommand::move_to(0, 0)]).unwrap();
    assert!(
        backend
            .submit(&OutputCommand::commit_lines("late"))
            .is_err()
    );
    backend.flush().unwrap();
    assert_eq!(backend.flushed_command_batches()[0].len(), 2);
    backend.leave().unwrap();
}

#[test]
fn redirected_output_keeps_logical_lines_and_omits_the_footer() {
    let mut app = App::new(Log::default());
    let sender = app.enable_ingress(4, 128, String::len).unwrap();
    for text in ["日本語\r\n\nlong line", "a\x1b[2J\u{009b}b\n"] {
        sender.try_send(text.to_owned()).unwrap();
    }
    let mut bytes = Vec::new();
    run_plain_with(&mut bytes, app, 1).unwrap();
    assert_eq!(bytes, "日本語\n\nlong line\na[2Jb\n".as_bytes());

    let mut transcript = Transcript::default();
    transcript.append("α\n\nβ\n");
    bytes.clear();
    write_plain(&mut bytes, &transcript).unwrap();
    assert_eq!(bytes, "α\n\nβ\n".as_bytes());
}
