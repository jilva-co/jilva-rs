//! Public contracts for streaming reflow and the multiline editor.

use std::time::Duration;

use jilva::{
    Buffer, Context, Event, KeyEncoding, KeyEvent, KeyModifiers, Prompt, PromptAction,
    PromptLimits, SemanticToken, SpecialKey, TerminalCapabilities, Theme, Transcript,
    TranscriptLimits, View,
};

fn context(width: u16, height: u16) -> Context {
    Context::new(
        (width, height),
        TerminalCapabilities::conservative(1),
        Duration::ZERO,
    )
}

fn render(view: &View, width: u16, height: u16) -> Buffer {
    let mut buffer = Buffer::new(width, height);
    view.paint(buffer.area(), &mut buffer);
    buffer
}

fn screen(transcript: &Transcript, width: u16, height: u16) -> Vec<String> {
    let view = transcript.view(&context(width, height), width, height);
    render(&view, width, height).text_rows()
}

fn limits(max_lines: usize, max_bytes: usize, max_cached_rows: usize) -> Transcript {
    Transcript::new(TranscriptLimits {
        max_lines,
        max_bytes,
        max_cached_rows,
    })
    .unwrap()
}

#[test]
fn reflow_matches_wrapped_views_at_every_chunk_boundary_and_cache_budget() {
    let text = "one two   three\n\ne\u{301}日👩‍💻z\nabc\tdef\n";
    for cache in [0, 1, 5, 128] {
        let mut transcript = limits(20, 1024, cache);
        for ch in text.chars() {
            transcript.append(ch.encode_utf8(&mut [0; 4]));
            assert!(transcript.height(4) > 0);
        }
        assert_eq!(transcript.lines().collect::<Vec<_>>().join("\n"), text);
        for width in 1..=16 {
            let view = View::text(text).wrap();
            let height = view.text_height(width).unwrap() as u16;
            assert_eq!(transcript.height(width), usize::from(height));
            assert_eq!(
                screen(&transcript, width, height),
                render(&view, width, height).text_rows()
            );
            assert!(transcript.cached_rows() <= cache);
        }
    }
}

#[test]
fn append_preserves_the_scrolled_source_anchor_and_resize_reflows_it() {
    let mut transcript = Transcript::default();
    transcript.append("abcdefghijklmnop\nlast");
    assert_eq!(screen(&transcript, 4, 2), ["mnop", "last"]);
    assert!(transcript.scroll(4, 2, -2));
    assert_eq!(screen(&transcript, 4, 2), ["efgh", "ijkl"]);
    transcript.append(" row\nmore");
    assert_eq!(screen(&transcript, 4, 2), ["efgh", "ijkl"]);
    assert_eq!(screen(&transcript, 2, 2), ["ef", "gh"]);
    assert_eq!(screen(&transcript, 6, 2), ["abcdef", "ghijkl"]);
    assert_eq!(screen(&transcript, 4, 2), ["efgh", "ijkl"]);
    assert!(!transcript.is_following());
    assert!(transcript.scroll(4, 2, isize::MAX));
    assert!(transcript.is_following());
    assert_eq!(screen(&transcript, 4, 2), ["row ", "more"]);
    transcript.append("\nnew");
    assert_eq!(screen(&transcript, 4, 2), ["more", "new "]);
}

#[test]
fn scroll_clamps_after_eviction_and_keeps_surviving_anchors() {
    let mut transcript = limits(4, 32, 2);
    transcript.append("a\nb\nc\nd");
    transcript.scroll(2, 2, -1);
    transcript.append("\ne");
    assert_eq!(screen(&transcript, 2, 2), ["b ", "c "]);
    transcript.append("\nf\ng");
    assert_eq!(screen(&transcript, 2, 2), ["d ", "e "]);
    transcript.follow_tail();
    assert_eq!(screen(&transcript, 2, 2), ["f ", "g "]);
    assert_eq!(transcript.byte_len(), 7);
    assert_eq!(transcript.lines().len(), 4);
}

