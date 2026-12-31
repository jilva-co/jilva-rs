//! External messages and scheduled updates through the public facade.

use std::time::Duration;

use jilva::{
    App, Context, Driven, Easing, Effects, Error, Event, InputEvent, Model, Outcome, OutputCommand,
    TerminalCapabilities, TestDoubleBackend, Transition, TrySendError, View, run_with,
};

#[derive(Default)]
struct Stream {
    text: String,
    events: Vec<String>,
    paints: std::cell::Cell<usize>,
}

impl Model for Stream {
    type Message = String;

    fn update(
        &mut self,
        event: Event<String>,
        effects: &mut Effects<String>,
    ) -> jilva::Result<Outcome> {
        match event {
            Event::Message(text) => {
                if text == "error" {
                    effects.wake_at(Duration::ZERO);
                    return Err(Error::Callback(text));
                }
                if text == "quit" {
                    effects.quit();
                    return Ok(Outcome::unchanged());
                }
                if text == "chain" {
                    effects.wake_at(Duration::from_secs(1));
                    effects.send("!".into());
                }
                self.events.push(text.clone());
                self.text.push_str(&text);
            }
            Event::Wakeup(now) => self.events.push(format!("wake:{}", now.as_millis())),
            Event::Resize { cols, rows } => self.events.push(format!("{cols}x{rows}")),
            Event::Key(key) if key.is_text("q") => effects.quit(),
            Event::Key(key) if key.is_text("c") => effects.cancel_wakeup(),
            Event::Key(key) if key.is_text("s") => {
                effects.wake_at(Duration::from_millis(30));
                effects.wake_at(Duration::from_millis(20));
            }
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::repaint())
    }

    fn view(&self, _: &Context) -> jilva::Result<View> {
        self.paints.set(self.paints.get() + 1);
        Ok(View::text(&self.text))
    }
}

fn start<M: Model>(app: &mut App<M>) {
    app.start(
        &TerminalCapabilities::conservative(1),
        (80, 2),
        Duration::ZERO,
    )
    .unwrap();
}

#[test]
fn count_and_byte_limits_are_shared_and_capacity_returns_on_drain() {
    let mut app = App::new(Stream::default());
    assert!(app.enable_ingress(0, 1, String::len).is_err());
    assert!(app.enable_ingress(1, 0, String::len).is_err());
    let sender = app.enable_ingress(2, 4, String::len).unwrap();
    assert!(app.enable_ingress(1, 1, String::len).is_err());
    assert!(app.handle_pending(Duration::ZERO).is_err());
    let other = sender.clone();
    sender.try_send("日".into()).unwrap();
    assert_eq!(
        other.try_send("ab".into()),
        Err(TrySendError::Full("ab".into()))
    );
    other.try_send("a".into()).unwrap();
    assert_eq!(
        sender.try_send(String::new()),
        Err(TrySendError::Full(String::new()))
    );
    start(&mut app);
    assert_eq!(app.poll_timeout(Duration::ZERO), Some(Duration::ZERO));
    app.handle_pending(Duration::ZERO).unwrap();
    assert_eq!(app.model().text, "日a");
    assert_eq!(app.model().paints.get(), 2);
    assert_eq!(
        app.poll_timeout(Duration::ZERO),
        Some(Duration::from_millis(10))
    );
    sender.try_send("abcd".into()).unwrap();
    app.handle_pending(Duration::ZERO).unwrap();
    assert_eq!(app.model().text, "日aabcd");
    drop(app);
    assert_eq!(
        other.try_send("end".into()),
        Err(TrySendError::Disconnected("end".into()))
    );
}

#[test]
fn byte_accounting_rejects_overflow_and_never_wraps() {
    let mut app = App::new(Stream::default());
    let sender = app.enable_ingress(3, usize::MAX, |_| usize::MAX).unwrap();
    sender.try_send("a".into()).unwrap();
    assert_eq!(
        sender.try_send("b".into()),
        Err(TrySendError::Full("b".into()))
    );
    start(&mut app);
    app.handle_pending(Duration::ZERO).unwrap();
    sender.try_send("b".into()).unwrap();
}

