//! Offline agent chat. Run with --headless for a deterministic keyboard script.
//! The simulated tool only returns an in-memory patch.

use std::io;
#[cfg(feature = "crossterm")]
use std::io::IsTerminal;
use std::time::Duration;

use jilva::{
    AgentCard, App, Approval, Constraint, Context, Decision, Driven, Effects, Event, InputEvent,
    KeyEvent, Model, Outcome, OutputCommand, Prompt, PromptAction, Reply, SemanticToken,
    SpecialKey, TestDoubleBackend, Transcript, View, write_plain,
};

const ROWS: u16 = 7;
const CHUNKS: &[&str] = &[
    "# Greet",
    "ing\n- Start with ",
    "a name.\n",
    "- Keep the default ",
    "for empty input.\n",
    "> The preview runs offline.",
];
const PATCH: &str = "--- greeting.txt\n+++ greeting.txt\n@@ -1 +1 @@\n-Hello!\n+Hello, Ada!";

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
}

impl Chat {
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
                effects.commit(&AgentCard::markdown(reply.text()).plain_text());
                let code =
                    AgentCard::code("Rust", "let name = \"Ada\";\nprintln!(\"Hello, {name}!\");");
                (Phase::Code(code), 1100)
            }
            Phase::Code(code) => {
                effects.commit(&code.plain_text());
                effects.commit(&Self::tool().plain_text());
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
        match &self.phase {
            Phase::Editing => {
                let action = self.prompt.handle(&event, effects.size().0);
                if action == PromptAction::Ignored {
                    return Ok(Outcome::Ignored);
                }
                self.rejected = action == PromptAction::Rejected;
                if let PromptAction::Submitted(text) = action {
                    if text.trim().is_empty() {
                        self.rejected = true;
                    } else {
                        effects.commit(&format!("> {text}"));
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
                match decision {
                    Decision::Decline => {
                        effects.commit("Declined");
                        self.phase = Phase::Editing;
                    }
                    Decision::Approve => {
                        effects.commit("Approved");
                        self.phase = Phase::Preview(AgentCard::diff(PATCH));
                    }
                }
            }
            Phase::Preview(diff)
                if event
                    .key()
                    .is_some_and(|key| key.is_special(SpecialKey::Enter)) =>
            {
                effects.commit(&diff.plain_text());
                self.phase = Phase::Editing;
            }
            _ if event
                .key()
                .is_some_and(|key| key.is_special(SpecialKey::Escape)) =>
            {
                effects.cancel_wakeup();
                effects.commit("Cancelled");
                self.phase = Phase::Editing;
            }
            _ => return Ok(Outcome::Ignored),
        }
        Ok(Outcome::layout())
    }

    fn view(&self, cx: &Context) -> jilva::Result<View> {
        let (width, height) = cx.size();
        let (body, hint) = match &self.phase {
            Phase::Editing => {
                let hint = if self.rejected {
                    "Enter a valid request · Ctrl+S send · Ctrl+C quit"
                } else if width < 32 {
                    "Ctrl+S send · Ctrl+C quit"
                } else {
                    "Ask for a greeting · Ctrl+S send · Ctrl+C quit"
                };
                (
                    self.prompt.view(cx, width, height.saturating_sub(1).max(1)),
                    hint,
                )
            }
            Phase::Streaming { reply, .. } => (
                AgentCard::markdown(reply.text()).view(cx),
                "Esc cancel · Ctrl+C quit",
            ),
            Phase::Code(card) => (card.view(cx), "Esc cancel · Ctrl+C quit"),
            Phase::Preview(card) => (card.view(cx), "Enter keep · Esc cancel · Ctrl+C quit"),
            Phase::Approval(approval) if height >= 5 && width >= 32 => (
                View::column([
                    (Constraint::Length(2), approval.view(cx)),
                    (Constraint::Fill(1), Self::tool().view(cx)),
                ]),
                "Ctrl+C quit",
            ),
            Phase::Approval(approval) => (approval.view(cx), "Ctrl+C quit"),
        };
        if height == 1 && !matches!(self.phase, Phase::Editing | Phase::Approval(_)) {
            return Ok(View::styled_text(hint, cx.style(SemanticToken::Muted)));
        }
        Ok(View::column([
            (Constraint::Fill(1), body),
            (
                Constraint::Length(u16::from(height > 1)),
                View::styled_text(hint, cx.style(SemanticToken::Muted)),
            ),
        ]))
    }
}

// Drive the same model, key handling and deadlines without a terminal or sleep.
struct Script {
    app: App<Chat>,
    now: Duration,
    transcript: Transcript,
}

impl Script {
    fn new() -> jilva::Result<Self> {
        let mut app = App::new(Chat::default());
        let mut profile = TestDoubleBackend::full_profile();
        profile.screen = jilva::ScreenProfile::new(false, true)
            .with_size(64, ROWS)
            .expect("positive script dimensions");
        app.start(&profile, (64, ROWS), Duration::ZERO)?;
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
        while let Some(deadline) = self.app.next_wakeup() {
            self.now = self.now.max(deadline);
            let frame = self.app.handle_pending(self.now)?;
            self.record(frame);
        }
        Ok(())
    }

    fn run(approve: bool) -> jilva::Result<Transcript> {
        let mut script = Self::new()?;
        script.submit()?;
        script.drain()?;
        if approve {
            script.input(TestDoubleBackend::key('y'))?;
            script.input(TestDoubleBackend::enter_key())?;
        }
        Ok(script.transcript)
    }
}

fn main() -> jilva::Result<()> {
    let headless = std::env::args().any(|arg| arg == "--headless");
    #[cfg(feature = "crossterm")]
    if !headless && io::stdout().is_terminal() {
        jilva::run_inline(App::new(Chat::default()), ROWS)?;
        return Ok(());
    }
    let transcript = Script::run(headless)?;
    write_plain(&mut io::stdout().lock(), &transcript)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn headless_script_only_previews_after_approval() {
        let pending = Script::run(false).unwrap();
        let approved = Script::run(true).unwrap();
        let before = pending.lines().collect::<Vec<_>>().join("\n");
        assert_eq!(
            before,
            "> Greet Ada\nGreeting\n• Start with a name.\n• Keep the default for empty input.\n│ The preview runs offline.\nCode · Rust\nlet name = \"Ada\";\nprintln!(\"Hello, {name}!\");\nTool · preview_patch\ngreeting.txt · simulated\n"
        );
        assert_eq!(
            approved.lines().collect::<Vec<_>>().join("\n"),
            format!("{before}Approved\nDiff\n{PATCH}\n")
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
