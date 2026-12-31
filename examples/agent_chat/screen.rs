//! Responsive terminal layout for the offline chat.

use super::{Chat, Phase};
use jilva::{
    AgentCard, Align, BorderStyle, Constraint as C, Context, ResolvedAttributes, ResolvedColor,
    SemanticToken as Token, Span, Theme, View,
};

pub(super) fn theme(light: bool) -> Theme {
    let (base, accent, info, success, warning, danger) = if light {
        (
            Theme::light(),
            (0, 88, 128),
            (60, 63, 145),
            (8, 100, 66),
            (140, 81, 0),
            (163, 40, 66),
        )
    } else {
        (
            Theme::dark(),
            (83, 221, 210),
            (140, 176, 255),
            (107, 217, 146),
            (255, 194, 93),
            (255, 116, 132),
        )
    };
    let background = if light {
        ResolvedColor::Rgb(248, 248, 248)
    } else {
        ResolvedColor::Rgb(0, 0, 0)
    };
    let ink = |(r, g, b)| ResolvedAttributes::new(ResolvedColor::Rgb(r, g, b), background);
    base.with_overrides([
        (Token::Accent, ink(accent)),
        (Token::Info, ink(info)),
        (Token::Success, ink(success)),
        (Token::Warning, ink(warning)),
        (Token::Danger, ink(danger)),
        (
            Token::Selection,
            ResolvedAttributes::new(background, ink(accent).fg),
        ),
        (
            Token::Cursor,
            ResolvedAttributes::new(background, ink(accent).fg),
        ),
    ])
}

fn label(cx: &Context, text: &str, role: Token) -> View {
    View::styled_text(text, cx.style(role))
}

fn panel(cx: &Context, title: &str, role: Token, child: View) -> View {
    View::overlay([View::fill(cx.style(Token::Surface)), child.padding_xy(1, 0)])
        .bordered(BorderStyle::Rounded, cx.style(role))
        .title(title)
}

fn header(cx: &Context, width: u16) -> View {
    let brand = View::line([
        Span::new(" JILVA ", cx.style(Token::Selection).with_bold()),
        Span::new("  Agent chat", cx.style(Token::Text).with_bold()),
    ]);
    let status = if width >= 65 {
        "● Offline    Ctrl+T Theme    Ctrl+C Quit"
    } else if width >= 36 {
        "Ctrl+C Quit"
    } else {
        ""
    };
    View::row([
        (C::Length(width.min(20)), brand),
        (
            C::Fill(1),
            label(cx, status, Token::Muted).text_align(Align::End),
        ),
    ])
}

impl Chat {
    fn content_width(&self, width: u16) -> u16 {
        if self.inline {
            width.min(88)
        } else {
            width
                .saturating_sub(if width >= 50 { 4 } else { 0 })
                .min(122)
        }
    }

    fn chat_width(&self, size: (u16, u16)) -> u16 {
        let width = self.content_width(size.0);
        if !self.inline && width >= 94 && size.1 >= 19 {
            width - 32
        } else {
            width
        }
    }

    pub(super) fn composer_width(&self, size: (u16, u16)) -> u16 {
        let width = self.chat_width(size);
        width
            .saturating_sub(if width >= 26 && size.1 >= 6 { 6 } else { 0 })
            .max(1)
    }

    fn composer(&self, cx: &Context, width: u16, height: u16) -> View {
        let editor = self.prompt.view(
            cx,
            self.composer_width(cx.size()),
            height.saturating_sub(2).max(1),
        );
        if height < 3 || width < 26 {
            return editor;
        }
        let editor = if self.prompt.text().is_empty() {
            View::overlay([label(cx, "  Ask for a greeting…", Token::Muted), editor])
        } else {
            editor
        };
        let body = View::row([
            (C::Length(2), label(cx, "› ", Token::Accent)),
            (C::Fill(1), editor),
        ]);
        let title = if self.rejected {
            "Enter a request"
        } else {
            "Message"
        };
        panel(
            cx,
            title,
            if self.rejected {
                Token::Danger
            } else {
                Token::Accent
            },
            body,
        )
    }

    fn action(&self, cx: &Context, width: u16, height: u16) -> View {
        match &self.phase {
            Phase::Editing => self.composer(cx, width, height),
            Phase::Approval(approval) => {
                let choices = approval.view(cx);
                if height >= 5 && width >= 36 {
                    let title = if self.inline {
                        "Approval"
                    } else {
                        "preview_patch  ·  greeting.txt"
                    };
                    panel(cx, title, Token::Warning, choices)
                } else {
                    choices
                }
            }
            Phase::Preview(diff) => {
                if height >= 8 && width >= 26 {
                    panel(cx, "Patch preview", Token::Success, diff.panel(cx))
                } else {
                    diff.view(cx)
                }
            }
            Phase::Streaming { reply, .. } => {
                let body = AgentCard::markdown(reply.text());
                if height >= 5 && width >= 26 {
                    panel(cx, "Assistant  ·  Writing", Token::Accent, body.panel(cx))
                } else {
                    body.view(cx)
                }
            }
            Phase::Code(code) => {
                if height >= 5 && width >= 26 {
                    panel(cx, "Assistant", Token::Info, code.panel(cx))
                } else {
                    code.view(cx)
                }
            }
        }
    }

