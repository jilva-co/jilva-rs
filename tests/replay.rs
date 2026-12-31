//! Exercise the opt-in adapter through the public facade.

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use jilva::{
    App, Context, Driven, Effects, Event, InputEvent, KeyEncoding, KeyEvent, KeyEventKind,
    KeyModifiers, MessageCodec, Model, MouseButton, MouseEvent, MouseKind, Outcome, Recorder,
    Recording, RecordingLimits, Redaction, ReplayError, SemanticToken, TerminalCapabilities,
    TestDoubleBackend, Theme, View, run_with,
};

const BUILD: &str = "test-app/1";

fn codec() -> MessageCodec<String> {
    MessageCodec::new(
        |text: &String| Ok(text.as_bytes().to_vec()),
        |bytes| String::from_utf8(bytes.to_vec()).map_err(|err| err.to_string()),
    )
}

type CancellationSlot = Rc<RefCell<Option<jilva::Sender<String>>>>;

#[derive(Default)]
struct Log {
    text: String,
    changed: bool,
    cancel: Option<CancellationSlot>,
}

impl Model for Log {
    type Message = String;

    fn update(
        &mut self,
        event: Event<String>,
        effects: &mut Effects<String>,
    ) -> jilva::Result<Outcome> {
        match event {
            Event::Wakeup(now) => self.text.push_str(&format!("@{}", now.as_millis())),
            Event::Message(message) => {
                self.text.push_str(&message);
                if let Some(cancel) = &self.cancel
                    && let Some(sender) = cancel.borrow().as_ref()
                {
                    sender.cancel();
                }
                if message == "more" {
                    effects.send("!".to_owned());
                }
            }
            Event::Paste(text) => self.text.push_str(&text),
            Event::Key(key) if key.is_text("c") => {
                effects.commit(if self.changed { "other" } else { "original" })
            }
            Event::Key(key) if key.is_text("t") => effects.set_theme(Theme::light()),
            Event::Key(key) if key.is_text("s") => effects.wake_at(Duration::from_millis(10)),
            Event::Mouse(_) => self.text.push('m'),
            Event::TerminalFocus(focused) => self.text.push(if focused { '+' } else { '-' }),
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::repaint())
    }

    fn view(&self, cx: &Context) -> jilva::Result<View> {
        let text = if self.changed && self.text.contains("more") {
            self.text.replace("more", "mOre")
        } else {
            self.text.clone()
        };
        Ok(View::styled_text(&text, cx.style(SemanticToken::Text)).wrap())
    }
}

fn make_app(bytes: &[u8]) -> jilva::Result<App<Log>> {
    let text =
        String::from_utf8(bytes.to_vec()).map_err(|err| jilva::Error::Callback(err.to_string()))?;
    Ok(App::new(Log {
        text,
        ..Log::default()
    })
    .with_theme(Theme::dark().named("fixture")))
}

fn session() -> Recording {
    let mut app = make_app(b"seed").unwrap();
    let sender = app.enable_ingress(8, 128, String::len).unwrap();
    let mut recorder = Recorder::new(
        app,
        BUILD,
        b"seed".to_vec(),
        codec(),
        RecordingLimits::default(),
    )
    .unwrap();
    let caps = TestDoubleBackend::full_profile();
    recorder.start(&caps, (40, 4), Duration::ZERO).unwrap();
    recorder
        .handle(TestDoubleBackend::key('s'), Duration::ZERO)
        .unwrap();
    assert!(
        recorder
            .handle_pending(Duration::from_millis(5))
            .unwrap()
            .is_empty()
    );
    sender.try_send("more".into()).unwrap();
    sender.try_send("日".into()).unwrap();
    recorder.handle_pending(Duration::from_millis(10)).unwrap();
    recorder
        .handle(
            InputEvent::Resize { cols: 18, rows: 5 },
            Duration::from_millis(11),
        )
        .unwrap();
    recorder
        .handle(InputEvent::Focus(true), Duration::from_millis(12))
        .unwrap();
    recorder
        .handle(
            InputEvent::Mouse(MouseEvent::new(MouseKind::Down, MouseButton::Left, 1, 2)),
            Duration::from_millis(13),
        )
        .unwrap();
    recorder
        .handle(TestDoubleBackend::key('t'), Duration::from_millis(14))
        .unwrap();
    recorder
        .handle(
            InputEvent::Paste("private".into()),
            Duration::from_millis(15),
        )
        .unwrap();
    let release = KeyEvent::text("q", KeyModifiers::NONE, KeyEncoding::Enhanced)
        .unwrap()
        .with_kind(KeyEventKind::Release);
    recorder
        .handle(InputEvent::Key(release), Duration::from_millis(16))
        .unwrap();
    sender.cancel();
    recorder.handle_pending(Duration::from_millis(17)).unwrap();
    assert!(recorder.is_finished());
    recorder.finish().unwrap()
}

