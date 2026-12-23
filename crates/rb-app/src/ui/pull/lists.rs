//! The two lists of reviews, as GitHub lists pull requests: Self reviews,
//! where rb reviews your own change, and External reviews, the pull
//! requests people asked you to review. One search bar filters both, with
//! suggestions as you type; tags show as labels; the name at the top keeps
//! the list to one repository.

use super::*;
use crate::api::StackRow;
use crate::model::PullsMenu;
use gpui_kit::component::input::Input;
use rb_query::{Kind, Query, Status, Suggestion};

/// A tag key's colour, the same wherever it shows.
pub(crate) fn key_color(key: &str) -> u32 {
    const COLORS: [u32; 6] = [ACCENT, 0xDB61A2, SUCCESS, ATTENTION, DONE, 0x39C5CF];
    let sum = key
        .to_lowercase()
        .bytes()
        .fold(0u32, |a, b| a.wrapping_mul(31).wrapping_add(b as u32));
    COLORS[(sum as usize) % COLORS.len()]
}

/// A tag as a label: its key faint, then its value, and a chip mark when
/// an agent added it.
pub(crate) fn tag_chip(id: impl Into<SharedString>, key: &str, value: &str, agent: bool) -> Button {
    let color = key_color(key);
    div()
        .id(id.into())
        .test_support()
        .aria_label(rb_query::tag_word(key, value))
        .flex_none()
        .px(px(7.))
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(2.))
        .rounded_full()
        .border_1()
        .border_color(tint(color, 0.5))
        .bg(tint(color, 0.12))
        .text_color(ink(color))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .when(agent, |d| d.child(octicon("cpu", color).size(px(12.))))
        .child(div().opacity(0.75).child(format!("{key}:")))
        .child(value.to_string())
}

/// Where a review sits in its stack: `2/3`, 1 being the bottom.
pub(crate) fn stack_pill(stack: &StackRow) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(7.))
        .h(px(20.))
        .flex()
        .items_center()
        .gap(px(4.))
        .rounded_full()
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(CONTROL))
        .text_color(ink(FG_MUTED))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(octicon("stack", FG_MUTED).size(px(12.)))
        .child(if stack.repos > 1 {
            format!("{}/{} · {} repos", stack.position, stack.size, stack.repos)
        } else {
            format!("{}/{}", stack.position, stack.size)
        })
}

/// GitHub's pending mark: comments waiting to go with a review.
pub(crate) fn pending(text: impl Into<SharedString>) -> impl IntoElement {
    label(text, ATTENTION)
}

/// Which list a page belongs to: the search's for the list, the review's
/// for a review.
fn list_kind(state: &State, row: Option<&ReviewRow>) -> Option<Kind> {
    match state.view {
        View::Editor => None,
        View::Pulls | View::Comments => Query::parse(&state.pulls_filter()).kind(),
        _ => row.map(|r| if r.external() { Kind::External } else { Kind::Own }),
    }
}

/// The repository's tabs: Code, and the two lists with their open reviews.
pub(crate) fn tabs(state: &State, row: Option<&ReviewRow>, send: &Send) -> impl IntoElement {
    let counts = state.pulls_counts();
    let kind = list_kind(state, row);
    div()
        .h(px(48.))
        .px(px(16.))
        .flex()
        .items_end()
        .gap(px(8.))
        .child(repo_tab(
            "tab-code",
            "Code",
            "code",
            None,
            state.view == View::Editor,
            send(Action::ShowView(View::Editor)),
        ))
        .child(repo_tab(
            "tab-self",
            "Self reviews",
            "person",
            Some(counts.own),
            kind == Some(Kind::Own),
            send(Action::PullsKind(Kind::Own)),
        ))
        .child(repo_tab(
            "tab-external",
            "External reviews",
            "people",
            Some(counts.external),
            kind == Some(Kind::External),
            send(Action::PullsKind(Kind::External)),
        ))
}