    fn hint(&self, cx: &Context, width: u16) -> View {
        let keys = match self.phase {
            Phase::Editing if width >= 56 => "Ctrl+S Send    Enter New line    Ctrl+P/N History",
            Phase::Editing => "Ctrl+S Send    Ctrl+C Quit",
            Phase::Approval(_) => "Esc Decline    Ctrl+C Quit",
            Phase::Preview(_) => "Enter Keep    Esc Cancel    Ctrl+C Quit",
            _ => "Esc Cancel    Ctrl+C Quit",
        };
        let history = if self.scroll > 0 {
            "PgDn Newer"
        } else {
            "PgUp Earlier"
        };
        let right = if self.inline || self.history.len() < 2 || width < 68 {
            ""
        } else {
            history
        };
        View::row([
            (C::Fill(1), label(cx, keys, Token::Muted)),
            (
                C::Length(if right.is_empty() { 0 } else { 14 }),
                label(cx, right, Token::Accent).text_align(Align::End),
            ),
        ])
    }

    fn conversation(&self, cx: &Context, width: u16, height: u16) -> View {
        if self.history.is_empty() {
            return View::column([
                (C::Length(1), label(cx, "Try a greeting", Token::Accent)),
                (
                    C::Length(1),
                    label(cx, "Type Greet Ada and press Ctrl+S.", Token::Text),
                ),
                (
                    C::Length(1),
                    label(
                        cx,
                        "Preview the change to greeting.txt before keeping it.",
                        Token::Muted,
                    ),
                ),
            ])
            .gap(u16::from(height >= 7))
            .align(Align::Center);
        }
        let mut remaining = height;
        let mut blocks = Vec::new();
        for card in self.history.iter().rev().skip(self.scroll) {
            let body = card.panel(cx);
            let padding = u16::from(width >= 28);
            let rows = body
                .text_height(width.saturating_sub(3 * padding))
                .unwrap_or(1);
            let rows = u16::try_from(rows).unwrap_or(u16::MAX);
            let gap = u16::from(!blocks.is_empty());
            if !blocks.is_empty() && rows.saturating_add(gap) > remaining {
                break;
            }
            let room = remaining.saturating_sub(gap);
            let used = rows.min(room);
            let rail = label(cx, &"▎\n".repeat(usize::from(used)), Token::Accent);
            let view = View::overlay([
                View::fill(cx.style(Token::Surface)),
                View::row([
                    (C::Length(padding), rail),
                    (C::Fill(1), body.padding_xy(padding, 0)),
                ]),
            ]);
            blocks.push((C::Length(used), view));
            remaining = room - used;
            if remaining == 0 {
                break;
            }
        }
        blocks.reverse();
        View::column(blocks).gap(1).align(Align::End)
    }

    fn sidebar(&self, cx: &Context) -> View {
        let file = View::column([
            (C::Length(1), label(cx, "greeting.txt", Token::Info)),
            (
                C::Length(3),
                View::line([
                    Span::new("1  ", cx.style(Token::Muted)),
                    Span::new(&self.file, cx.style(Token::Text)),
                ])
                .wrap(),
            ),
        ])
        .gap(1);
        let keys = View::column([
            (
                C::Length(1),
                label(cx, "Ctrl+S    Send message", Token::Text),
            ),
            (
                C::Length(1),
                label(cx, "Ctrl+P/N  Recall drafts", Token::Text),
            ),
            (
                C::Length(1),
                label(cx, "PgUp/Dn   Browse chat", Token::Text),
            ),
            (
                C::Length(1),
                label(cx, "Ctrl+T    Toggle theme", Token::Text),
            ),
            (C::Length(1), label(cx, "Ctrl+C    Quit", Token::Text)),
        ]);
        View::column([
            (C::Length(7), panel(cx, "In memory", Token::Border, file)),
            (C::Length(7), panel(cx, "Keyboard", Token::Border, keys)),
        ])
        .gap(1)
    }

    pub(super) fn screen(&self, cx: &Context) -> View {
        let (columns, rows) = cx.size();
        let width = self.content_width(columns);
        let chat_width = self.chat_width(cx.size());
        let top = u16::from(!self.inline && rows >= 8);
        let bottom = u16::from(rows >= 2);
        let margin = u16::from(!self.inline && rows >= 20);
        let available = rows.saturating_sub(top + bottom + 2 * margin);
        let desired = match self.phase {
            Phase::Editing => {
                2 + self
                    .prompt
                    .height(self.composer_width(cx.size()))
                    .clamp(1, 5) as u16
            }
            Phase::Streaming { .. } => 6,
            Phase::Code(_) => 5,
            Phase::Approval(_) => {
                if (36..42).contains(&chat_width) {
                    6
                } else {
                    5
                }
            }
            Phase::Preview(_) => 8,
        };
        let action_height = if self.inline {
            available
        } else {
            desired.min(available)
        };
        let history_height = available.saturating_sub(action_height);
        let gap = u16::from(history_height >= 3);
        let chat = View::column([
            (
                C::Length(history_height - gap),
                self.conversation(cx, chat_width, history_height - gap),
            ),
            (C::Length(gap), View::empty()),
            (
                C::Length(action_height),
                self.action(cx, chat_width, action_height),
            ),
            (C::Length(bottom), self.hint(cx, chat_width)),
        ]);
        let body = if chat_width < width {
            View::row([
                (C::Length(chat_width), chat),
                (C::Length(30), self.sidebar(cx)),
            ])
            .gap(2)
        } else {
            chat
        };
        let page = View::column([
            (C::Length(top), header(cx, width)),
            (C::Length(margin), View::empty()),
            (C::Fill(1), body),
            (C::Length(margin), View::empty()),
        ]);
        let page = if self.inline {
            View::row([(C::Length(width), page)])
        } else {
            View::row([(C::Length(width), page)]).align(Align::Center)
        };
        View::overlay([View::fill(cx.style(Token::Background)), page])
    }
}
