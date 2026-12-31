//! Offline agent chat. Run with --headless for a deterministic keyboard script.
//! The simulated tool only returns an in-memory patch.

#[cfg(feature = "recording")]
#[path = "agent_chat/recording.rs"]
mod recording;
#[path = "agent_chat/screen.rs"]
mod screen;

use std::collections::VecDeque;
use std::io;
#[cfg(feature = "crossterm")]
use std::io::IsTerminal;
use std::time::Duration;

use jilva::{
    AgentCard, App, Approval, Context, Decision, Driven, Effects, Event, InputEvent, KeyEvent,
    Model, Outcome, OutputCommand, Prompt, PromptAction, Reply, SpecialKey, TestDoubleBackend,
    Transcript, View, write_plain,
};

const ROWS: u16 = 8;
const HISTORY_LIMIT: usize = 128;
const CHUNKS: &[&str] = &[
    "# Greet",
    "ing\nI’ll prepare ",
    "a personal greeting ",
    "for greeting.txt.\n",
    "- Format the message in Rust.\n",
    "- Preview the change before keeping it.",
];

#[derive(Default)]
enum Phase {
    #[default]
    Editing,
    Streaming {
        reply: Reply,
        next: usize,
    },
    Code(AgentCard),
    Approval(Approval),
    Preview(AgentCard),
}

#[derive(Default)]
struct Chat {
    prompt: Prompt,
    phase: Phase,
    rejected: bool,
    inline: bool,
    light: bool,
    history: VecDeque<AgentCard>,
    scroll: usize,
    name: String,
    file: String,
}

impl Chat {
    fn new(inline: bool) -> Self {
        Self {
            inline,
            file: "Hello!".into(),
            ..Self::default()
        }
    }

    fn record(&mut self, card: AgentCard, effects: &mut Effects) {
        if self.inline {
            effects.commit(&card.plain_text());
        } else {
            self.history.push_back(card);
            if self.history.len() > HISTORY_LIMIT {
                self.history.pop_front();
            }
            self.scroll = 0;
        }
    }

    fn status(&mut self, text: &str, effects: &mut Effects) {
        if self.inline {
            effects.commit(text);
        } else {
            self.record(AgentCard::markdown(&format!("> {text}")), effects);
        }
    }

    fn greeting(&self) -> String {
        format!("Hello, {}!", self.name)
    }

    fn patch(&self) -> String {
        format!(
            "--- greeting.txt\n+++ greeting.txt\n@@ -1 +1 @@\n-{}\n+{}",
            self.file,
            self.greeting()
        )
    }

    fn tool() -> AgentCard {
        AgentCard::tool("preview_patch", "greeting.txt · simulated")
    }

    fn advance(&mut self, now: Duration, effects: &mut Effects) -> jilva::Result<Outcome> {
        let (phase, delay) = match std::mem::take(&mut self.phase) {
            Phase::Streaming { mut reply, next } if next < CHUNKS.len() => {
                if !reply.push(CHUNKS[next]) {
                    return Err(jilva::Error::Callback("reply too long".into()));
                }
                (
                    Phase::Streaming {
                        reply,
                        next: next + 1,
                    },
                    260,
                )
            }
            Phase::Streaming { reply, .. } => {
                self.record(AgentCard::markdown(reply.text()), effects);
                let source = format!(
                    "let name = {:?};\nprintln!(\"Hello, {{name}}!\");",
                    self.name
                );
                let code = AgentCard::code("Rust", &source);
                (Phase::Code(code), 1100)
            }
            Phase::Code(code) => {
                self.record(code, effects);
                if self.inline {
                    self.record(Self::tool(), effects);
                }
                self.phase = Phase::Approval(Approval::new("Preview the change to greeting.txt?"));
                return Ok(Outcome::layout());
            }
            phase => {
                self.phase = phase;
                return Ok(Outcome::Ignored);
            }
        };
        self.phase = phase;
        effects.wake_at(now.saturating_add(Duration::from_millis(delay)));
        Ok(Outcome::layout())
    }
}

impl Model for Chat {
    type Message = ();

