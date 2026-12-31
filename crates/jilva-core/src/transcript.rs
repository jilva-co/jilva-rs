//! Bounded, scrollable streaming text. Layout caches source offsets, never
//! resolved colours or copies of the visible text.

use std::cell::RefCell;
use std::collections::VecDeque;
use std::ops::Range;

use crate::renderer::grapheme_indices;
use crate::text::rows;
use crate::{Context, Error, Result, SemanticToken, Span, View};

/// Retention limits for a [Transcript].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TranscriptLimits {
    /// UTF-8 bytes, including retained newline separators.
    pub max_bytes: usize,
    /// Logical lines, including the unfinished last line.
    pub max_lines: usize,
    /// Cached visual row ranges. Zero disables range caching. Logical line
    /// counts remain indexed under the line limit.
    pub max_cached_rows: usize,
}

impl Default for TranscriptLimits {
    fn default() -> Self {
        Self {
            max_bytes: 1024 * 1024,
            max_lines: 10_000,
            max_cached_rows: 32_768,
        }
    }
}

#[derive(Clone, Copy)]
struct Anchor {
    line: usize,
    byte: usize,
}

/// A logical line's position in the visual row index. Empty ranges mean the
/// cache budget was exhausted. The count still supports binary search.
struct Line {
    start: usize,
    count: usize,
    ranges: Vec<Range<usize>>,
}

impl Line {
    fn row_for(&self, text: &str, width: u16, byte: usize) -> usize {
        let index = if self.ranges.is_empty() {
            rows(text, width, true)
                .take_while(|range| range.start <= byte)
                .count()
        } else {
            self.ranges.partition_point(|range| range.start <= byte)
        };
        index.saturating_sub(1)
    }

    fn visible<'a>(
        &'a self,
        text: &'a str,
        width: u16,
        skip: usize,
    ) -> impl Iterator<Item = Range<usize>> + 'a {
        let mut uncached = rows(text, width, true).skip(skip);
        let mut cached = self.ranges.iter().skip(skip);
        std::iter::from_fn(move || {
            if self.ranges.is_empty() {
                uncached.next()
            } else {
                cached.next().cloned()
            }
        })
    }
}

#[derive(Default)]
struct Reflow {
    width: u16,
    lines: VecDeque<Line>,
    cached: usize,
}

impl Reflow {
    fn forget_tail(&mut self) {
        if let Some(line) = self.lines.pop_back() {
            self.cached -= line.ranges.len();
        }
    }

    fn forget_front(&mut self) {
        if let Some(line) = self.lines.pop_front() {
            self.cached -= line.ranges.len();
        }
    }

    fn sync(&mut self, text: &VecDeque<String>, width: u16, limit: usize) {
        if self.width != width {
            *self = Self {
                width,
                ..Self::default()
            };
        }
        if width == 0 {
            return;
        }
        // The index is always a prefix. A chunk invalidates the unfinished
        // line only. Eviction removes prefixes without renumbering survivors.
        for line in text.iter().skip(self.lines.len()) {
            let start = self.lines.back().map_or(0, |last| last.start + last.count);
            let mut ranges = Vec::new();
            let mut count = 0;
            let remaining = limit - self.cached;
            for range in rows(line, width, true) {
                if count < remaining {
                    ranges.push(range);
                }
                count += 1;
            }
            if count > remaining {
                ranges = Vec::new();
            }
            self.cached += ranges.len();
            self.lines.push_back(Line {
                start,
                count,
                ranges,
            });
        }
    }

    fn height(&self) -> usize {
        match (self.lines.front(), self.lines.back()) {
            (Some(first), Some(last)) => last.start + last.count - first.start,
            _ => 0,
        }
    }

    fn locate(&self, row: usize) -> (usize, usize) {
        let absolute = self.lines[0].start + row;
        let line = self.lines.partition_point(|entry| entry.start <= absolute) - 1;
        (line, absolute - self.lines[line].start)
    }

