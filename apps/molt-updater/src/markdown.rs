//! Maps pulldown-cmark block structure onto Slint elements.
//!
//! Slint's `StyledText` renders inline Markdown (bold, italic, strike, inline code,
//! links) but rejects headings, code blocks and quotes. So blocks come from
//! pulldown-cmark here, and each block's inline content is re-serialised as
//! Markdown and handed to `StyledText::from_markdown`.

use crate::ui::MdBlock;
use pulldown_cmark::{CodeBlockKind, Event, HeadingLevel, Options, Parser, Tag, TagEnd};
use slint::StyledText;

#[derive(Default)]
struct Pending {
    kind: i32,
    marker: String,
    inline: String,
    plain: String,
}

fn escape(text: &str, out: &mut String) {
    for c in text.chars() {
        if matches!(
            c,
            '\\' | '*' | '_' | '[' | ']' | '`' | '~' | '<' | '>' | '#'
        ) {
            out.push('\\');
        }
        out.push(c);
    }
}

pub fn to_blocks(src: &str) -> Vec<MdBlock> {
    let mut out = Vec::new();
    let mut cur: Option<Pending> = None;
    // Stack of list counters: None = bullet, Some(n) = next ordered number.
    let mut lists: Vec<Option<u64>> = Vec::new();
    let mut in_quote = false;
    let mut link_stack: Vec<String> = Vec::new();

    let flush = |cur: &mut Option<Pending>, out: &mut Vec<MdBlock>| {
        if let Some(p) = cur.take() {
            let text = StyledText::from_markdown(&p.inline)
                .unwrap_or_else(|_| StyledText::from_plain_text(&p.plain));
            out.push(MdBlock {
                kind: p.kind,
                text,
                plain: p.plain.trim_end().into(),
                marker: p.marker.into(),
            });
        }
    };

    for ev in Parser::new_ext(src, Options::ENABLE_STRIKETHROUGH) {
        match ev {
            Event::Start(Tag::Heading { level, .. }) => {
                flush(&mut cur, &mut out);
                let kind = if level == HeadingLevel::H1 { 1 } else { 2 };
                cur = Some(Pending {
                    kind,
                    ..Default::default()
                });
            }
            Event::Start(Tag::Paragraph) => {
                // Paragraphs inside list items continue the item.
                if cur.as_ref().is_none_or(|p| p.kind != 4) {
                    flush(&mut cur, &mut out);
                    let kind = if in_quote { 5 } else { 0 };
                    cur = Some(Pending {
                        kind,
                        ..Default::default()
                    });
                }
            }
            Event::Start(Tag::List(start)) => {
                flush(&mut cur, &mut out);
                lists.push(start);
            }
            Event::End(TagEnd::List(_)) => {
                flush(&mut cur, &mut out);
                lists.pop();
            }
            Event::Start(Tag::Item) => {
                flush(&mut cur, &mut out);
                let marker = match lists.last_mut() {
                    Some(Some(n)) => {
                        *n += 1;
                        format!("{}.", *n - 1)
                    }
                    _ => "•".to_string(),
                };
                cur = Some(Pending {
                    kind: 4,
                    marker,
                    ..Default::default()
                });
            }
            Event::Start(Tag::BlockQuote(_)) => {
                flush(&mut cur, &mut out);
                in_quote = true;
            }
            Event::End(TagEnd::BlockQuote(_)) => {
                flush(&mut cur, &mut out);
                in_quote = false;
            }
            Event::Start(Tag::CodeBlock(kind)) => {
                flush(&mut cur, &mut out);
                let _lang = match kind {
                    CodeBlockKind::Fenced(l) => l.to_string(),
                    CodeBlockKind::Indented => String::new(),
                };
                cur = Some(Pending {
                    kind: 3,
                    ..Default::default()
                });
            }
            Event::End(
                TagEnd::Heading(_) | TagEnd::Paragraph | TagEnd::CodeBlock | TagEnd::Item,
            ) => {
                if cur.as_ref().is_some_and(|p| p.kind != 4)
                    || matches!(ev, Event::End(TagEnd::Item))
                {
                    flush(&mut cur, &mut out);
                }
            }
            Event::Start(Tag::Strong) | Event::End(TagEnd::Strong) => push(&mut cur, "**"),
            Event::Start(Tag::Emphasis) | Event::End(TagEnd::Emphasis) => push(&mut cur, "*"),
            Event::Start(Tag::Strikethrough) | Event::End(TagEnd::Strikethrough) => {
                push(&mut cur, "~~")
            }
            Event::Start(Tag::Link { dest_url, .. }) => {
                link_stack.push(dest_url.to_string());
                push(&mut cur, "[");
            }
            Event::End(TagEnd::Link) => {
                let url = link_stack.pop().unwrap_or_default();
                push(&mut cur, &format!("]({url})"));
            }
            Event::Text(t) => {
                if let Some(p) = cur.as_mut() {
                    if p.kind == 3 {
                        p.inline.push_str(&t);
                    } else {
                        escape(&t, &mut p.inline);
                    }
                    p.plain.push_str(&t);
                }
            }
            Event::Code(t) => {
                if let Some(p) = cur.as_mut() {
                    p.inline.push('`');
                    p.inline.push_str(&t);
                    p.inline.push('`');
                    p.plain.push_str(&t);
                }
            }
            Event::SoftBreak | Event::HardBreak => {
                if let Some(p) = cur.as_mut() {
                    p.inline.push(' ');
                    p.plain.push(' ');
                }
            }
            _ => {}
        }
    }
    flush(&mut cur, &mut out);
    out
}

fn push(cur: &mut Option<Pending>, s: &str) {
    if let Some(p) = cur.as_mut() {
        p.inline.push_str(s);
    }
}