    fn update(&mut self, event: Event, effects: &mut Effects) -> jilva::Result<Outcome> {
        if let Event::Wakeup(now) = event {
            return self.advance(now, effects);
        }
        if let Some(key) = event.key() {
            if key.is_ctrl("t") {
                self.light = !self.light;
                effects.set_theme(screen::theme(self.light));
                return Ok(Outcome::repaint());
            }
            if !self.inline
                && (key.is_special(SpecialKey::PageUp) || key.is_special(SpecialKey::PageDown))
            {
                self.scroll = if key.is_special(SpecialKey::PageUp) {
                    (self.scroll + 1).min(self.history.len().saturating_sub(1))
                } else {
                    self.scroll.saturating_sub(1)
                };
                return Ok(Outcome::repaint());
            }
        }
        match &self.phase {
            Phase::Editing => {
                let action = self
                    .prompt
                    .handle(&event, self.composer_width(effects.size()));
                if action == PromptAction::Ignored {
                    return Ok(Outcome::Ignored);
                }
                self.rejected = action == PromptAction::Rejected;
                if let PromptAction::Submitted(text) = action {
                    if text.trim().is_empty() {
                        self.rejected = true;
                    } else {
                        let mut words = text.split_whitespace();
                        self.name = match (words.next(), words.next()) {
                            (Some(verb), Some(name))
                                if verb.eq_ignore_ascii_case("greet")
                                    && name.chars().count() <= 24 =>
                            {
                                name
                            }
                            _ => "friend",
                        }
                        .to_owned();
                        if self.inline {
                            effects.commit(&format!("> {text}"));
                        } else {
                            self.record(AgentCard::message("You", &text), effects);
                        }
                        self.phase = Phase::Streaming {
                            reply: Reply::new(4096),
                            next: 0,
                        };
                        effects.wake_at(Duration::ZERO);
                    }
                }
            }
            Phase::Approval(approval) => {
                let Some(decision) = approval.handle(&event) else {
                    return Ok(Outcome::Ignored);
                };
                if !self.inline {
                    self.record(Self::tool(), effects);
                }
                match decision {
                    Decision::Decline => {
                        self.status("Declined", effects);
                        self.phase = Phase::Editing;
                    }
                    Decision::Approve => {
                        self.status("Approved", effects);
                        self.phase = Phase::Preview(AgentCard::diff(&self.patch()));
                    }
                }
            }
            Phase::Preview(diff)
                if event
                    .key()
                    .is_some_and(|key| key.is_special(SpecialKey::Enter)) =>
            {
                self.record(diff.clone(), effects);
                self.file = self.greeting();
                self.phase = Phase::Editing;
            }
            _ if event
                .key()
                .is_some_and(|key| key.is_special(SpecialKey::Escape)) =>
            {
                effects.cancel_wakeup();
                self.status("Cancelled", effects);
                self.phase = Phase::Editing;
            }
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::layout())
    }

    fn view(&self, cx: &Context) -> jilva::Result<View> {
        Ok(self.screen(cx))
    }
}

// Drive the same model, key handling and deadlines without a terminal or sleep.
struct Script<D = App<Chat>> {
    app: D,
    now: Duration,
    transcript: Transcript,
}

impl Script {
    fn new() -> jilva::Result<Self> {
        Self::with_mode(true, (64, ROWS))
    }

    fn with_mode(inline: bool, size: (u16, u16)) -> jilva::Result<Self> {
        let app = App::new(Chat::new(inline)).with_theme(screen::theme(false));
        Self::start(app, inline, size)
    }

    fn run(approve: bool) -> jilva::Result<Transcript> {
        let mut script = Self::new()?;
        script.play(approve)?;
        Ok(script.transcript)
    }
}

impl<D: Driven> Script<D> {
    fn start(mut app: D, inline: bool, size: (u16, u16)) -> jilva::Result<Self> {
        let mut profile = TestDoubleBackend::full_profile();
        profile.screen = jilva::ScreenProfile::new(!inline, true)
            .with_size(size.0, size.1)
            .expect("positive script dimensions");
        app.start(&profile, size, Duration::ZERO)?;
        Ok(Self {
            app,
            now: Duration::ZERO,
            transcript: Transcript::default(),
        })
    }

    fn record(&mut self, commands: Vec<OutputCommand>) {
        for command in commands {
            if let OutputCommand::CommitLine { text } = command {
                self.transcript.append(&text);
                self.transcript.append("\n");
            }
        }
    }

    fn input(&mut self, input: InputEvent) -> jilva::Result<()> {
        let frame = self.app.handle(input, self.now)?;
        self.record(frame);
        Ok(())
    }

    fn submit(&mut self) -> jilva::Result<()> {
        self.input(InputEvent::Paste("Greet Ada".into()))?;
        self.input(InputEvent::Key(
            KeyEvent::decode_legacy_byte(19).expect("Ctrl+S"),
        ))
    }

    fn drain(&mut self) -> jilva::Result<()> {
        while let Some(wait) = self.app.poll_timeout(self.now) {
            self.now = self.now.saturating_add(wait);
            let frame = self.app.handle_pending(self.now)?;
            self.record(frame);
        }
        Ok(())
    }