#[test]
fn concurrent_producers_share_capacity_and_preserve_each_workers_order() {
    let mut app = App::new(Stream::default());
    let sender = app.enable_ingress(64, 192, String::len).unwrap();
    let workers: Vec<_> = ['a', 'b', 'c', 'd']
        .into_iter()
        .map(|label| {
            let sender = sender.clone();
            std::thread::spawn(move || {
                for index in 0..16 {
                    sender.try_send(format!("{label}{index:02}")).unwrap();
                }
            })
        })
        .collect();
    for worker in workers {
        worker.join().unwrap();
    }
    start(&mut app);
    app.handle_pending(Duration::ZERO).unwrap();
    assert_eq!(app.model().events.len(), 64);
    for label in ['a', 'b', 'c', 'd'] {
        let mut expected = 0;
        for text in app
            .model()
            .events
            .iter()
            .filter(|text| text.starts_with(label))
        {
            assert_eq!(text, &format!("{label}{expected:02}"));
            expected += 1;
        }
        assert_eq!(expected, 16);
    }
}

#[test]
fn the_driver_interleaves_input_and_resize_between_coalesced_batches() {
    let limit = App::<Stream>::INGRESS_BATCH_LIMIT;
    let mut app = App::new(Stream::default()).with_wakeup(Duration::ZERO);
    let sender = app
        .enable_ingress(limit + 1, limit + 1, String::len)
        .unwrap();
    for _ in 0..limit {
        sender.try_send("a".into()).unwrap();
    }
    sender.try_send("b".into()).unwrap();
    let mut backend = TestDoubleBackend::default();
    backend.script_all(vec![
        TestDoubleBackend::key('?'),
        InputEvent::Resize { cols: 90, rows: 2 },
        TestDoubleBackend::key('q'),
    ]);
    backend.fail_poll_when_exhausted();
    let app = run_with(&mut backend, app).unwrap();
    assert!(app.model().events[0].starts_with("wake:"));
    assert_eq!(app.model().events[limit + 1], "90x2");
    assert_eq!(app.model().events[limit + 2], "b");
    assert_eq!(app.model().text, "a".repeat(limit) + "b");
    assert_eq!(backend.flush_count(), 4);
    assert!(!backend.is_entered());
    assert_eq!(
        sender.try_send("x".into()),
        Err(TrySendError::Disconnected("x".into()))
    );
}

#[test]
fn a_message_can_finish_the_app_without_any_terminal_input() {
    let mut app = App::new(Stream::default());
    let sender = app.enable_ingress(3, 16, String::len).unwrap();
    sender.try_send("a".into()).unwrap();
    sender.try_send("quit".into()).unwrap();
    sender.try_send("b".into()).unwrap();
    let mut backend = TestDoubleBackend::default();
    backend.fail_poll_when_exhausted();
    let app = run_with(&mut backend, app).unwrap();
    assert_eq!(app.model().text, "a");
    assert_eq!(backend.flush_count(), 1);
    assert!(!backend.is_entered());
}

#[test]
fn cancellation_disconnects_even_when_full_and_clears_the_deadline() {
    let mut app = App::new(Stream::default()).with_wakeup(Duration::ZERO);
    let sender = app.enable_ingress(1, 1, String::len).unwrap();
    sender.try_send("x".into()).unwrap();
    start(&mut app);
    sender.cancel();
    sender.cancel();
    assert_eq!(
        sender.try_send("y".into()),
        Err(TrySendError::Disconnected("y".into()))
    );
    assert!(app.handle_pending(Duration::ZERO).unwrap().is_empty());
    assert!(app.is_finished());
    assert!(app.model().events.is_empty());
    assert_eq!(app.next_wakeup(), None);
    assert!(app.handle_pending(Duration::ZERO).is_err());
}

#[test]
fn cancelled_work_preempts_input_and_restores_the_session() {
    let mut app = App::new(Stream::default());
    let sender = app.enable_ingress(1, 1, String::len).unwrap();
    sender.cancel();
    let mut backend = TestDoubleBackend::default();
    backend.script(InputEvent::Resize { cols: 90, rows: 2 });
    backend.fail_poll_when_exhausted();
    let app = run_with(&mut backend, app).unwrap();
    assert!(app.is_finished());
    assert!(app.model().events.is_empty());
    assert!(!backend.is_entered());
}

