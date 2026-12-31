//! Multiline editing with grapheme-safe navigation and bounded history.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;

use crate::renderer::{cluster_width, grapheme_indices, text_width};
use crate::text::rows;
use crate::{Context, Event, KeyCode, KeyEventKind, SemanticToken, Span, SpecialKey, View};

/// Limits on the draft, individual paste events and history.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PromptLimits {
    /// Maximum UTF-8 bytes in a draft or a single history entry.
    pub max_bytes: usize,
    /// Maximum input bytes in a single paste before newline normalization.
    pub max_paste_bytes: usize,
    /// Number of submitted drafts to retain. Zero disables history.
    pub max_history: usize,
}

impl Default for PromptLimits {
    fn default() -> Self {
        Self {
            max_bytes: 16 * 1024,
            max_paste_bytes: 8 * 1024,
            max_history: 64,
        }
    }
}

/// Result of offering a model event to a [Prompt].
#[derive(Debug, Clone, PartialEq, Eq)]
#[must_use]
pub enum PromptAction {
    /// The application can handle this event instead.
    Ignored,
    /// The prompt consumed the event without changing its display.
    Unchanged,
    /// The text or caret changed.
    Changed,
    /// Invalid control text or a byte limit rejected the entire edit.
    Rejected,
    /// The draft was submitted and the editor cleared.
    Submitted(String),
}

#[derive(Default)]
struct Layout {
    width: u16,
    ranges: Vec<Range<usize>>,
}

impl Layout {
    fn sync(&mut self, text: &str, width: u16) {
        if self.width == width {
            return;
        }
        self.width = width;
        self.ranges.clear();
        let mut offset = 0;
        for line in text.split('\n') {
            self.ranges
                .extend(rows(line, width, false).map(|row| offset + row.start..offset + row.end));
            offset += line.len() + 1;
        }
    }

    fn row(&self, cursor: usize) -> usize {
        self.ranges
            .partition_point(|range| range.start <= cursor)
            .saturating_sub(1)
    }

    fn caret_row(&self, text: &str, cursor: usize) -> usize {
        let index = self.row(cursor);
        let range = &self.ranges[index];
        let full =
            cursor == range.end && text_width(&text[range.clone()]) >= usize::from(self.width);
        index + usize::from(full)
    }
}

/// An application-owned multiline editor. It accepts text, paste, arrow
/// keys, Home, End, Backspace and Delete. Enter inserts a line break.
/// Ctrl+S submits, Ctrl+P and Ctrl+N recall older and newer drafts.
/// Pass the current viewport width to [Self::handle] for vertical movement.
#[derive(Default)]
pub struct Prompt {
    limits: PromptLimits,
    text: String,
    cursor: usize,
    preferred_column: Option<usize>,
    history: VecDeque<String>,
    browsing: Option<usize>,
    draft: Option<(String, usize)>,
    layout: RefCell<Layout>,
}

impl Prompt {
    /// Creates an empty editor. A zero byte limit rejects all nonempty edits.
    #[must_use]
    pub fn new(limits: PromptLimits) -> Self {
        Self {
            limits,
            ..Self::default()
        }
    }

    /// The current draft, including hard line breaks and spaces.
    #[must_use]
    pub fn text(&self) -> &str {
        &self.text
    }

    /// The caret's UTF-8 byte offset, always at a grapheme boundary.
    #[must_use]
    pub const fn cursor(&self) -> usize {
        self.cursor
    }

    /// Retained submissions, oldest first.
    #[must_use]
    pub fn history(&self) -> impl ExactSizeIterator<Item = &str> {
        self.history.iter().map(String::as_str)
    }

