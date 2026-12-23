//! Comments and attached notes are markdown: paragraphs, lists, quotes and
//! code, drawn in the editor's colours.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_app::markdown::{Block, Link, Span};

use crate::theme::*;

/// `text`'s markdown as blocks, stacked.
pub fn view(text: &str) -> Div {
    let blocks = kb_app::markdown::parse(text);
    div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(blocks.into_iter().enumerate().map(|(i, b)| block(i, b)))
}

fn block(i: usize, block: Block) -> AnyElement {
    match block {
        Block::Heading { level, spans } => div()
            .font_weight(FontWeight::SEMIBOLD)
            .text_size(px(match level {
                1 => 16.,
                2 => 14.5,
                _ => 13.5,
            }))
            .text_color(color(BRIGHT))
            .child(selectable(i, &spans))
            .into_any_element(),
        Block::Paragraph(spans) => div().child(selectable(i, &spans)).into_any_element(),
        Block::Task { done, depth, spans, .. } => div()
            .flex()
            .gap(px(6.))
            .pl(px(depth as f32 * 14.))
            .child(div().flex_none().child(if done { "☑" } else { "☐" }))
            .child(div().min_w_0().child(selectable(i, &spans)))
            .into_any_element(),
        Block::Item { number, depth, spans } => div()
            .flex()
            .gap(px(6.))
            .pl(px(depth as f32 * 14.))
            .child(
                div()
                    .flex_none()
                    .text_color(color(MUTED))
                    .child(number.map_or("•".to_string(), |n| format!("{n}."))),
            )
            .child(div().min_w_0().child(selectable(i, &spans)))
            .into_any_element(),
        Block::Code { lang, text } => {
            let runs = highlights(kb_app::syntax::language(&lang), &text);
            div()
                .p(px(8.))
                .rounded(px(4.))
                .bg(color(0x181818))
                .border_1()
                .border_color(color(BORDER))
                .font_family(kb_app::theme::mono())
                .text_size(px(12.))
                .overflow_x_hidden()
                .child(super::select::styled("md-code", i, text, runs))
                .into_any_element()
        }
        Block::Flowchart { source, .. } => div()
            .p(px(8.))
            .rounded(px(4.))
            .bg(color(0x181818))
            .font_family(kb_app::theme::mono())
            .text_size(px(12.))
            .child(super::select::styled("md-chart", i, source, []))
            .into_any_element(),
        Block::Quote(spans) => div()
            .pl(px(10.))
            .border_l_2()
            .border_color(color(0x4B4B4B))
            .text_color(color(MUTED))
            .child(selectable(i, &spans))
            .into_any_element(),
        Block::Rule => div().h(px(1.)).bg(color(BORDER)).into_any_element(),
        Block::Attachment { name, .. } => div().text_color(color(MUTED)).child(name).into_any_element(),
    }
}

/// Spans as text to select and copy, the `i`th block of its document.
fn selectable(i: usize, spans: &[Span]) -> gpui_kit::base::SelectableText {
    let (text, runs) = runs(spans);
    super::select::styled("md", i, text, runs)
}

/// Spans as one run of text, with bold, italics, code and links styled.
pub fn styled(spans: &[Span]) -> StyledText {
    let (text, runs) = runs(spans);
    StyledText::new(text).with_highlights(runs)
}

fn runs(spans: &[Span]) -> (String, Vec<(std::ops::Range<usize>, HighlightStyle)>) {
    let mut text = String::new();
    let mut runs = Vec::new();
    for span in spans {
        let start = text.len();
        text.push_str(&span.text);
        let mut style = HighlightStyle::default();
        if span.style.bold {
            style.font_weight = Some(FontWeight::BOLD);
        }
        if span.style.italic {
            style.font_style = Some(FontStyle::Italic);
        }
        if span.style.code {
            style.color = Some(color(0xD7BA7D).into());
            style.background_color = Some(alpha(0xFFFFFF, 0.08));
        }
        if span.style.strike {
            style.strikethrough = Some(StrikethroughStyle {
                thickness: px(1.),
                ..StrikethroughStyle::default()
            });
        }
        if matches!(span.link, Some(Link::Url(_) | Link::Note(_) | Link::File(_))) {
            style.color = Some(color(LINK).into());
        }
        if style != HighlightStyle::default() {
            runs.push((start..text.len(), style));
        }
    }
    (text, runs)
}

/// A first letter on a coloured circle, for whoever wrote a message.
pub fn avatar(name: &str, size: f32) -> Div {
    let hues = [0x3794FF, 0xB180D7, 0x89D185, 0xE5A84B, 0xF14C4C, 0x4EC9B0];
    let hash = name
        .bytes()
        .fold(0usize, |h, b| h.wrapping_mul(31).wrapping_add(b as usize));
    let initial = name
        .chars()
        .next()
        .map(|c| c.to_uppercase().to_string())
        .unwrap_or_default();
    div()
        .flex_none()
        .size(px(size))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(color(hues[hash % hues.len()]))
        .text_color(color(0x1F1F1F))
        .text_size(px(size * 0.5))
        .font_weight(FontWeight::BOLD)
        .when(!initial.is_empty(), |d| d.child(initial))
}