/// A press on a menu's own button: opens it, unless the same press just
/// closed it.
fn menu_toggle(me: &WeakEntity<Workbench>, menu: PullsMenu) -> OnClick {
    let me = me.clone();
    Box::new(move |e: &ClickEvent, _: &mut Window, cx: &mut App| {
        cx.stop_propagation();
        me.update(cx, |this, cx| {
            let closed = this.pulls_menu_closed.take();
            let down = match e {
                ClickEvent::Mouse(m) => Some(m.down.position),
                _ => None,
            };
            if closed.is_some_and(|(was, at)| was == menu && Some(at) == down) {
                return;
            }
            this.send(Action::PullsMenu(Some(menu)), cx)
        })
        .ok();
    })
}

/// Closes a menu on a press outside it.
fn menu_close(me: &WeakEntity<Workbench>) -> impl Fn(&MouseDownEvent, &mut Window, &mut App) + 'static {
    let me = me.clone();
    move |e: &MouseDownEvent, _: &mut Window, cx: &mut App| {
        me.update(cx, |this, cx| {
            if let Some(open) = this.read(|s| s.pulls_menu) {
                this.pulls_menu_closed.set(Some((open, e.position)));
                this.send(Action::PullsMenu(None), cx)
            }
        })
        .ok();
    }
}

fn panel(id: &'static str, label: &'static str, width: f32) -> Button {
    div()
        .id(id)
        .test_support()
        .occlude()
        .role(Role::Menu)
        .aria_label(label)
        .w(px(width))
        .max_h(px(440.))
        .overflow_y_scroll()
        .py(px(6.))
        .flex()
        .flex_col()
        .rounded(px(12.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_MUTED))
        .shadow_lg()
        .text_size(px(14.))
}

fn menu_item(id: impl Into<SharedString>, icon: &'static str, on: bool, on_click: OnClick) -> Button {
    div()
        .id(id.into())
        .test_support()
        .role(Role::MenuItem)
        .mx(px(6.))
        .min_h(px(32.))
        .px(px(8.))
        .py(px(4.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(6.))
        .when(on, |d| d.bg(ink(CONTROL_HOVER)))
        .cursor_pointer()
        .hover(|s| s.bg(ink(CONTROL_HOVER)))
        .on_click(on_click)
        .child(octicon(icon, FG_MUTED))
}

fn heading(text: impl Into<SharedString>) -> impl IntoElement {
    div()
        .px(px(14.))
        .pt(px(6.))
        .pb(px(4.))
        .text_size(px(12.))
        .font_weight(FontWeight::SEMIBOLD)
        .text_color(ink(FG_MUTED))
        .child(text.into())
}

fn divider() -> impl IntoElement {
    div().my(px(4.)).h(px(1.)).bg(ink(BORDER))
}

/// The name at the top: the repository the page is in. On the lists it
/// picks the repository, or all of them.
pub(crate) fn crumb(state: &State, row: Option<&ReviewRow>, send: &Send, me: &WeakEntity<Workbench>) -> AnyElement {
    let name_part = |repo: &str| -> (Option<String>, String) {
        match repo.split_once('/') {
            Some((owner, name)) => (Some(owner.to_string()), name.to_string()),
            None => (None, repo.to_string()),
        }
    };
    let words = |owner: Option<String>, name: String| {
        div()
            .flex()
            .items_center()
            .gap(px(6.))
            .when_some(owner, |d, owner| {
                d.child(owner).child(div().text_color(ink(FG_MUTED)).child("/"))
            })
            .child(div().font_weight(FontWeight::SEMIBOLD).child(name))
    };
    let bar = |id: &'static str| {
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .ml(px(4.))
            .px(px(6.))
            .h(px(32.))
            .flex()
            .items_center()
            .gap(px(4.))
            .rounded(px(6.))
            .text_size(px(14.))
            .cursor_pointer()
            .hover(|s| s.bg(ink(CONTROL_HOVER)))
    };
    if matches!(state.view, View::Pulls | View::Comments) {
        let open = state.pulls_menu == Some(PullsMenu::Repos);
        let shown = match &state.pulls_repo {
            Some(repo) => {
                let (owner, name) = name_part(repo);
                words(owner, name)
            }
            None => words(None, "All repositories".into()),
        };
        return div()
            .relative()
            .child(
                bar("repo-picker")
                    .aria_label("Pick a repository")
                    .when(open, |d| d.bg(ink(CONTROL)))
                    .on_click(menu_toggle(me, PullsMenu::Repos))
                    .child(shown)
                    .child(octicon("triangle-down", FG_MUTED)),
            )
            .when(open, |d| {
                d.child(
                    div()
                        .absolute()
                        .top(px(38.))
                        .left_0()
                        .child(deferred(anchored().child(repos_menu(state, send, me))).with_priority(2)),
                )
            })
            .into_any_element();
    }
    let repo = row.map(ReviewRow::slug).filter(|s| !s.is_empty());
    match repo {
        Some(repo) => {
            let (owner, name) = name_part(&repo);
            bar("repo-crumb")
                .aria_label(format!("Reviews in {repo}"))
                .on_click(send(Action::PullsRepo(Some(repo.clone()))))
                .child(words(owner, name))
                .into_any_element()
        }
        None => bar("repo-crumb")
            .aria_label("Every review")
            .on_click(send(Action::PullsRepo(None)))
            .child(words(None, "rb".into()))
            .into_any_element(),
    }
}

