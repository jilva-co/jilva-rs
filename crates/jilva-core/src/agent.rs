//! Streaming reply text, themed cards and keyboard approval for agent UIs.
//! Applications own the tool and decide what to do with a user's response.

use crate::{Context, Event, KeyEventKind, SemanticToken, Span, SpecialKey, View};

/// A bounded UTF-8 reply. Chunk boundaries have no formatting significance.
///
/// Keep the unfinished text in a live view and turn it into a card once the
/// producer finishes. A rejected chunk leaves the previous text intact.
#[derive(Debug, Clone)]
pub struct Reply {
    text: String,
    max_bytes: usize,
}

impl Reply {
    /// Starts an empty reply with a byte limit, including newlines.
    #[must_use]
    pub const fn new(max_bytes: usize) -> Self {
        Self {
            text: String::new(),
            max_bytes,
        }
    }

    /// Appends a chunk if it fits. Returns whether it was accepted.
    #[must_use]
    pub fn push(&mut self, chunk: &str) -> bool {
        if chunk.len() > self.max_bytes - self.text.len() {
            return false;
        }
        self.text.push_str(chunk);
        true
    }

    /// The exact accumulated text, including any incomplete markup.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }
}

/// A themed block with the same visible text for terminal and plain output.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AgentCard {
    lines: Vec<(SemanticToken, String)>,
}

fn clean(text: &str) -> String {
    text.chars().filter(|ch| !ch.is_control()).collect()
}

impl AgentCard {
    /// Supports headings with a single hash, dash lists and block quotes.
    /// Markers must start a line and be followed by a space. Other text
    /// remains literal. Line breaks and indentation are preserved.
    #[must_use]
    pub fn markdown(text: &str) -> Self {
        let lines = text
            .split('\n')
            .map(|line| {
                if let Some(title) = line.strip_prefix("# ") {
                    (SemanticToken::Accent, clean(title))
                } else if let Some(item) = line.strip_prefix("- ") {
                    (SemanticToken::Text, format!("• {}", clean(item)))
                } else if let Some(quote) = line.strip_prefix("> ") {
                    (SemanticToken::Muted, format!("│ {}", clean(quote)))
                } else {
                    (SemanticToken::Text, clean(line))
                }
            })
            .collect();
        Self { lines }
    }

    /// Shows a language label and literal source lines.
    #[must_use]
    pub fn code(language: &str, source: &str) -> Self {
        Self::labeled(
            SemanticToken::Info,
            format!("Code · {}", clean(language)),
            source,
        )
    }

    /// Shows a tool name and its proposed input or result. This is display
    /// data only. Constructing or rendering a card never runs a tool.
    #[must_use]
    pub fn tool(name: &str, detail: &str) -> Self {
        Self::labeled(
            SemanticToken::Warning,
            format!("Tool · {}", clean(name)),
            detail,
        )
    }

    fn labeled(role: SemanticToken, label: String, body: &str) -> Self {
        let mut lines = vec![(role, label)];
        lines.extend(
            body.split('\n')
                .map(|line| (SemanticToken::Text, clean(line))),
        );
        Self { lines }
    }

    /// Displays a unified diff. Signs stay visible in monochrome.
    #[must_use]
    pub fn diff(patch: &str) -> Self {
        let mut lines = vec![(SemanticToken::Info, "Diff".to_owned())];
        lines.extend(patch.split('\n').map(|line| {
            let role =
                if line.starts_with("@@") || line.starts_with("+++ ") || line.starts_with("--- ") {
                    SemanticToken::Muted
                } else if line.starts_with('+') {
                    SemanticToken::Success
                } else if line.starts_with('-') {
                    SemanticToken::Danger
                } else {
                    SemanticToken::Text
                };
            (role, clean(line))
        }));
        Self { lines }
    }

    /// Returns the visible lines without styling or soft wrapping.
    #[must_use]
    pub fn plain_text(&self) -> String {
        self.lines
            .iter()
            .map(|(_, text)| text.as_str())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Resolves semantic colors against the current theme and wraps to the
    /// allocated width. Use [View::text_height] for layout.
    #[must_use]
    pub fn view(&self, cx: &Context) -> View {
        View::text_rows(
            self.lines
                .iter()
                .map(|(role, text)| vec![Span::new(text, cx.style(*role))])
                .collect(),
        )
        .wrap()
    }
}

/// The user's explicit decision on one proposed action.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Decision {
    /// Accept the described action.
    Approve,
    /// Reject the described action.
    Decline,
}

/// A keyboard-only approval prompt. Route events here exclusively while
/// the prompt is visible. Remove it after receiving a decision.
#[derive(Debug, Clone)]
pub struct Approval {
    action: String,
}

impl Approval {
    /// Describes the action in a single control-free line.
    #[must_use]
    pub fn new(action: &str) -> Self {
        Self {
            action: clean(action),
        }
    }

    /// Only a fresh, unmodified y approves. n, Enter and Escape decline.
    /// Paste, key repeats, releases and unrelated events have no effect.
    #[must_use]
    pub fn handle<M>(&self, event: &Event<M>) -> Option<Decision> {
        let key = event.key()?;
        if key.kind != KeyEventKind::Press || !key.modifiers.is_empty() {
            return None;
        }
        if key.is_text("y") {
            Some(Decision::Approve)
        } else if key.is_text("n")
            || key.is_special(SpecialKey::Enter)
            || key.is_special(SpecialKey::Escape)
        {
            Some(Decision::Decline)
        } else {
            None
        }
    }

    /// Shows the action and the available keys. The first row keeps the
    /// decision shortcuts visible even in a one-line viewport.
    #[must_use]
    pub fn view(&self, cx: &Context) -> View {
        let controls = if cx.size().0 < 32 {
            "y approve · n decline"
        } else {
            "y approve · n / Enter / Esc decline"
        };
        View::text_rows(vec![
            vec![Span::new(controls, cx.style(SemanticToken::Warning))],
            vec![Span::new(&self.action, cx.style(SemanticToken::Text))],
        ])
        .wrap()
    }
}