    fn top(&self, text: &VecDeque<String>, anchor: Option<Anchor>, height: u16) -> usize {
        let bottom = self.height().saturating_sub(usize::from(height));
        let Some(anchor) = anchor else { return bottom };
        let line = &self.lines[anchor.line];
        let row = line.start - self.lines[0].start
            + line.row_for(&text[anchor.line], self.width, anchor.byte);
        row.min(bottom)
    }
}

fn suffix_start(text: &str, budget: usize) -> usize {
    let excess = text.len().saturating_sub(budget);
    grapheme_indices(text)
        .find(|(at, _)| *at >= excess)
        .map_or(text.len(), |(at, _)| at)
}

/// A model-owned transcript with a source-text anchor when scrolled back.
///
/// Append UTF-8 chunks without adding separators. Newlines finish logical
/// lines. The initial viewport follows the tail. After scrolling back,
/// appends and width changes preserve the top source position where possible.
/// Only visible rows become spans. The model supplies the allocated viewport
/// width and height, including when the transcript sits inside a larger view.
pub struct Transcript {
    limits: TranscriptLimits,
    lines: VecDeque<String>,
    bytes: usize,
    anchor: Option<Anchor>,
    reflow: RefCell<Reflow>,
}

impl Default for Transcript {
    fn default() -> Self {
        Self::new(TranscriptLimits::default()).expect("positive default transcript limits")
    }
}

impl Transcript {
    /// Creates an empty transcript with the given limits.
    ///
    /// # Errors
    ///
    /// Returns a layout error if either retention limit is zero.
    pub fn new(limits: TranscriptLimits) -> Result<Self> {
        if limits.max_lines == 0 || limits.max_bytes == 0 {
            return Err(Error::Layout(
                "transcript byte and line limits must be positive".into(),
            ));
        }
        Ok(Self {
            limits,
            lines: VecDeque::from([String::new()]),
            bytes: 0,
            anchor: None,
            reflow: RefCell::default(),
        })
    }

    /// Retained byte count, including separators.
    #[must_use]
    pub const fn byte_len(&self) -> usize {
        self.bytes
    }

    /// Retained logical lines, including an empty trailing line after a newline.
    #[must_use]
    pub fn lines(&self) -> impl ExactSizeIterator<Item = &str> {
        self.lines.iter().map(String::as_str)
    }

    /// Appends a chunk, evicting oldest complete lines first. If the final
    /// line alone exceeds the budget, retains a grapheme-safe suffix.
    pub fn append(&mut self, chunk: &str) {
        if chunk.is_empty() {
            return;
        }
        let layout = self.reflow.get_mut();
        if layout.lines.len() == self.lines.len() {
            layout.forget_tail();
        }
        for (index, part) in chunk.split('\n').enumerate() {
            if index != 0 {
                self.lines.push_back(String::new());
                self.bytes += 1;
            }
            let empty = self.lines.back().is_some_and(String::is_empty);
            // Avoid copying an arbitrarily large chunk just to discard it.
            // An existing tail may join the first cluster, so trim the
            // combined text in that case.
            let part = if empty && part.len() > self.limits.max_bytes {
                // An oversized line evicts every older line even when
                // rounding to a grapheme boundary leaves spare bytes.
                self.evict(1, 0);
                &part[suffix_start(part, self.limits.max_bytes)..]
            } else {
                part
            };
            self.lines
                .back_mut()
                .expect("unfinished line")
                .push_str(part);
            self.bytes += part.len();
            self.evict(self.limits.max_lines, self.limits.max_bytes);
            if self.bytes > self.limits.max_bytes {
                let line = self.lines.front_mut().expect("unfinished line");
                let cut = suffix_start(line, self.limits.max_bytes);
                *line = line[cut..].to_owned();
                self.bytes -= cut;
                if let Some(anchor) = &mut self.anchor {
                    anchor.byte = anchor.byte.saturating_sub(cut);
                }
            }
        }
    }