#[test]
fn long_lines_are_trimmed_on_grapheme_boundaries_and_oversize_clusters_are_dropped() {
    let mut transcript = limits(2, 5, 1);
    transcript.append("ab日c");
    assert_eq!(transcript.lines().next(), Some("b日c"));
    transcript.append("e\u{301}");
    assert_eq!(transcript.lines().next(), Some("ce\u{301}"));
    transcript.append("👩‍💻");
    assert_eq!(transcript.byte_len(), 0);
    transcript.append("x");
    assert_eq!(screen(&transcript, 1, 1), ["x"]);
    transcript.append("\\n123456789日a");
    assert_eq!(transcript.lines().collect::<Vec<_>>(), ["9日a"]);
    assert_eq!(transcript.byte_len(), 5);
}

#[test]
fn repeated_overflow_keeps_storage_and_viewport_bounded() {
    let mut transcript = limits(12, 80, 7);
    for i in 0..100_000 {
        transcript.append("row\n日");
        if i % 50 == 0 {
            let width = if i % 100 == 0 { 4 } else { 2 };
            assert!(transcript.height(width) <= 80);
            assert!(transcript.cached_rows() <= 7);
            assert!(transcript.byte_len() <= 80);
            assert!(transcript.lines().len() <= 12);
        }
    }
    assert_eq!(screen(&transcript, 6, 2), ["日row ", "日    "]);
}

#[test]
fn viewport_builds_only_visible_rows_and_resolves_theme_at_draw_time() {
    let mut transcript = Transcript::default();
    transcript.append("old\nold\nnew");
    let dark = context(8, 1);
    let light = dark.clone().with_theme(Theme::light());
    let a = transcript.view(&dark, 8, 1);
    let b = transcript.view(&light, 8, 1);
    assert_eq!(a.text_height(8), Some(1));
    assert_eq!(render(&a, 8, 1).text_rows(), ["new     "]);
    assert_ne!(a, b);
    assert_eq!(transcript.height(0), 0);
    assert_eq!(transcript.view(&dark, 0, 1), View::empty());
    assert_eq!(transcript.view(&dark, 8, 0), View::empty());
    assert!(!transcript.scroll(8, 0, -1));
}

fn key(special: SpecialKey) -> Event {
    Event::Key(KeyEvent::special(
        special,
        KeyModifiers::NONE,
        KeyEncoding::Legacy,
    ))
}

fn ctrl(text: &str) -> Event {
    Event::Key(KeyEvent::text(text, KeyModifiers::CTRL, KeyEncoding::Legacy).unwrap())
}

fn paste(prompt: &mut Prompt, text: &str) -> PromptAction {
    prompt.handle(&Event::<()>::Paste(text.into()), 8)
}

#[test]
fn editor_moves_and_deletes_whole_graphemes_across_hard_lines() {
    let mut prompt = Prompt::default();
    assert_eq!(paste(&mut prompt, "e\u{301}👩‍💻日"), PromptAction::Changed);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Left), 8),
        PromptAction::Changed
    );
    assert_eq!(
        prompt.handle(&key(SpecialKey::Backspace), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.text(), "e\u{301}日");
    assert_eq!(prompt.cursor(), "e\u{301}".len());
    assert_eq!(
        prompt.handle(&key(SpecialKey::Enter), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.text(), "e\u{301}\n日");
    assert_eq!(
        prompt.handle(&key(SpecialKey::Home), 8),
        PromptAction::Unchanged
    );
    assert_eq!(
        prompt.handle(&key(SpecialKey::Delete), 8),
        PromptAction::Changed
    );
    assert_eq!(
        prompt.handle(&key(SpecialKey::Backspace), 8),
        PromptAction::Changed
    );
    assert_eq!(
        prompt.handle(&key(SpecialKey::Backspace), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.text(), "");
    assert_eq!(
        prompt.handle(&key(SpecialKey::Tab), 8),
        PromptAction::Ignored
    );
    assert_eq!(prompt.handle(&ctrl("c"), 8), PromptAction::Ignored);
}

#[test]
fn inserting_a_joiner_cannot_leave_the_caret_inside_a_cluster() {
    let mut prompt = Prompt::default();
    assert_eq!(paste(&mut prompt, "👩💻"), PromptAction::Changed);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Left), 8),
        PromptAction::Changed
    );
    assert_eq!(paste(&mut prompt, "\u{200d}"), PromptAction::Changed);
    assert_eq!(prompt.cursor(), "👩‍💻".len());
    assert_eq!(
        prompt.handle(&key(SpecialKey::Backspace), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.text(), "");
}

