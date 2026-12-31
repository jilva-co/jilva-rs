//! Shared line breaking for styled views, streaming text and the editor.

use std::ops::Range;

use crate::renderer::{cluster_width, grapheme_indices};

/// Offsets refer to the caller's source: glyph indices for styled spans,
/// byte offsets for plain text. The next row can start after skipped spaces.
pub(crate) struct Break {
    pub end: usize,
    pub next: usize,
    pub width: u16,
}

/// Fit a single row, consuming at least one visible glyph even at width one.
/// Prose prefers spaces and removes separators. Editing preserves every byte.
pub(crate) fn fit<'a>(
    glyphs: impl Iterator<Item = (usize, &'a str, u8)>,
    len: usize,
    width: u16,
    prose: bool,
) -> Break {
    let mut used = 0;
    let mut has_ink = false;
    let mut trailing = None;
    let mut space = None;
    let mut glyphs = glyphs.filter(|(_, _, cells)| *cells > 0);
    while let Some((index, text, cells)) = glyphs.next() {
        let cells = u16::from(cells);
        if cells > width - used {
            if used == 0 {
                // A wide cluster in one column paints as a styled blank.
                let next = glyphs.next().map_or(len, |(at, _, _)| at);
                return Break {
                    end: next,
                    next,
                    width,
                };
            }
            if !prose {
                return Break {
                    end: index,
                    next: index,
                    width: used,
                };
            }
            if text != " "
                && trailing.is_none()
                && let Some((end, width, next)) = space
            {
                return Break { end, next, width };
            }
            let next = if text == " " {
                glyphs
                    .find(|(_, glyph, _)| *glyph != " ")
                    .map_or(len, |(at, _, _)| at)
            } else {
                index
            };
            let (end, width) = trailing.unwrap_or((index, used));
            return Break { end, next, width };
        }
        if prose {
            if text == " " {
                trailing.get_or_insert((index, used));
            } else {
                if has_ink && let Some((end, width)) = trailing {
                    space = Some((end, width, index));
                }
                has_ink = true;
                trailing = None;
            }
        }
        used += cells;
    }
    Break {
        end: len,
        next: len,
        width: used,
    }
}

/// Yields borrowed source ranges without allocating a copy of the line.
pub(crate) fn rows(text: &str, width: u16, prose: bool) -> impl Iterator<Item = Range<usize>> + '_ {
    let mut start = 0;
    let mut done = width == 0;
    std::iter::from_fn(move || {
        if done {
            return None;
        }
        let rest = &text[start..];
        let glyphs = grapheme_indices(rest).map(|(at, glyph)| (at, glyph, cluster_width(glyph)));
        let line = fit(glyphs, rest.len(), width, prose);
        let range = start..start + line.end;
        start += line.next;
        done = start == text.len();
        Some(range)
    })
}
