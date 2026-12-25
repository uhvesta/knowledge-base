//! About this review: the pull request's description, and the notes,
//! links, files and Knowledge Base notes attached to say what it's for.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Workbench, ago, markdown};
use crate::model::{Action, State};
use crate::theme::*;

pub fn view(state: &State, cx: &mut Context<Workbench>) -> AnyElement {
    let Some(detail) = state.detail() else {
        return div()
            .p(px(20.))
            .text_color(color(MUTED))
            .child("Reading the review…")
            .into_any_element();
    };
    let review = &detail.review;
    let items = crate::model::context(detail);
    let facts: Vec<String> = [
        review.repo.clone(),
        review.branch.clone().map(|b| format!("{b} → {}", review.base)),
        Some(crate::model::plural(detail.files.len(), "changed file")),
        Some(crate::model::plural(state.open_comments(), "open comment")),
    ]
    .into_iter()
    .flatten()
    .collect();
    div()
        .id("about")
        .test_support()
        .role(Role::Article)
        .aria_label("About this review")
        .flex_1()
        .min_h_0()
        .overflow_y_scroll()
        .child(
            div()
                .max_w(px(820.))
                .mx_auto()
                .px(px(32.))
                .py(px(24.))
                .flex()
                .flex_col()
                .gap(px(18.))
                .child(
                    div()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .text_size(px(20.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(color(BRIGHT))
                                .child(review.label()),
                        )
                        .child(div().text_color(color(MUTED)).child(facts.join(" · "))),
                )
                .when(items.is_empty(), |d| {
                    d.child(div().text_color(color(MUTED)).child(if state.piece {
                        "It has no description."
                    } else {
                        "Nothing is attached yet. `rb context add` attaches a note, link or file."
                    }))
                })
                .children(items.into_iter().map(|item| {
                    let id = item.id;
                    let removable = item.kind != "description";
                    div()
                        .id(SharedString::from(format!("context-{id}")))
                        .test_support()
                        .role(Role::Group)
                        .aria_label(item.heading())
                        .flex()
                        .flex_col()
                        .gap(px(8.))
                        .p(px(16.))
                        .rounded(px(6.))
                        .bg(color(WIDGET))
                        .border_1()
                        .border_color(color(BORDER))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .child(markdown::avatar(&item.author, 20.))
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .flex()
                                        .flex_col()
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(color(BRIGHT))
                                                .child(item.heading()),
                                        )
                                        .child(div().text_size(px(11.5)).text_color(color(MUTED)).child(format!(
                                            "{} · {}",
                                            item.byline(),
                                            ago(item.at)
                                        ))),
                                )
                                .when(removable, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("detach-{id}")))
                                            .test_support()
                                            .role(Role::Button)
                                            .aria_label("Take it off")
                                            .px(px(6.))
                                            .rounded(px(4.))
                                            .text_size(px(12.))
                                            .text_color(color(MUTED))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(color(HOVER)))
                                            .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| {
                                                this.send(Action::Detach(id), cx)
                                            }))
                                            .child("Remove"),
                                    )
                                }),
                        )
                        .when(item.kind == "file", |d| {
                            let lang = kb_app::syntax::language(item.target.as_deref().unwrap_or(""));
                            let text = item.text().to_string();
                            if lang == "markdown" {
                                d.child(markdown::view(&text))
                            } else {
                                d.child(
                                    div()
                                        .p(px(8.))
                                        .rounded(px(4.))
                                        .bg(color(EDITOR))
                                        .font_family(crate::skin::mono())
                                        .text_size(px(12.))
                                        .max_h(px(360.))
                                        .overflow_hidden()
                                        .child(StyledText::new(text.clone()).with_highlights(highlights(lang, &text))),
                                )
                            }
                        })
                        .when(item.kind != "file" && !item.text().is_empty(), |d| {
                            d.child(markdown::view(item.text()))
                        })
                })),
        )
        .into_any_element()
}
