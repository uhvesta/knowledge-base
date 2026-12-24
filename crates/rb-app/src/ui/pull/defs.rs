//! A definition shown under the line its name is on, as ⌥-click shows it:
//! in Files changed, in Unified and Split, and in the editor's diff. Its
//! header says where the definition is and whether this review changed
//! it, with Go to definition and Close; the code under it is a few lines
//! around the definition, as the file is now, or for a removed line, as it
//! was before the change.

use super::*;
use crate::model::{DefPeek, Place};

/// Lines shown above the definition, and in all.
const ABOVE: usize = 3;
const SHOWN: usize = 12;

/// What the review did to the file a definition is in.
fn badge(detail: Option<&Detail>, place: &Place) -> (String, u32) {
    if place.side == Side::Base {
        return ("as it was before the change".into(), FG_MUTED);
    }
    match detail.and_then(|d| d.files.iter().find(|f| f.path == place.path)) {
        Some(f) if f.status == Status::Added => ("in this review · added".into(), SUCCESS),
        Some(_) => ("in this review · changed".into(), ATTENTION),
        None => ("not changed in this review".into(), FG_MUTED),
    }
}

/// The panel, for a peek asked on `path`.
pub(crate) fn peek_box(state: &State, send: &Send) -> Option<AnyElement> {
    let peek = state.def_peek.as_ref()?;
    Some(card(state, peek, send).into_any_element())
}

fn card(state: &State, peek: &DefPeek, send: &Send) -> impl IntoElement {
    let place = peek.places.get(peek.at);
    let key = |s: &str| {
        div()
            .ml(px(6.))
            .text_color(ink(FG_MUTED))
            .text_size(px(11.))
            .child(s.to_string())
    };
    let mut head = div()
        .px(px(12.))
        .py(px(6.))
        .flex()
        .items_center()
        .gap(px(8.))
        .bg(ink(BG_MUTED))
        .border_b_1()
        .border_color(ink(BORDER))
        .child(
            div()
                .font_family(kb_app::theme::mono())
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(ink(FG))
                .child(peek.word.word.clone()),
        );
    if let Some(place) = place {
        let (text, colour) = badge(state.detail(), place);
        head = head
            .child(
                div()
                    .id("def-peek-where")
                    .test_support()
                    .text_color(ink(FG_MUTED))
                    .child(format!("{}:{}", place.path, place.line)),
            )
            .child(
                div()
                    .id("def-peek-badge")
                    .test_support()
                    .px(px(7.))
                    .rounded(px(10.))
                    .border_1()
                    .border_color(ink(colour))
                    .text_color(ink(colour))
                    .text_size(px(11.))
                    .child(text),
            );
    }
    head = head.child(div().flex_1()).when(place.is_some(), |d| {
        d.child(
            primary("def-peek-go", "Go to definition", None, send(Action::DefPeekGo))
                .h(px(26.))
                .px(px(10.))
                .text_size(px(12.))
                .child(key("F12")),
        )
    });
    head = head.child(
        small_button("def-peek-close", "Close", send(Action::CloseDefPeek))
            .h(px(26.))
            .child(key("Esc")),
    );
    // More than one: each to pick.
    let choices = (peek.places.len() > 1).then(|| {
        div()
            .px(px(12.))
            .py(px(4.))
            .flex()
            .flex_wrap()
            .gap(px(6.))
            .border_b_1()
            .border_color(ink(BORDER))
            .child(
                div()
                    .text_color(ink(FG_MUTED))
                    .child(format!("{} definitions:", peek.places.len())),
            )
            .children(peek.places.iter().enumerate().map(|(i, p)| {
                let on = i == peek.at;
                div()
                    .id(SharedString::from(format!("def-peek-place-{i}")))
                    .test_support()
                    .px(px(8.))
                    .rounded(px(6.))
                    .cursor_pointer()
                    .when(on, |d| d.bg(tint(ACCENT, 0.25)))
                    .text_color(ink(if on { FG } else { ACCENT }))
                    .child(format!("{}:{}", p.path, p.line))
                    .on_click(send(Action::DefPeekPick(i)))
            }))
    });
    let body: AnyElement = match place {
        None => note(
            "def-peek-none",
            match state.symbols.as_ref().or(state.base_symbols.as_ref()) {
                Some(k) => crate::model::not_found(&peek.word, &k.0),
                None => format!("No definition found for {}.", peek.word.word),
            },
        ),
        Some(place) => match &peek.text {
            None => note("def-peek-reading", format!("Reading {}…", place.path)),
            Some(Err(e)) => note("def-peek-error", e.clone()),
            Some(Ok(text)) => code(text, place.line, &place.path).into_any_element(),
        },
    };
    let failed = [&state.symbols, &state.base_symbols]
        .into_iter()
        .flatten()
        .map(|k| k.0.failed.as_str())
        .find(|f| !f.is_empty());
    let guess = match failed {
        Some(why) => Some(format!("{why}, so this was found by name.")),
        None => (!state.uh_on())
            .then(|| "uh is off, so this was found by name. Turn uh on in the toolbar to follow names exactly.".into()),
    };
    let guessed = guess.filter(|_| place.is_some()).map(|why| {
        div()
            .px(px(12.))
            .py(px(4.))
            .border_t_1()
            .border_color(ink(BORDER))
            .text_size(px(11.))
            .text_color(ink(FG_MUTED))
            .child(why)
    });
    div()
        .id("def-peek")
        .test_support()
        .font_family(kb_app::theme::sans())
        .whitespace_normal()
        .flex()
        .flex_col()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(ACCENT))
        .bg(ink(BG))
        .overflow_hidden()
        .text_size(px(12.))
        .child(head)
        .children(choices)
        .child(body)
        .children(guessed)
}

fn note(id: &'static str, text: String) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .px(px(12.))
        .py(px(10.))
        .text_color(ink(FG_MUTED))
        .child(crate::ui::select::text("def-peek-note", text))
        .into_any_element()
}

/// A few lines around `line`, numbered, the definition's own marked.
fn code(text: &str, line: u32, path: &str) -> impl IntoElement {
    let language = super::language(path);
    let lines: Vec<&str> = text.lines().collect();
    let at = (line as usize).max(1);
    let start = at.saturating_sub(ABOVE).max(1);
    let end = (start + SHOWN - 1).min(lines.len());
    div()
        .id("def-peek-code")
        .test_support()
        .py(px(4.))
        .flex()
        .flex_col()
        .font_family(kb_app::theme::mono())
        .line_height(px(20.))
        .whitespace_nowrap()
        .children((start..=end).map(|n| {
            let here = n == at;
            let text = lines.get(n - 1).copied().unwrap_or_default();
            div()
                .flex()
                .when(here, |d| d.bg(tint(ATTENTION, 0.18)))
                .child(
                    div()
                        .flex_none()
                        .w(px(52.))
                        .pr(px(10.))
                        .text_right()
                        .text_color(ink(if here { FG } else { FG_MUTED }))
                        .child(n.to_string()),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .text_color(ink(FG))
                        .child(if text.is_empty() {
                            crate::ui::select::text("def-peek-line", crate::ui::select::BLANK)
                        } else {
                            let paint = kb_app::syntax::highlight(&language, text)
                                .into_iter()
                                .map(|(range, token)| (range, super::github_paint(token)));
                            crate::ui::select::styled("def-peek-line", n, text.to_string(), paint)
                        }),
                )
        }))
}
