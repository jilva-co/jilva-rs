//! Offline streaming transcript and multiline prompt.
//! Run interactively with the default feature or use --headless for CI.

use jilva::{
    App, Constraint, Context, Effects, Event, KeyEncoding, KeyEvent, KeyModifiers, Model, Outcome,
    Prompt, PromptAction, SemanticToken, SpecialKey, TestDoubleBackend, Transcript, View, run_with,
};

#[derive(Default)]
struct Chat {
    transcript: Transcript,
    prompt: Prompt,
    rejected: bool,
}

impl Chat {
    fn regions(&self, (width, height): (u16, u16)) -> (u16, u16, u16) {
        let footer = u16::from(height >= 3);
        let available = height - footer;
        let prompt = self
            .prompt
            .height(width)
            .min(usize::from(available.div_ceil(2))) as u16;
        (available - prompt, prompt, footer)
    }
}

impl Model for Chat {
    type Message = String;

    fn update(
        &mut self,
        event: Event<String>,
        effects: &mut Effects<String>,
    ) -> jilva::Result<Outcome> {
        let (width, _) = effects.size();
        match &event {
            Event::Message(chunk) => {
                self.transcript.append(chunk);
                return Ok(Outcome::repaint());
            }
            Event::Key(key)
                if key.is_special(SpecialKey::PageUp) || key.is_special(SpecialKey::PageDown) =>
            {
                let height = self.regions(effects.size()).0;
                let step = isize::try_from(height.saturating_sub(1).max(1)).unwrap_or(isize::MAX);
                let delta = if key.is_special(SpecialKey::PageUp) {
                    -step
                } else {
                    step
                };
                self.transcript.scroll(width, height, delta);
                return Ok(Outcome::repaint());
            }
            _ => {}
        }
        let action = self.prompt.handle(&event, width);
        if action == PromptAction::Ignored {
            return Ok(Outcome::Ignored);
        }
        self.rejected = action == PromptAction::Rejected;
        if let PromptAction::Submitted(text) = action {
            self.transcript.append("\n> ");
            self.transcript.append(&text);
            self.transcript.follow_tail();
        }
        Ok(Outcome::layout())
    }

    fn view(&self, cx: &Context) -> jilva::Result<View> {
        let (width, _) = cx.size();
        let (transcript, prompt, footer) = self.regions(cx.size());
        let hint = if self.rejected {
            "Edit rejected · check size and control characters"
        } else if self.transcript.is_following() {
            "Ctrl+S send · PgUp history · Ctrl+C quit"
        } else {
            "Scrolled back · PgDn for latest · Ctrl+C quit"
        };
        Ok(View::column([
            (
                Constraint::Length(transcript),
                self.transcript.view(cx, width, transcript),
            ),
            (
                Constraint::Length(prompt),
                self.prompt.view(cx, width, prompt),
            ),
            (
                Constraint::Length(footer),
                View::styled_text(hint, cx.style(SemanticToken::Muted)),
            ),
        ]))
    }
}

fn app() -> jilva::Result<App<Chat>> {
    let mut app = App::new(Chat::default());
    let sender = app.enable_ingress(8, 1024, String::len)?;
    for chunk in [
        "Streaming transcript\n",
        "Type a multiline ",
        "prompt.\n",
        "Enter adds a line. Ctrl+P/N recall drafts.",
    ] {
        sender
            .try_send(chunk.to_owned())
            .map_err(|error| jilva::Error::Callback(format!("demo input: {error:?}")))?;
    }
    Ok(app)
}

fn headless() -> jilva::Result<()> {
    let mut profile = TestDoubleBackend::full_profile();
    profile.input.bracketed_paste = true;
    let mut backend = TestDoubleBackend::with_size(profile, 32, 6);
    backend.script_all(vec![
        TestDoubleBackend::key('a'),
        TestDoubleBackend::enter_key(),
        jilva::InputEvent::Resize { cols: 14, rows: 5 },
        jilva::InputEvent::Key(KeyEvent::special(
            SpecialKey::PageUp,
            KeyModifiers::NONE,
            KeyEncoding::Legacy,
        )),
        jilva::InputEvent::Paste("日本語".into()),
        jilva::InputEvent::Key(
            KeyEvent::text("s", KeyModifiers::CTRL, KeyEncoding::Legacy).expect("printable key"),
        ),
        jilva::InputEvent::Key(KeyEvent::decode_legacy_byte(3).expect("Ctrl+C")),
    ]);
    backend.fail_poll_when_exhausted();
    let chat = run_with(&mut backend, app()?)?.into_model();
    assert!(!backend.bracketed_paste_active());
    assert!(chat.transcript.is_following());
    let text = chat.transcript.lines().collect::<Vec<_>>().join("\n");
    assert!(text.ends_with("\n> a\n日本語"));
    assert!(chat.prompt.text().is_empty());
    println!("{text}");
    Ok(())
}

#[test]
fn scripted_session() {
    headless().unwrap();
}

fn main() -> jilva::Result<()> {
    if std::env::args().any(|arg| arg == "--headless") {
        return headless();
    }
    #[cfg(feature = "crossterm")]
    {
        let mut backend = jilva::CrosstermBackend::with_options(jilva::BackendOptions {
            bracketed_paste: true,
            ..Default::default()
        });
        run_with(&mut backend, app()?)?;
        Ok(())
    }
    #[cfg(not(feature = "crossterm"))]
    headless()
}