    /// Offers an event to the editor. Rejected edits preserve the text,
    /// cursor and history. Unhandled keys, including Tab and Ctrl+C, remain
    /// available for application or runtime defaults.
    pub fn handle<M>(&mut self, event: &Event<M>, width: u16) -> PromptAction {
        let key = match event {
            Event::Paste(text) => {
                if text.len() > self.limits.max_paste_bytes {
                    return PromptAction::Rejected;
                }
                let normalized = text.replace("\r\n", "\n").replace('\r', "\n");
                return self.insert(&normalized);
            }
            Event::Key(key) if key.kind != KeyEventKind::Release => key,
            _ => return PromptAction::Ignored,
        };
        if let Some(text) = key.plain_text() {
            return self.insert(text);
        }
        if key.is_ctrl("s") {
            return self.submit();
        }
        if key.is_ctrl("p") || key.is_ctrl("n") {
            return self.recall(key.is_ctrl("p"));
        }
        if key.modifiers.has_command_modifier() {
            return PromptAction::Ignored;
        }
        match key.code {
            KeyCode::Special(SpecialKey::Enter) => self.insert("\n"),
            KeyCode::Special(SpecialKey::Backspace) => self.remove(self.previous()..self.cursor),
            KeyCode::Special(SpecialKey::Delete) => self.remove(self.cursor..self.next()),
            KeyCode::Special(SpecialKey::Left) => self.move_to(self.previous()),
            KeyCode::Special(SpecialKey::Right) => self.move_to(self.next()),
            KeyCode::Special(SpecialKey::Home) => {
                let start = self.text[..self.cursor].rfind('\n').map_or(0, |at| at + 1);
                self.move_to(start)
            }
            KeyCode::Special(SpecialKey::End) => {
                let end = self.text[self.cursor..]
                    .find('\n')
                    .map_or(self.text.len(), |at| self.cursor + at);
                self.move_to(end)
            }
            KeyCode::Special(SpecialKey::Up) => self.vertical(width, false),
            KeyCode::Special(SpecialKey::Down) => self.vertical(width, true),
            _ => PromptAction::Ignored,
        }
    }

    fn previous(&self) -> usize {
        grapheme_indices(&self.text[..self.cursor])
            .next_back()
            .map_or(0, |(at, _)| at)
    }

    fn next(&self) -> usize {
        grapheme_indices(&self.text[self.cursor..])
            .next()
            .map_or(self.cursor, |(_, glyph)| self.cursor + glyph.len())
    }

    fn move_to(&mut self, cursor: usize) -> PromptAction {
        self.preferred_column = None;
        if cursor == self.cursor {
            return PromptAction::Unchanged;
        }
        self.cursor = cursor;
        PromptAction::Changed
    }

    fn vertical(&mut self, width: u16, down: bool) -> PromptAction {
        if width == 0 {
            return PromptAction::Unchanged;
        }
        let layout = self.layout.get_mut();
        layout.sync(&self.text, width);
        let index = layout.row(self.cursor);
        let extra = layout.caret_row(&self.text, self.cursor) != index;
        let target = if down {
            Some(index + 1)
        } else if extra {
            Some(index)
        } else {
            index.checked_sub(1)
        };
        let Some(range) = target.and_then(|target| layout.ranges.get(target)) else {
            return PromptAction::Unchanged;
        };
        let start = layout.ranges[index].start;
        let column = *self.preferred_column.get_or_insert_with(|| {
            if extra {
                0
            } else {
                text_width(&self.text[start..self.cursor])
            }
        });
        let soft_break = range.end < self.text.len() && !self.text[range.end..].starts_with('\n');
        let mut used = 0;
        let mut cursor = range.start;
        for (at, glyph) in grapheme_indices(&self.text[range.clone()]) {
            let cells = usize::from(cluster_width(glyph)).min(usize::from(width));
            if used + cells > column || (soft_break && at + glyph.len() == range.len()) {
                break;
            }
            used += cells;
            cursor = range.start + at + glyph.len();
        }
        if self.cursor == cursor {
            return PromptAction::Unchanged;
        }
        self.cursor = cursor;
        PromptAction::Changed
    }

    fn insert(&mut self, text: &str) -> PromptAction {
        if text.is_empty() {
            return PromptAction::Unchanged;
        }
        if text.len() > self.limits.max_bytes - self.text.len()
            || text.chars().any(|ch| ch.is_control() && ch != '\n')
        {
            return PromptAction::Rejected;
        }
        self.text.insert_str(self.cursor, text);
        self.cursor += text.len();
        self.edited()
    }

    fn remove(&mut self, range: Range<usize>) -> PromptAction {
        if range.is_empty() {
            return PromptAction::Unchanged;
        }
        self.cursor = range.start;
        self.text.replace_range(range, "");
        self.edited()
    }