fn repos_menu(state: &State, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let repos = state.repositories();
    let total: usize = repos.iter().map(|(_, n)| n).sum();
    let count = |n: usize| {
        div()
            .text_size(px(12.))
            .text_color(ink(FG_MUTED))
            .child(format!("{n} open"))
    };
    panel("repos-menu", "Repositories", 360.)
        .on_mouse_down_out(menu_close(me))
        .child(heading("Repositories"))
        .child(
            menu_item(
                "repo-all",
                "stack",
                state.pulls_repo.is_none(),
                send(Action::PullsRepo(None)),
            )
            .child(
                div()
                    .flex_1()
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("All repositories"),
            )
            .child(count(total)),
        )
        .child(divider())
        .children(repos.into_iter().map(|(slug, n)| {
            let local = slug.starts_with("local/");
            let on = state
                .pulls_repo
                .as_deref()
                .is_some_and(|r| r.eq_ignore_ascii_case(&slug));
            menu_item(
                format!("repo-{slug}"),
                if local { "file-directory-fill" } else { "repo" },
                on,
                send(Action::PullsRepo(Some(slug.clone()))),
            )
            .child(div().flex_1().min_w_0().overflow_hidden().text_ellipsis().child(slug))
            .child(count(n))
        }))
}

/// Every review in the lists the filter picks.
pub(crate) fn page(workbench: &Workbench, state: &State, send: &Send, me: &WeakEntity<Workbench>) -> AnyElement {
    let shown = state.pulls_shown();
    let counts = state.pulls_counts();
    let filter = state.pulls_filter();
    let query = Query::parse(&filter);
    let status = query.status();
    let kind = query.kind();
    let all_repos = state.pulls_repo.is_none();
    let new: usize = shown.iter().map(|r| r.new).sum();
    let place = |id: &'static str, icon: &'static str, n: usize, what: &'static str, s: Status| {
        let on = status == Some(s);
        div()
            .id(id)
            .test_support()
            .role(Role::Button)
            .aria_label(format!("{n} {what}"))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_color(ink(if on { FG } else { FG_MUTED }))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .cursor_pointer()
            .hover(|s| s.text_color(ink(FG)))
            .on_click(send(Action::PullsStatus(s)))
            .child(octicon(icon, if on { FG } else { FG_MUTED }))
            .child(format!("{n} {what}"))
    };
    let empty_hint = match (kind, status) {
        (Some(Kind::External), Some(Status::Open)) => {
            "Add one with New review, or rb pr owner/repo#12 in a terminal. Agents can add them too."
        }
        (Some(Kind::Own), Some(Status::Open)) => {
            "Run rb submit in a repository, or ask your agent to, and the pull request shows here."
        }
        _ => "Nothing matches this search. Try fewer words, or clear it.",
    };
    let on_comments = state.view == View::Comments;
    let top = div()
        .flex()
        .items_center()
        .gap(px(8.))
        .child(super::comments::switch(state, send))
        .child(search(workbench, state, send, me))
        .map(|d| {
            if on_comments {
                d.child(button(
                    "copy-list-link",
                    "Copy link",
                    Some("link"),
                    send(copy_list_link(state)),
                ))
            } else {
                d.child(new_review(workbench, state, send, me))
            }
        });
    let frame = div()
        .w_full()
        .max_w(px(1280.))
        .mx_auto()
        .px(px(32.))
        .py(px(24.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(top);
    if on_comments {
        return frame
            .child(super::comments::body(workbench, state, send))
            .into_any_element();
    }
    frame
        .children(
            state
                .pulls_order_note()
                .map(|(placed, skipped, unread)| super::comments::order_note(&placed, &skipped, unread, send)),
        )
        .child(
            div()
                .rounded(px(6.))
                .border_1()
                .border_color(ink(BORDER))
                .overflow_hidden()
                .child(
                    div()
                        .h(px(52.))
                        .px(px(16.))
                        .flex()
                        .items_center()
                        .gap(px(16.))
                        .bg(ink(BG_MUTED))
                        .child(place(
                            "show-open",
                            "git-pull-request",
                            counts.open,
                            "Open",
                            Status::Open,
                        ))
                        .child(place("show-closed", "check", counts.closed, "Closed", Status::Closed))
                        .child(place(
                            "show-archived",
                            "archive",
                            counts.archived,
                            "Archived",
                            Status::Archived,
                        ))
                        .when(new > 0, |d| {
                            d.child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_color(ink(FG_MUTED))
                                    .child(octicon("comment", FG_MUTED))
                                    .child(crate::model::plural(new, "new comment")),
                            )
                        })
                        .child(div().flex_1())
                        .children(["Author", "Tags", "Stack", "Sort"].map(|what| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .text_color(ink(FG_MUTED))
                                .child(what)
                                .child(octicon("triangle-down", FG_MUTED))
                        })),
                )
                .when(shown.is_empty(), |d| {
                    d.child(
                        div()
                            .id("pulls-empty")
                            .test_support()
                            .py(px(48.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .border_t_1()
                            .border_color(ink(BORDER))
                            .child(octicon("git-pull-request", FG_MUTED).size(px(24.)))
                            .child(
                                div()
                                    .text_size(px(20.))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child("No reviews here"),
                            )
                            .child(div().text_color(ink(FG_MUTED)).child(empty_hint)),
                    )
                })
                .children(shown.iter().enumerate().map(|(i, r)| pull_row(i, r, all_repos, send))),
        )
        .child(
            div()
                .flex()
                .justify_center()
                .gap(px(4.))
                .text_size(px(14.))
                .text_color(ink(FG_MUTED))
                .child(octicon("light-bulb", FG_MUTED))
                .child(div().font_weight(FontWeight::SEMIBOLD).child("ProTip!"))
                .child(
                    "Type a tag such as jira:SYNC-412, or any word, and rb link --filter gives agents the same list.",
                ),
        )
        .into_any_element()
}

/// The search bar, with what it suggests for the word being typed.
fn search(workbench: &Workbench, state: &State, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let suggestions = if state.pulls_suggest {
        state.suggestions()
    } else {
        Vec::new()
    };
    div()
        .flex_1()
        .relative()
        .child(
            div()
                .h(px(32.))
                .flex()
                .rounded(px(6.))
                .border_1()
                .border_color(ink(if state.pulls_suggest { ACCENT } else { BORDER }))
                .child(
                    div()
                        .id("pulls-filters")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Filters")
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .bg(ink(CONTROL))
                        .border_r_1()
                        .border_color(ink(BORDER))
                        .rounded_l(px(6.))
                        .font_weight(FontWeight::MEDIUM)
                        .cursor_pointer()
                        .on_click(send(Action::PullsSuggest(true)))
                        .child("Filters")
                        .child(octicon("triangle-down", FG_MUTED)),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .bg(ink(BG))
                        .rounded_r(px(6.))
                        .child(octicon("search", FG_MUTED))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .child(Input::new(&workbench.pulls_search).id("pulls-search").appearance(false)),
                        ),
                ),
        )
        .when(!suggestions.is_empty(), |d| {
            d.child(
                div()
                    .absolute()
                    .top(px(36.))
                    .left(px(96.))
                    .child(deferred(anchored().child(suggest_panel(suggestions, send, me))).with_priority(2)),
            )
        })
}