    fn play(&mut self, approve: bool) -> jilva::Result<()> {
        self.submit()?;
        self.drain()?;
        if approve {
            self.input(TestDoubleBackend::key('y'))?;
            self.input(TestDoubleBackend::enter_key())?;
        }
        Ok(())
    }
}

#[cfg(feature = "crossterm")]
fn interactive<D: Driven>(app: D, inline: bool) -> jilva::Result<D> {
    if inline {
        return jilva::run_inline(app, ROWS);
    }
    let mut backend = jilva::CrosstermBackend::with_options(jilva::BackendOptions {
        bracketed_paste: true,
        ..Default::default()
    });
    jilva::run_with(&mut backend, app)
}

fn main() -> jilva::Result<()> {
    let args: Vec<_> = std::env::args_os().skip(1).collect();
    let headless = args.iter().any(|arg| arg == "--headless");
    let inline = args.iter().any(|arg| arg == "--inline");
    #[cfg(feature = "recording")]
    if recording::command(&args, headless, inline)? {
        return Ok(());
    }
    #[cfg(not(feature = "recording"))]
    if args
        .iter()
        .any(|arg| arg == "--record" || arg == "--replay")
    {
        return Err(jilva::Error::Callback(
            "enable the recording feature for --record or --replay".into(),
        ));
    }
    #[cfg(feature = "crossterm")]
    if !headless && io::stdout().is_terminal() {
        interactive(
            App::new(Chat::new(inline)).with_theme(screen::theme(false)),
            inline,
        )?;
        return Ok(());
    }
    #[cfg(not(feature = "crossterm"))]
    let _ = inline;
    let transcript = Script::run(headless)?;
    write_plain(&mut io::stdout().lock(), &transcript)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(script: &Script, size: (u16, u16)) -> jilva::Buffer {
        let caps = TestDoubleBackend::full_profile();
        let cx = Context::new(size, caps, script.now).with_theme(script.app.theme().clone());
        let mut renderer = jilva::Renderer::new(size.0, size.1);
        let _ = renderer.render(&script.app.model().view(&cx).unwrap(), &caps);
        renderer.front_buffer().clone()
    }

    #[test]
    fn full_screen_preserves_cards_and_shows_one_approval() {
        let size = (196, 52);
        let mut script = Script::with_mode(false, size).unwrap();
        let start = frame(&script, size).text_rows().join("\n");
        assert!(start.contains("Ask for a greeting"));
        assert!(start.contains("Ctrl+S Send"));
        script.submit().unwrap();
        script.drain().unwrap();
        let screen = frame(&script, size);
        let text = screen.text_rows().join("\n");
        assert!(text.contains("Greet Ada"));
        assert!(text.contains("Code · Rust"));
        assert_eq!(text.matches("preview_patch").count(), 1);
        assert!(text.contains("Preview") && text.contains("Decline"));
        assert_eq!(script.transcript.byte_len(), 0);
        script.input(TestDoubleBackend::key('y')).unwrap();
        let preview = frame(&script, size).text_rows().join("\n");
        assert!(preview.contains("+Hello, Ada!"));
        assert_eq!(script.app.model().file, "Hello!");
        script.input(TestDoubleBackend::enter_key()).unwrap();
        assert_eq!(script.app.model().file, "Hello, Ada!");
        assert!(
            frame(&script, size)
                .text_rows()
                .join("\n")
                .contains("Message")
        );
    }

    #[test]
    fn inline_request_is_printed_once_above_the_approval() {
        let mut script = Script::new().unwrap();
        script.submit().unwrap();
        script.drain().unwrap();
        let live = frame(&script, (64, ROWS)).text_rows().join("\n");
        assert!(live.contains("Approval"));
        assert!(!live.contains("preview_patch"));
        assert_eq!(
            script
                .transcript
                .lines()
                .filter(|line| line.contains("preview_patch"))
                .count(),
            1
        );
    }

    #[test]
    fn theme_switch_and_chat_history_preserve_the_draft() {
        let size = (100, 26);
        let mut script = Script::with_mode(false, size).unwrap();
        script.submit().unwrap();
        script.drain().unwrap();
        script.input(TestDoubleBackend::enter_key()).unwrap();
        script.input(InputEvent::Paste("Greet Lin".into())).unwrap();
        let before = frame(&script, size);
        script
            .input(InputEvent::Key(KeyEvent::decode_legacy_byte(20).unwrap()))
            .unwrap();
        let after = frame(&script, size);
        assert_ne!(
            before.get(0, 0).unwrap().attrs(),
            after.get(0, 0).unwrap().attrs()
        );
        assert_eq!(before.text_rows(), after.text_rows());
        for key in [SpecialKey::PageUp, SpecialKey::PageDown] {
            script
                .input(InputEvent::Key(KeyEvent::special(
                    key,
                    jilva::KeyModifiers::NONE,
                    jilva::KeyEncoding::Legacy,
                )))
                .unwrap();
            assert_eq!(script.app.model().prompt.text(), "Greet Lin");
        }
        assert_eq!(script.app.model().scroll, 0);
    }

    #[test]
    fn narrow_layout_keeps_actions_visible_through_resize() {
        let mut script = Script::with_mode(false, (80, 24)).unwrap();
        script.submit().unwrap();
        script.drain().unwrap();
        for (cols, rows) in [(36, 12), (24, 6), (12, 2), (1, 1)] {
            script.input(InputEvent::Resize { cols, rows }).unwrap();
            let text = frame(&script, (cols, rows)).text_rows().join("\n");
            assert!(text.contains(['Y', 'y']));
            assert!(matches!(script.app.model().phase, Phase::Approval(_)));
        }
    }

    #[test]
    fn headless_script_only_previews_after_approval() {
        let pending = Script::run(false).unwrap();
        let approved = Script::run(true).unwrap();
        let before = pending.lines().collect::<Vec<_>>().join("\n");
        assert_eq!(
            before,
            "> Greet Ada\nGreeting\nI’ll prepare a personal greeting for greeting.txt.\n• Format the message in Rust.\n• Preview the change before keeping it.\nCode · Rust\nlet name = \"Ada\";\nprintln!(\"Hello, {name}!\");\nTool · preview_patch\ngreeting.txt · simulated\n"
        );
        assert_eq!(
            approved.lines().collect::<Vec<_>>().join("\n"),
            format!(
                "{before}Approved\nDiff\n--- greeting.txt\n+++ greeting.txt\n@@ -1 +1 @@\n-Hello!\n+Hello, Ada!\n"
            )
        );
    }

    #[test]
    fn resize_paste_and_decline_while_awaiting_approval() {
        let mut script = Script::new().unwrap();
        script.submit().unwrap();
        script.drain().unwrap();
        script
            .input(InputEvent::Resize { cols: 12, rows: 2 })
            .unwrap();
        script.input(InputEvent::Paste("y".into())).unwrap();
        assert!(matches!(script.app.model().phase, Phase::Approval(_)));
        assert!(script.app.model().prompt.text().is_empty());
        script.input(TestDoubleBackend::enter_key()).unwrap();
        assert!(matches!(script.app.model().phase, Phase::Editing));
        assert_eq!(script.app.next_wakeup(), None);
        assert!(
            script
                .transcript
                .lines()
                .collect::<Vec<_>>()
                .ends_with(&["Declined", ""])
        );
    }

    #[test]
    fn diff_waits_for_enter_and_cancel_discards_the_preview() {
        let mut script = Script::new().unwrap();
        script.submit().unwrap();
        script.drain().unwrap();
        script.input(TestDoubleBackend::key('y')).unwrap();
        assert!(matches!(script.app.model().phase, Phase::Preview(_)));
        assert_eq!(script.app.next_wakeup(), None);
        script
            .input(InputEvent::Key(KeyEvent::decode_legacy_byte(27).unwrap()))
            .unwrap();
        assert!(matches!(script.app.model().phase, Phase::Editing));
        assert!(!script.transcript.lines().any(|line| line == "Diff"));
    }

    #[test]
    fn cancellation_stops_the_stream_and_allows_another_turn() {
        let mut script = Script::new().unwrap();
        script.submit().unwrap();
        let frame = script.app.handle_pending(Duration::ZERO).unwrap();
        script.record(frame);
        assert!(script.app.next_wakeup().is_some());
        script
            .input(InputEvent::Key(KeyEvent::decode_legacy_byte(27).unwrap()))
            .unwrap();
        assert_eq!(script.app.next_wakeup(), None);
        assert_eq!(
            script.transcript.lines().collect::<Vec<_>>(),
            ["> Greet Ada", "Cancelled", ""]
        );
        script.submit().unwrap();
        script.drain().unwrap();
        assert!(matches!(script.app.model().phase, Phase::Approval(_)));
        script
            .input(InputEvent::Key(KeyEvent::decode_legacy_byte(3).unwrap()))
            .unwrap();
        assert!(script.app.is_finished());
    }
}