    fn edited(&mut self) -> PromptAction {
        // Insertion or deletion can join clusters across the edit boundary.
        if self.cursor < self.text.len() {
            self.cursor = grapheme_indices(&self.text)
                .find(|(at, _)| *at >= self.cursor)
                .map_or(self.text.len(), |(at, _)| at);
        }
        self.browsing = None;
        self.draft = None;
        self.invalidate();
        PromptAction::Changed
    }

    fn invalidate(&mut self) {
        self.layout.get_mut().width = 0;
        self.preferred_column = None;
    }

    fn submit(&mut self) -> PromptAction {
        if self.text.is_empty() {
            return PromptAction::Unchanged;
        }
        let text = std::mem::take(&mut self.text);
        if self.limits.max_history > 0 && self.history.back() != Some(&text) {
            if self.history.len() == self.limits.max_history {
                self.history.pop_front();
            }
            self.history.push_back(text.clone());
        }
        self.cursor = 0;
        self.browsing = None;
        self.draft = None;
        self.invalidate();
        PromptAction::Submitted(text)
    }

    fn recall(&mut self, older: bool) -> PromptAction {
        let index = match (self.browsing, older) {
            (None, true) if !self.history.is_empty() => {
                self.draft = Some((std::mem::take(&mut self.text), self.cursor));
                self.history.len() - 1
            }
            (Some(index), true) if index > 0 => index - 1,
            (Some(index), false) if index + 1 < self.history.len() => index + 1,
            (Some(_), false) => {
                if let Some((text, cursor)) = self.draft.take() {
                    self.text = text;
                    self.cursor = cursor;
                }
                self.browsing = None;
                self.invalidate();
                return PromptAction::Changed;
            }
            _ => return PromptAction::Unchanged,
        };
        self.browsing = Some(index);
        self.text.clone_from(&self.history[index]);
        self.cursor = self.text.len();
        self.invalidate();
        PromptAction::Changed
    }

    /// Measures visual rows, including room for the caret at a full line end.
    #[must_use]
    pub fn height(&self, width: u16) -> usize {
        if width == 0 {
            return 0;
        }
        let mut layout = self.layout.borrow_mut();
        layout.sync(&self.text, width);
        layout.ranges.len()
            + usize::from(layout.caret_row(&self.text, self.cursor) != layout.row(self.cursor))
    }

    /// Describes a clipped viewport that keeps the caret visible. The cursor
    /// uses the current semantic theme and a structural marker on terminals
    /// that cannot distinguish cursor styling.
    #[must_use]
    pub fn view(&self, cx: &Context, width: u16, height: u16) -> View {
        if width == 0 || height == 0 {
            return View::empty();
        }
        let mut layout = self.layout.borrow_mut();
        layout.sync(&self.text, width);
        let row = layout.row(self.cursor);
        let caret = layout.caret_row(&self.text, self.cursor);
        let extra = usize::from(caret != row);
        let total = layout.ranges.len() + extra;
        let top = (caret + 1).saturating_sub(usize::from(height));
        let end = total.min(top + usize::from(height));
        let normal = cx.style(SemanticToken::Text);
        let cursor = cx.style(SemanticToken::Cursor);
        let mut lines = Vec::with_capacity(end - top);
        for index in top..end {
            let range = if index == caret && extra == 1 {
                self.cursor..self.cursor
            } else {
                let source = if index > caret { index - extra } else { index };
                layout.ranges[source].clone()
            };
            if index != caret {
                lines.push(vec![Span::new(&self.text[range], normal)]);
                continue;
            }
            let tail = &self.text[self.cursor..range.end];
            let glyph = grapheme_indices(tail).next().map_or("", |(_, glyph)| glyph);
            let marker = if cursor == normal || u16::from(cluster_width(glyph)) > width {
                "▏"
            } else if cluster_width(glyph) == 0 {
                " "
            } else {
                glyph
            };
            lines.push(vec![
                Span::new(&self.text[range.start..self.cursor], normal),
                Span::new(marker, cursor),
                Span::new(&tail[glyph.len()..], normal),
            ]);
        }
        View::text_rows(lines)
    }
}