fn suggest_panel(suggestions: Vec<Suggestion>, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let me = me.clone();
    let close = move |_: &MouseDownEvent, _: &mut Window, cx: &mut App| {
        me.update(cx, |this, cx| this.send(Action::PullsSuggest(false), cx))
            .ok();
    };
    let mut keys: Vec<AnyElement> = Vec::new();
    let mut words: Vec<AnyElement> = Vec::new();
    let mut reviews: Vec<AnyElement> = Vec::new();
    let mut word_key: Option<String> = None;
    for (i, s) in suggestions.into_iter().enumerate() {
        let pick = send(Action::PullsPick(s.clone()));
        match &s {
            Suggestion::Key { key, count } => keys.push(
                div()
                    .id(SharedString::from(format!("suggest-{i}")))
                    .test_support()
                    .role(Role::MenuItem)
                    .aria_label(format!("{key}:"))
                    .cursor_pointer()
                    .on_click(pick)
                    .child(
                        tag_chip(format!("suggest-key-{i}"), key, "", false)
                            .when(*count > 0, |d| d.child(div().opacity(0.6).child(format!(" {count}")))),
                    )
                    .into_any_element(),
            ),
            Suggestion::Word { key, value, count } => {
                if word_key.is_none() {
                    word_key = Some(key.clone());
                }
                let tagged = !matches!(key.as_str(), "is" | "repo" | "number" | "author" | "session" | "sort");
                words.push(
                    menu_item(
                        format!("suggest-{i}"),
                        if tagged { "tag" } else { "filter" },
                        i == 0,
                        pick,
                    )
                    .aria_label(rb_query::tag_word(key, value))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .child(div().text_color(ink(FG_MUTED)).child(format!("{key}:")))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(value.clone())),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(ink(FG_MUTED))
                            .child(crate::model::plural(*count, "review")),
                    )
                    .into_any_element(),
                );
            }
            Suggestion::Review { number, title, repo } => reviews.push(
                menu_item(format!("suggest-{i}"), "git-pull-request", i == 0, pick)
                    .aria_label(title.clone())
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .overflow_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(title.clone()),
                    )
                    .child(
                        div()
                            .text_size(px(12.))
                            .text_color(ink(FG_MUTED))
                            .child(format!("#{number} · {repo}")),
                    )
                    .into_any_element(),
            ),
        }
    }
    let has_words = !words.is_empty();
    let has_reviews = !reviews.is_empty();
    let has_keys = !keys.is_empty();
    panel("pulls-suggestions", "Suggestions", 560.)
        .on_mouse_down_out(close)
        .when(has_words, |d| {
            d.child(heading(match &word_key {
                Some(k) if k != "is" => format!("{k} values"),
                _ => "Filters".to_string(),
            }))
            .children(words)
        })
        .when(has_reviews, |d| {
            d.when(has_words, |d| d.child(divider()))
                .child(heading("Reviews"))
                .children(reviews)
        })
        .when(has_keys, |d| {
            d.when(has_words || has_reviews, |d| d.child(divider()))
                .child(heading("Keys"))
                .child(
                    div()
                        .px(px(14.))
                        .pb(px(8.))
                        .flex()
                        .flex_wrap()
                        .gap(px(6.))
                        .children(keys),
                )
        })
}