#[test]
fn paste_is_atomic_and_normalizes_newlines() {
    let mut prompt = Prompt::new(PromptLimits {
        max_bytes: 6,
        max_paste_bytes: 5,
        max_history: 1,
    });
    assert_eq!(paste(&mut prompt, "a\r\nb\r"), PromptAction::Changed);
    assert_eq!(prompt.text(), "a\nb\n");
    for bad in ["123456", "日", "\x1b[2J", "\0", "\t"] {
        assert_eq!(paste(&mut prompt, bad), PromptAction::Rejected);
        assert_eq!(prompt.text(), "a\nb\n");
        assert_eq!(prompt.cursor(), 4);
    }
    assert_eq!(paste(&mut prompt, "ok"), PromptAction::Changed);
    assert_eq!(prompt.text(), "a\nb\nok");
}

#[test]
fn history_is_bounded_and_restores_the_unsent_draft_and_cursor() {
    let mut prompt = Prompt::new(PromptLimits {
        max_history: 2,
        ..PromptLimits::default()
    });
    for text in ["one", "two\nlines", "three", "three"] {
        assert_eq!(paste(&mut prompt, text), PromptAction::Changed);
        assert_eq!(
            prompt.handle(&ctrl("s"), 8),
            PromptAction::Submitted(text.into())
        );
    }
    assert_eq!(
        prompt.history().collect::<Vec<_>>(),
        ["two\nlines", "three"]
    );
    assert_eq!(paste(&mut prompt, "draft"), PromptAction::Changed);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Left), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.handle(&ctrl("p"), 8), PromptAction::Changed);
    assert_eq!(prompt.text(), "three");
    assert_eq!(prompt.handle(&ctrl("p"), 8), PromptAction::Changed);
    assert_eq!(prompt.text(), "two\nlines");
    assert_eq!(prompt.handle(&ctrl("p"), 8), PromptAction::Unchanged);
    assert_eq!(prompt.handle(&ctrl("n"), 8), PromptAction::Changed);
    assert_eq!(prompt.handle(&ctrl("n"), 8), PromptAction::Changed);
    assert_eq!(prompt.text(), "draft");
    assert_eq!(prompt.cursor(), 4);
}

#[test]
fn editor_wrap_preserves_spaces_and_cursor_visibility_at_small_sizes() {
    let mut prompt = Prompt::default();
    assert_eq!(paste(&mut prompt, "a  bcd"), PromptAction::Changed);
    assert_eq!(prompt.height(3), 3);
    let cx = context(3, 2);
    let view = prompt.view(&cx, 3, 2);
    let buffer = render(&view, 3, 2);
    assert_eq!(buffer.text_rows(), ["bcd", "   "]);
    assert_eq!(
        *buffer.get(0, 1).unwrap().attrs(),
        cx.style(SemanticToken::Cursor)
    );
    assert_eq!(
        prompt.handle(&key(SpecialKey::Up), 3),
        PromptAction::Changed
    );
    assert_eq!(prompt.cursor(), 3);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Up), 3),
        PromptAction::Changed
    );
    assert_eq!(prompt.cursor(), 0);
    assert_eq!(
        render(&prompt.view(&cx, 3, 2), 3, 2).text_rows(),
        ["a  ", "bcd"]
    );
    assert_eq!(prompt.height(0), 0);
    assert_eq!(prompt.view(&cx, 0, 1), View::empty());
    assert_eq!(prompt.view(&cx, 1, 0), View::empty());
}