#[test]
fn round_trip_replays_the_same_batches_twice() {
    let original = session();
    let saved =
        Recording::from_bytes(original.as_bytes().to_vec(), RecordingLimits::default()).unwrap();
    assert_eq!(saved.steps(), 11);
    for _ in 0..2 {
        let app = saved.replay(BUILD, make_app, codec()).unwrap();
        assert_eq!(app.model().text, "seed@10more!日+mprivate");
        assert!(app.is_finished());
        assert_eq!(app.theme(), &Theme::light());
    }
}

#[test]
fn first_mismatching_cell_identifies_the_wakeup_batch() {
    let saved = session();
    let error = saved
        .replay(
            BUILD,
            |fixture| {
                Ok(App::new(Log {
                    text: String::from_utf8_lossy(fixture).into_owned(),
                    changed: true,
                    ..Log::default()
                })
                .with_theme(Theme::dark().named("fixture")))
            },
            codec(),
        )
        .err()
        .unwrap();
    assert!(matches!(
        error,
        ReplayError::Divergence {
            step: 3,
            event: "wakeup",
            cell: Some((8, 0)),
            ..
        }
    ));
}

#[test]
fn redaction_regenerates_cells_and_commands() {
    let saved = session();
    let redacted = saved
        .redact(BUILD, make_app, codec(), |value| match value {
            Redaction::Input(InputEvent::Paste(text)) => *text = "public".into(),
            Redaction::Message(bytes) if bytes == b"more" => *bytes = b"less".to_vec(),
            Redaction::Fixture(bytes) => *bytes = b"start".to_vec(),
            _ => {}
        })
        .unwrap();
    let encoded = std::str::from_utf8(redacted.as_bytes()).unwrap();
    assert!(!encoded.contains("private"));
    assert!(!encoded.contains("more"));
    assert_eq!(
        redacted
            .replay(BUILD, make_app, codec())
            .unwrap()
            .model()
            .text,
        "start@10less日+mpublic"
    );
    assert_eq!(
        saved.replay(BUILD, make_app, codec()).unwrap().model().text,
        "seed@10more!日+mprivate"
    );
}

#[test]
fn invalid_files_and_incompatible_factories_are_rejected() {
    let saved = session();
    let bytes = saved.as_bytes();
    for cutoff in [0, 1, bytes.len() - 1, bytes.len() - 2, bytes.len() / 2] {
        assert!(
            Recording::from_bytes(bytes[..cutoff].to_vec(), RecordingLimits::default()).is_err()
        );
    }
    let text = std::str::from_utf8(bytes).unwrap();
    for (from, to) in [
        ("\"version\":1", "\"version\":2"),
        ("\"size\":[40,4]", "\"size\":[65535,65535]"),
        ("\"steps\":11", "\"steps\":10"),
    ] {
        let bad = text.replacen(from, to, 1);
        assert_ne!(bad, text);
        assert!(Recording::from_bytes(bad.into_bytes(), RecordingLimits::default()).is_err());
    }
    assert!(saved.replay("other", make_app, codec()).is_err());
    assert!(
        saved
            .replay(BUILD, |_| Ok(App::new(Log::default())), codec())
            .is_err()
    );
    assert!(
        saved
            .replay(
                BUILD,
                |fixture| {
                    let mut app = make_app(fixture)?;
                    app.enable_ingress(1, 64, String::len)?;
                    Ok(app)
                },
                codec()
            )
            .is_err()
    );
}