/// New review: which list it goes to, and a pull request or a folder.
fn new_review(workbench: &Workbench, state: &State, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
    let open = state.pulls_menu == Some(PullsMenu::NewReview);
    let choice = |id: &'static str, on: bool, title: &'static str, about: &'static str, external: bool| {
        div()
            .id(id)
            .test_support()
            .role(Role::RadioButton)
            .aria_label(title)
            .px(px(14.))
            .py(px(6.))
            .flex()
            .gap(px(10.))
            .cursor_pointer()
            .on_click(send(Action::NewReviewExternal(external)))
            .child(
                div()
                    .mt(px(3.))
                    .size(px(16.))
                    .flex_none()
                    .rounded_full()
                    .border_color(ink(if on { ACCENT } else { 0x6E7681 }))
                    .map(|d| if on { d.border_4() } else { d.border_1() }),
            )
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(about)),
            )
    };
    let adding = state.new_review.adding;
    div()
        .relative()
        .flex_none()
        .child(
            primary("new-review", "New review", None, menu_toggle(me, PullsMenu::NewReview))
                .child(octicon("triangle-down", 0xFFFFFF)),
        )
        .when(open, |d| {
            d.child(
                div().absolute().top(px(38.)).right_0().child(
                    deferred(
                        anchored().child(
                            panel("new-review-menu", "New review", 420.)
                                .on_mouse_down_out(menu_close(me))
                                .child(heading("Add it to"))
                                .child(choice(
                                    "new-self",
                                    !state.new_review.external,
                                    "Self reviews",
                                    "rb reviews your own change.",
                                    false,
                                ))
                                .child(choice(
                                    "new-external",
                                    state.new_review.external,
                                    "External reviews",
                                    "Someone asked you to review it. Your comments wait until you post them.",
                                    true,
                                ))
                                .child(divider())
                                .child(
                                    div()
                                        .px(px(14.))
                                        .py(px(6.))
                                        .flex()
                                        .flex_col()
                                        .gap(px(8.))
                                        .child(
                                            div()
                                                .h(px(32.))
                                                .px(px(8.))
                                                .flex()
                                                .items_center()
                                                .rounded(px(6.))
                                                .border_1()
                                                .border_color(ink(BORDER))
                                                .bg(ink(BG))
                                                .child(
                                                    div().flex_1().min_w_0().child(
                                                        Input::new(&workbench.new_review_input)
                                                            .id("new-review-target")
                                                            .appearance(false),
                                                    ),
                                                ),
                                        )
                                        .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(
                                            "A pull request's link, owner/repo#12, or a folder on this computer.",
                                        ))
                                        .child(div().flex().justify_end().child(primary(
                                            "add-review",
                                            if adding { "Adding…" } else { "Add review" },
                                            None,
                                            send(Action::AddReview),
                                        ))),
                                ),
                        ),
                    )
                    .with_priority(2),
                ),
            )
        })
}

