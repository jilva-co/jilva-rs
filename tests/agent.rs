//! Public agent helpers and their behavior across chunk and display boundaries.

use jilva::{
    AgentCard, Approval, Buffer, ColorProfile, Context, Decision, Event, KeyEncoding, KeyEvent,
    KeyEventKind, KeyModifiers, Reply, SemanticToken, SpecialKey, TerminalCapabilities, Theme,
};
use std::time::Duration;

#[test]
fn every_utf8_split_preserves_the_same_reply_and_markdown() {
    let text = "# こんにちは\n- e\u{301} and 🧑‍💻\n> done\n\n#literal\n";
    let expected = AgentCard::markdown(text);
    assert_eq!(
        expected.plain_text(),
        "こんにちは\n• e\u{301} and 🧑‍💻\n│ done\n\n#literal\n"
    );
    for split in (0..=text.len()).filter(|&index| text.is_char_boundary(index)) {
        let mut reply = Reply::new(text.len());
        assert!(reply.push(&text[..split]));
        assert!(reply.push(&text[split..]));
        assert_eq!(reply.text(), text);
        assert_eq!(AgentCard::markdown(reply.text()), expected);
        assert!(!reply.push("x"));
        assert_eq!(reply.text(), text);
    }
    let mut reply = Reply::new(3);
    assert!(reply.push("a"));
    assert!(!reply.push("日"));
    assert_eq!(reply.text(), "a");
}

#[test]
fn literal_code_and_tool_details_are_control_free() {
    let code = AgentCard::code("Rust", "# heading\n  - literal\n\x1b[2J");
    assert_eq!(
        code.plain_text(),
        "Code · Rust\n# heading\n  - literal\n[2J"
    );
    let tool = AgentCard::tool("preview\n\x07", "one\r\ntwo\u{009b}");
    assert_eq!(tool.plain_text(), "Tool · preview\none\ntwo");
}

#[test]
fn diff_uses_theme_roles_and_keeps_signs_in_mono() {
    let diff = AgentCard::diff("--- a\n+++ b\n@@ -1 +1 @@\n-old\n+new");
    for theme in [Theme::light(), Theme::dark()] {
        for color in [
            TerminalCapabilities::conservative(1).color,
            ColorProfile::mono_no_color(),
        ] {
            let mut caps = TerminalCapabilities::conservative(1);
            caps.color = color;
            let cx = Context::new((24, 6), caps, Duration::ZERO).with_theme(theme.clone());
            let mut buffer = Buffer::new(24, 6);
            let view = diff.view(&cx);
            view.paint(buffer.area(), &mut buffer);
            assert_eq!(buffer.text_rows()[4].trim_end(), "-old");
            assert_eq!(buffer.text_rows()[5].trim_end(), "+new");
            assert_eq!(
                *buffer.get(0, 4).unwrap().attrs(),
                cx.style(SemanticToken::Danger)
            );
            assert_eq!(
                *buffer.get(0, 5).unwrap().attrs(),
                cx.style(SemanticToken::Success)
            );
            assert_eq!(
                *buffer.get(0, 2).unwrap().attrs(),
                cx.style(SemanticToken::Muted)
            );
            assert!(view.text_height(4).unwrap() > 6);
        }
    }
}

#[test]
fn approval_only_accepts_an_explicit_unmodified_press() {
    let approval = Approval::new("Preview patch?");
    let key = KeyEvent::text("y", KeyModifiers::NONE, KeyEncoding::Legacy).unwrap();
    assert_eq!(
        approval.handle(&Event::<()>::Key(key.clone())),
        Some(Decision::Approve)
    );
    for kind in [KeyEventKind::Release, KeyEventKind::Repeat] {
        let mut other = key.clone();
        other.kind = kind;
        assert_eq!(approval.handle(&Event::<()>::Key(other)), None);
    }
    let ctrl = KeyEvent::text("y", KeyModifiers::CTRL, KeyEncoding::Legacy).unwrap();
    assert_eq!(approval.handle(&Event::<()>::Key(ctrl)), None);
    assert_eq!(approval.handle(&Event::<()>::Paste("y".into())), None);
    for special in [SpecialKey::Enter, SpecialKey::Escape] {
        let key = KeyEvent::special(special, KeyModifiers::NONE, KeyEncoding::Legacy);
        assert_eq!(
            approval.handle(&Event::<()>::Key(key)),
            Some(Decision::Decline)
        );
    }
    let no = KeyEvent::text("n", KeyModifiers::NONE, KeyEncoding::Legacy).unwrap();
    assert_eq!(
        approval.handle(&Event::<()>::Key(no)),
        Some(Decision::Decline)
    );
}