#[test]
fn failed_batch_neither_paints_nor_leaks_a_pending_deadline() {
    let mut app = App::new(Stream::default());
    let sender = app.enable_ingress(4, 32, String::len).unwrap();
    start(&mut app);
    sender.try_send("chain".into()).unwrap();
    sender.try_send("error".into()).unwrap();
    assert!(matches!(
        app.handle_pending(Duration::ZERO),
        Err(Error::Callback(_))
    ));
    assert_eq!(app.model().text, "chain!");
    assert_eq!(app.model().paints.get(), 1);
    assert_eq!(app.next_wakeup(), None);
    sender.try_send("next".into()).unwrap();
    app.handle_pending(Duration::ZERO).unwrap();
    assert_eq!(app.next_wakeup(), None);
    assert_eq!(app.model().text, "chain!next");
}

#[test]
fn an_error_from_external_work_restores_the_terminal_and_disconnects() {
    let mut app = App::new(Stream::default());
    let sender = app.enable_ingress(1, 10, String::len).unwrap();
    sender.try_send("error".into()).unwrap();
    let mut backend = TestDoubleBackend::default();
    backend.fail_poll_when_exhausted();
    assert!(matches!(
        run_with(&mut backend, app),
        Err(Error::Callback(_))
    ));
    assert!(!backend.is_entered());
    assert_eq!(backend.flush_count(), 1);
    assert_eq!(
        sender.try_send("a".into()),
        Err(TrySendError::Disconnected("a".into()))
    );
}

#[test]
fn one_shot_deadlines_can_be_replaced_cancelled_and_delivered_late() {
    let mut app = App::new(Stream::default());
    start(&mut app);
    app.handle(TestDoubleBackend::key('s'), Duration::ZERO)
        .unwrap();
    assert_eq!(
        app.poll_timeout(Duration::from_millis(5)),
        Some(Duration::from_millis(15))
    );
    app.handle(TestDoubleBackend::key('c'), Duration::from_millis(10))
        .unwrap();
    assert_eq!(app.poll_timeout(Duration::from_millis(20)), None);
    app.handle(TestDoubleBackend::key('s'), Duration::from_millis(10))
        .unwrap();
    assert!(
        app.handle_pending(Duration::from_millis(19))
            .unwrap()
            .is_empty()
    );
    app.handle_pending(Duration::from_millis(25)).unwrap();
    app.handle_pending(Duration::from_millis(30)).unwrap();
    assert_eq!(app.model().events, ["wake:25"]);
    assert_eq!(app.next_wakeup(), None);
}

struct Animation {
    transition: Transition<i32>,
    samples: Vec<Duration>,
}

impl Model for Animation {
    type Message = ();

    fn update(&mut self, event: Event, effects: &mut Effects) -> jilva::Result<Outcome> {
        let Event::Wakeup(now) = event else {
            return Ok(Outcome::Ignored);
        };
        self.samples.push(now);
        if !self.transition.is_finished(now) {
            effects.wake_at(now + Duration::from_millis(10));
        }
        Ok(Outcome::repaint())
    }

    fn view(&self, cx: &Context) -> jilva::Result<View> {
        Ok(View::text(&self.transition.value_at(cx.now()).to_string()))
    }
}

#[test]
fn fake_clock_advances_animation_without_input_then_stops_waking() {
    fn script() -> Vec<Vec<OutputCommand>> {
        let transition = Transition::new(
            0,
            4,
            Duration::ZERO,
            Duration::from_millis(40),
            Easing::Linear,
        );
        let mut app = App::new(Animation {
            transition,
            samples: Vec::new(),
        })
        .with_wakeup(Duration::from_millis(10));
        start(&mut app);
        let mut frames = Vec::new();
        for tick in 1..=4 {
            let now = Duration::from_millis(tick * 10);
            assert!(
                app.handle_pending(now - Duration::from_millis(1))
                    .unwrap()
                    .is_empty()
            );
            assert_eq!(app.poll_timeout(now), Some(Duration::ZERO));
            let frame = app.handle_pending(now).unwrap();
            assert!(frame.contains(&OutputCommand::print_segment(tick.to_string())));
            frames.push(frame);
        }
        assert_eq!(app.model().samples.len(), 4);
        assert_eq!(app.poll_timeout(Duration::MAX), None);
        assert!(app.handle_pending(Duration::MAX).unwrap().is_empty());
        assert_eq!(app.model().samples.len(), 4);
        frames
    }
    assert_eq!(script(), script());
}