/// One review in a list, as GitHub's row for a pull request.
fn pull_row(i: usize, r: &ReviewRow, all_repos: bool, send: &Send) -> impl IntoElement {
    let title = r.title.clone().unwrap_or_else(|| r.name.clone());
    let status = r.status();
    let (icon, color) = match status {
        Status::Open => ("git-pull-request", SUCCESS),
        Status::Closed => ("git-pull-request-closed", DANGER),
        Status::Archived => ("archive", FG_MUTED),
    };
    let mut meta = format!("#{} opened {} by {}", r.number, ago(r.opened_at), author_of(r));
    if let Some(github) = r.github() {
        meta.push_str(&format!(" · review of {github}"));
    } else if let Some(branch) = &r.branch {
        meta.push_str(&format!(" · {branch} into {}", r.base));
    }
    match r.open {
        Some(0) => meta.push_str(" · every file viewed"),
        Some(n) => meta.push_str(&format!(" · {} to view", crate::model::plural(n, "file"))),
        None => {}
    }
    let slug = r.slug();
    div()
        .id(SharedString::from(format!("pull-row-{i}")))
        .test_support()
        .role(Role::Link)
        .aria_label(title.clone())
        .px(px(16.))
        .py(px(8.))
        .flex()
        .gap(px(8.))
        .border_t_1()
        .border_color(ink(BORDER))
        .cursor_pointer()
        .hover(|s| s.bg(ink(BG_MUTED)))
        .on_click(send(Action::OpenPull(r.name.clone())))
        .child(div().pt(px(4.)).child(octicon(icon, color)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .flex()
                .flex_col()
                .gap(px(2.))
                .child(
                    div()
                        .flex()
                        .flex_wrap()
                        .items_center()
                        .gap(px(6.))
                        .when(all_repos && !slug.is_empty(), |d| {
                            d.child(
                                div()
                                    .id(SharedString::from(format!("pull-row-repo-{i}")))
                                    .test_support()
                                    .role(Role::Link)
                                    .aria_label(format!("Reviews in {slug}"))
                                    .text_size(px(16.))
                                    .text_color(ink(FG_MUTED))
                                    .hover(|s| s.text_color(ink(ACCENT)))
                                    .on_click(send(Action::PullsRepo(Some(slug.clone()))))
                                    .child(slug.clone()),
                            )
                        })
                        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .when(r.new > 0, |d| d.child(label(format!("{} new", r.new), ACCENT)))
                        .when(r.pending > 0, |d| d.child(pending(format!("{} pending", r.pending))))
                        .when(r.local, |d| d.child(label("local", 0x8B949E)))
                        .when(r.github().is_some(), |d| d.child(label("github", DONE)))
                        .when_some(r.stack.as_ref(), |d, stack| d.child(stack_pill(stack)))
                        .children(r.tags.iter().enumerate().map(|(n, t)| {
                            tag_chip(format!("pull-row-{i}-tag-{n}"), &t.key, &t.value, t.meta.is_some())
                                .role(Role::Link)
                                .cursor_pointer()
                                .on_click(send(Action::FilterTag(t.key.clone(), t.value.clone())))
                        }))
                        .children(sessions::chip(
                            format!("pull-row-chip-{i}"),
                            r.opened_meta.as_ref(),
                            send,
                        ))
                        .when(r.sessions > 1, |d| {
                            d.child(
                                div()
                                    .text_size(px(12.))
                                    .text_color(ink(FG_MUTED))
                                    .child(format!("+{} more", crate::model::plural(r.sessions - 1, "session"))),
                            )
                        }),
                )
                .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(meta)),
        )
        .when(r.comments > 0, |d| {
            d.child(
                div()
                    .flex_none()
                    .pt(px(4.))
                    .flex()
                    .items_start()
                    .gap(px(4.))
                    .text_size(px(12.))
                    .text_color(ink(FG_MUTED))
                    .child(octicon("comment", FG_MUTED))
                    .child(r.comments.to_string()),
            )
        })
}

/// Copies the list's address, as rb web serves it.
fn copy_list_link(state: &State) -> Action {
    let origin = state
        .reviews_all()
        .iter()
        .find_map(|r| r.link.clone())
        .and_then(|link| {
            let start = link.find("://")? + 3;
            let end = link[start..].find('/').map_or(link.len(), |i| start + i);
            Some(link[..end].to_string())
        })
        .unwrap_or_else(|| "http://localhost:7420".to_string());
    let link = format!("{origin}{}", state.route().address());
    Action::Copy {
        notice: format!("Copied {link}."),
        text: link,
    }
}