    fn evict(&mut self, max_lines: usize, max_bytes: usize) {
        while self.lines.len() > 1 && (self.lines.len() > max_lines || self.bytes > max_bytes) {
            let old = self.lines.pop_front().expect("complete line");
            self.bytes -= old.len() + 1;
            self.reflow.get_mut().forget_front();
            if let Some(anchor) = &mut self.anchor {
                if anchor.line == 0 {
                    anchor.byte = 0;
                } else {
                    anchor.line -= 1;
                }
            }
        }
    }

    /// Measures visual rows at this width, reusing unchanged lines.
    #[must_use]
    pub fn height(&self, width: u16) -> usize {
        let mut layout = self.reflow.borrow_mut();
        layout.sync(&self.lines, width, self.limits.max_cached_rows);
        layout.height()
    }

    /// Returns the number of cached visual row ranges.
    #[must_use]
    pub fn cached_rows(&self) -> usize {
        self.reflow.borrow().cached
    }

    /// Whether new content moves the viewport to the latest row.
    #[must_use]
    pub const fn is_following(&self) -> bool {
        self.anchor.is_none()
    }

    /// Resumes following the tail.
    pub fn follow_tail(&mut self) {
        self.anchor = None;
    }

    /// Scrolls by visual rows. Negative values move toward older content.
    /// Reaching the bottom resumes following. Returns whether the position
    /// or follow mode changed.
    pub fn scroll(&mut self, width: u16, height: u16, delta: isize) -> bool {
        if width == 0 || height == 0 || delta == 0 {
            return false;
        }
        let layout = self.reflow.get_mut();
        layout.sync(&self.lines, width, self.limits.max_cached_rows);
        let top = layout.top(&self.lines, self.anchor, height);
        let bottom = layout.height().saturating_sub(usize::from(height));
        let target = top.saturating_add_signed(delta).min(bottom);
        if target == bottom && delta > 0 {
            return self.anchor.take().is_some();
        }
        if target == top {
            return false;
        }
        let (line, row) = layout.locate(target);
        let byte = layout.lines[line]
            .visible(&self.lines[line], width, row)
            .next()
            .map_or(0, |range| range.start);
        self.anchor = Some(Anchor { line, byte });
        true
    }

    /// Describes just the visible rows using the current theme.
    #[must_use]
    pub fn view(&self, cx: &Context, width: u16, height: u16) -> View {
        if width == 0 || height == 0 {
            return View::empty();
        }
        let mut layout = self.reflow.borrow_mut();
        layout.sync(&self.lines, width, self.limits.max_cached_rows);
        let top = layout.top(&self.lines, self.anchor, height);
        let (first, mut skip) = layout.locate(top);
        let mut visible = Vec::with_capacity(usize::from(height).min(layout.height()));
        let attrs = cx.style(SemanticToken::Text);
        for (line, entry) in self.lines.iter().zip(&layout.lines).skip(first) {
            for range in entry
                .visible(line, width, skip)
                .take(usize::from(height) - visible.len())
            {
                visible.push(vec![Span::new(&line[range], attrs)]);
            }
            if visible.len() == usize::from(height) {
                break;
            }
            skip = 0;
        }
        View::text_rows(visible)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn appending_to_the_tail_preserves_completed_line_layouts() {
        let mut transcript = Transcript::default();
        transcript.append("one two\nthree four\nfive");
        assert_eq!(transcript.height(5), 5);
        let first = transcript.reflow.get_mut().lines[0].ranges.as_ptr();
        transcript.append(" six");
        assert_eq!(transcript.reflow.get_mut().lines.len(), 2);
        assert_eq!(transcript.height(5), 6);
        assert_eq!(transcript.reflow.get_mut().lines[0].ranges.as_ptr(), first);
        assert_eq!(transcript.height(16), 3);
    }
}