#[test]
fn vertical_navigation_restores_the_preferred_cell_column_after_a_short_row() {
    let mut prompt = Prompt::default();
    assert_eq!(paste(&mut prompt, "abcd\nx\n日本"), PromptAction::Changed);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Up), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.cursor(), 6);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Up), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.cursor(), 4);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Down), 8),
        PromptAction::Changed
    );
    assert_eq!(
        prompt.handle(&key(SpecialKey::Down), 8),
        PromptAction::Changed
    );
    assert_eq!(prompt.cursor(), prompt.text().len());
}

#[test]
fn size_is_available_on_first_input_and_follow_ups_after_resize() {
    use jilva::{App, Driven, Effects, InputEvent, Model, Outcome, TestDoubleBackend};
    #[derive(Default)]
    struct Sizes(Vec<(u16, u16)>);
    impl Model for Sizes {
        type Message = ();
        fn update(&mut self, event: Event, effects: &mut Effects) -> jilva::Result<Outcome> {
            self.0.push(effects.size());
            if matches!(event, Event::Resize { .. }) {
                effects.send(());
            }
            Ok(Outcome::unchanged())
        }
        fn view(&self, _: &Context) -> jilva::Result<View> {
            Ok(View::empty())
        }
    }
    let mut app = App::new(Sizes::default());
    app.start(
        &TerminalCapabilities::conservative(1),
        (12, 4),
        Duration::ZERO,
    )
    .unwrap();
    app.handle(TestDoubleBackend::key('a'), Duration::ZERO)
        .unwrap();
    app.handle(InputEvent::Resize { cols: 5, rows: 2 }, Duration::ZERO)
        .unwrap();
    assert_eq!(app.model().0, [(12, 4), (5, 2), (5, 2)]);
}

#[test]
fn cached_and_uncached_transcripts_agree_under_interleaved_scroll_append_and_resize() {
    let mut cached = limits(12, 100, 32);
    let mut uncached = limits(12, 100, 0);
    for step in 0..500 {
        let text = [
            "one two ",
            "三",
            "👩",
            "\u{200d}💻",
            "\n",
            "  ",
            "ee\u{301}",
        ][step % 7];
        let width = (step % 9 + 1) as u16;
        let height = (step % 5 + 1) as u16;
        let delta = [0, -1, -3, 0, 2, 1][step % 6];
        cached.append(text);
        uncached.append(text);
        assert_eq!(
            cached.scroll(width, height, delta),
            uncached.scroll(width, height, delta)
        );
        assert_eq!(
            screen(&cached, width, height),
            screen(&uncached, width, height)
        );
        assert_eq!(cached.height(width), uncached.height(width));
        assert!(cached.cached_rows() <= 32);
    }
}

#[test]
fn caret_is_visible_without_attributes_and_the_editor_handles_a_one_column_view() {
    use jilva::{AttrSupport, BackgroundHint, ColorProfile, ColorTier};
    let mut caps = TerminalCapabilities::conservative(1);
    caps.color = ColorProfile::new(
        ColorTier::Mono,
        AttrSupport::none(),
        BackgroundHint::Unknown,
    );
    let cx = Context::new((1, 1), caps, Duration::ZERO);
    let mut prompt = Prompt::default();
    assert_eq!(paste(&mut prompt, "日"), PromptAction::Changed);
    assert_eq!(render(&prompt.view(&cx, 1, 1), 1, 1).text_rows(), ["▏"]);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Left), 1),
        PromptAction::Changed
    );
    assert_eq!(render(&prompt.view(&cx, 1, 1), 1, 1).text_rows(), ["▏"]);
    assert_eq!(
        prompt.handle(&key(SpecialKey::Right), 1),
        PromptAction::Changed
    );
    assert_eq!(prompt.cursor(), "日".len());
}