#[test]
fn recording_limit_does_not_break_live_output() {
    let limits = RecordingLimits {
        max_steps: 1,
        ..Default::default()
    };
    let mut recorder =
        Recorder::new(make_app(b"").unwrap(), BUILD, vec![], codec(), limits).unwrap();
    recorder
        .start(
            &TerminalCapabilities::conservative(0),
            (12, 2),
            Duration::ZERO,
        )
        .unwrap();
    let commands = recorder
        .handle(InputEvent::Paste("hello".into()), Duration::ZERO)
        .unwrap();
    assert!(!commands.is_empty());
    assert_eq!(recorder.app().model().text, "hello");
    assert_eq!(recorder.finish().unwrap_err(), ReplayError::Limit("steps"));
    let saved = session();
    let limits = RecordingLimits {
        max_bytes: saved.as_bytes().len() - 1,
        ..Default::default()
    };
    assert_eq!(
        Recording::from_bytes(saved.as_bytes().to_vec(), limits).unwrap_err(),
        ReplayError::Limit("bytes")
    );
}

#[test]
fn a_cancellation_during_delivery_discards_the_undelivered_tail() {
    let slot = Rc::new(RefCell::new(None));
    let mut app = App::new(Log {
        cancel: Some(slot.clone()),
        ..Log::default()
    })
    .with_theme(Theme::dark().named("fixture"));
    let sender = app.enable_ingress(2, 32, String::len).unwrap();
    sender.try_send("first".into()).unwrap();
    sender.try_send("discard".into()).unwrap();
    *slot.borrow_mut() = Some(sender);
    let mut recorder =
        Recorder::new(app, BUILD, vec![], codec(), RecordingLimits::default()).unwrap();
    recorder
        .start(
            &TerminalCapabilities::conservative(1),
            (10, 2),
            Duration::ZERO,
        )
        .unwrap();
    recorder.handle_pending(Duration::ZERO).unwrap();
    assert!(recorder.is_finished());
    let saved = recorder.finish().unwrap();
    let replay = saved.replay(BUILD, make_app, codec()).unwrap();
    assert!(replay.is_finished());
    assert_eq!(replay.model().text, "first");
}

#[test]
fn command_only_divergence_and_codec_failure_are_distinct() {
    let app = make_app(b"").unwrap();
    let mut recorder =
        Recorder::new(app, BUILD, vec![], codec(), RecordingLimits::default()).unwrap();
    recorder
        .start(
            &TerminalCapabilities::conservative(1),
            (8, 2),
            Duration::ZERO,
        )
        .unwrap();
    recorder
        .handle(TestDoubleBackend::key('c'), Duration::ZERO)
        .unwrap();
    let saved = recorder.finish().unwrap();
    let result = saved.replay(
        BUILD,
        |_| {
            Ok(App::new(Log {
                changed: true,
                ..Log::default()
            })
            .with_theme(Theme::dark().named("fixture")))
        },
        codec(),
    );
    assert!(matches!(
        result,
        Err(ReplayError::Divergence {
            step: 1,
            event: "key",
            cell: None,
            ..
        })
    ));

    let mut app = make_app(b"").unwrap();
    let sender = app.enable_ingress(1, 16, String::len).unwrap();
    let invalid = MessageCodec::new(|_| Err("codec failed".into()), |_| Ok(String::new()));
    let mut recorder =
        Recorder::new(app, BUILD, vec![], invalid, RecordingLimits::default()).unwrap();
    recorder
        .start(
            &TerminalCapabilities::conservative(1),
            (8, 2),
            Duration::ZERO,
        )
        .unwrap();
    sender.try_send("text".into()).unwrap();
    recorder.handle_pending(Duration::ZERO).unwrap();
    assert_eq!(recorder.app().model().text, "text");
    assert_eq!(
        recorder.finish().unwrap_err(),
        ReplayError::Invalid("codec failed".into())
    );
}

#[test]
fn actual_driver_records_quit_and_ignored_events() {
    let mut profile = TestDoubleBackend::full_profile();
    profile.input.bracketed_paste = true;
    let mut backend = TestDoubleBackend::with_size(profile, 20, 3);
    backend.script_all(vec![
        TestDoubleBackend::key('x'),
        InputEvent::Paste("界".into()),
        InputEvent::Key(KeyEvent::decode_legacy_byte(3).unwrap()),
    ]);
    backend.fail_poll_when_exhausted();
    let recorder = Recorder::new(
        make_app(b"").unwrap(),
        BUILD,
        vec![],
        codec(),
        RecordingLimits::default(),
    )
    .unwrap();
    let saved = run_with(&mut backend, recorder).unwrap().finish().unwrap();
    assert_eq!(saved.steps(), 4);
    assert!(!backend.is_entered());
    assert_eq!(
        saved.replay(BUILD, make_app, codec()).unwrap().model().text,
        "界"
    );
}
