//! The pull request view: rb's reviews drawn the way GitHub draws pull
//! requests, with its skeleton and its dark colours. `/pulls` lists them,
//! and `/pull/7` shows one: its conversation, its commits and its files
//! changed. The Code tab goes back to the editor.

use std::collections::{BTreeMap, BTreeSet};

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use similar::{ChangeTag, TextDiff};

use super::{Workbench, ago, markdown};
use crate::api::{Change, Comment, Detail, ReviewRow, Side, Status, Verdict};
use crate::model::{Action, Command, Composer, State, Text, View};

/// Primer's dark colours, as GitHub's dark theme has them.
pub mod primer {
    pub const BG: u32 = 0x0D1117;
    pub const BG_MUTED: u32 = 0x151B23;
    pub const BG_INSET: u32 = 0x010409;
    pub const FG: u32 = 0xF0F6FC;
    pub const FG_MUTED: u32 = 0x9198A1;
    pub const ACCENT: u32 = 0x4493F8;
    pub const SUCCESS: u32 = 0x3FB950;
    pub const SUCCESS_EMPHASIS: u32 = 0x238636;
    pub const SUCCESS_BORDER: u32 = 0x2EA043;
    pub const DANGER: u32 = 0xF85149;
    pub const ATTENTION: u32 = 0xD29922;
    pub const DONE: u32 = 0xAB7DF8;
    pub const BORDER: u32 = 0x3D444D;
    pub const BORDER_MUTED: u32 = 0x2F353D;
    pub const CONTROL: u32 = 0x212830;
    pub const CONTROL_HOVER: u32 = 0x262C36;
    pub const UNDERLINE: u32 = 0xF78166;
    pub const NEUTRAL_MUTED: u32 = 0x656C76;
}

use primer::*;

fn ink(hex: u32) -> Rgba {
    gpui_kit::rgb(hex)
}

fn tint(hex: u32, a: f32) -> Hsla {
    let mut c: Hsla = ink(hex).into();
    c.a = a;
    c
}

/// An Octicon, 16 pixels.
fn octicon(name: &str, color: u32) -> Svg {
    svg()
        .flex_none()
        .path(SharedString::from(format!("kb/octicon/{name}.svg")))
        .size(px(16.))
        .text_color(ink(color))
}

/// A button, as `test_support` gives it back.
type Button = gpui_kit::base::ObservedElement<Stateful<Div>>;

/// What a click does.
type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Makes a click send an action.
type Send = std::rc::Rc<dyn Fn(Action) -> OnClick>;

fn sender(cx: &mut Context<Workbench>) -> Send {
    let me = cx.entity().downgrade();
    std::rc::Rc::new(move |action: Action| {
        let me = me.clone();
        Box::new(move |_: &ClickEvent, _: &mut Window, cx: &mut App| {
            cx.stop_propagation();
            let action = action.clone();
            me.update(cx, |this, cx| this.send(action, cx)).ok();
        })
    })
}

/// The whole page, for whichever view shows.
pub fn view(workbench: &Workbench, state: &State, cx: &mut Context<Workbench>) -> AnyElement {
    let send = sender(cx);
    let row = state.review.as_deref().and_then(|n| state.review_row(n)).cloned();
    let count = match &state.reviews {
        Some(Ok(r)) => r.reviews.len(),
        _ => 0,
    };
    let body: AnyElement = match state.view {
        View::Pulls | View::Editor => pulls(state, &send),
        _ => match (state.detail(), &row) {
            (Some(detail), Some(row)) => pull(workbench, state, detail, row, &send, cx),
            _ => div()
                .p(px(32.))
                .text_color(ink(FG_MUTED))
                .child(match &state.detail {
                    Some(Err(e)) => e.clone(),
                    _ => "Loading…".to_string(),
                })
                .into_any_element(),
        },
    };
    div()
        .id("pull-view")
        .test_support()
        .size_full()
        .flex()
        .flex_col()
        .bg(ink(BG))
        .text_color(ink(FG))
        .font_family(kb_app::theme::sans())
        .text_size(px(14.))
        .line_height(relative(1.5))
        .child(header(state, row.as_ref(), count, &send))
        .child(if state.view == View::Files {
            // Files changed scrolls its files, under its toolbar.
            div()
                .flex_1()
                .min_h_0()
                .flex()
                .flex_col()
                .child(body)
                .into_any_element()
        } else {
            div()
                .id("pull-scroll")
                .flex_1()
                .min_h_0()
                .overflow_y_scroll()
                .track_scroll(&workbench.pull_scroll)
                .child(body)
                .into_any_element()
        })
        .when_some(state.notice.clone(), |d, notice| {
            d.child(
                div()
                    .id("pull-notice")
                    .test_support()
                    .absolute()
                    .bottom(px(16.))
                    .left(px(16.))
                    .max_w(px(480.))
                    .px(px(16.))
                    .py(px(10.))
                    .rounded(px(6.))
                    .bg(ink(BG_MUTED))
                    .border_1()
                    .border_color(ink(BORDER))
                    .text_size(px(13.))
                    .child(notice),
            )
        })
        .into_any_element()
}

/// GitHub's header: the bar with the repository's name, and its tabs.
fn header(state: &State, row: Option<&ReviewRow>, count: usize, send: &Send) -> impl IntoElement {
    let repository = row.map(ReviewRow::repository).unwrap_or_else(|| "rb".into());
    let (owner, name) = match repository.split_once('/') {
        Some((owner, name)) => (Some(owner.to_string()), name.to_string()),
        None => (None, repository.clone()),
    };
    let host = match &state.reviews {
        Some(Ok(r)) if !r.host.is_empty() => r.host.clone(),
        _ => "localhost".into(),
    };
    div()
        .flex_none()
        .bg(ink(BG_INSET))
        .border_b_1()
        .border_color(ink(BORDER))
        .child(
            div()
                .h(px(64.))
                .px(px(16.))
                .flex()
                .items_center()
                .gap(px(8.))
                .child(icon_button(
                    "menu",
                    "Commands",
                    "three-bars",
                    send(Action::ShowCommands),
                ))
                .child(
                    div()
                        .id("rb-mark")
                        .test_support()
                        .aria_label("rb")
                        .ml(px(4.))
                        .size(px(32.))
                        .rounded_full()
                        .bg(ink(FG))
                        .text_color(ink(BG_INSET))
                        .flex()
                        .items_center()
                        .justify_center()
                        .font_weight(FontWeight::BOLD)
                        .text_size(px(13.))
                        .child("rb"),
                )
                .child(
                    div()
                        .ml(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(14.))
                        .when_some(owner, |d, owner| {
                            d.child(div().px(px(6.)).py(px(2.)).rounded(px(6.)).child(owner))
                                .child(div().text_color(ink(FG_MUTED)).child("/"))
                        })
                        .child(
                            div()
                                .px(px(6.))
                                .py(px(2.))
                                .rounded(px(6.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(name),
                        ),
                )
                .child(div().flex_1())
                .child(
                    div()
                        .id("search")
                        .test_support()
                        .role(Role::Button)
                        .aria_label("Find a review")
                        .w(px(320.))
                        .h(px(32.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(ink(BORDER))
                        .text_color(ink(FG_MUTED))
                        .cursor_pointer()
                        .on_click(send(Action::ShowReviews))
                        .child(octicon("search", FG_MUTED))
                        .child(div().flex_1().child("Type a number or a title to find a review"))
                        .child(kbd(if state.mac { "⌘R" } else { "Ctrl+R" })),
                )
                .child(
                    div()
                        .w(px(8.))
                        .h(px(20.))
                        .border_l_1()
                        .border_color(ink(BORDER))
                        .ml(px(8.)),
                )
                .child(icon_button(
                    "pulls-icon",
                    "Pull requests",
                    "git-pull-request",
                    send(Action::ShowView(View::Pulls)),
                ))
                .child(icon_button(
                    "editor-icon",
                    "Open in editor",
                    "code",
                    send(Action::ShowView(View::Editor)),
                ))
                .child(
                    div()
                        .id("host")
                        .test_support()
                        .aria_label(format!("rb web on {host}"))
                        .ml(px(4.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .text_size(px(12.))
                        .text_color(ink(FG_MUTED))
                        .child(markdown::avatar(&host, 32.)),
                ),
        )
        .child(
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
                    "tab-pulls",
                    "Pull requests",
                    "git-pull-request",
                    Some(count),
                    state.view != View::Editor,
                    send(Action::ShowView(View::Pulls)),
                )),
        )
}

fn kbd(text: &'static str) -> impl IntoElement {
    div()
        .px(px(4.))
        .rounded(px(4.))
        .border_1()
        .border_color(ink(BORDER))
        .text_size(px(11.))
        .line_height(px(16.))
        .text_color(ink(FG_MUTED))
        .child(text)
}

fn icon_button(id: &'static str, label: &'static str, icon: &'static str, on_click: OnClick) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .size(px(32.))
        .flex()
        .items_center()
        .justify_center()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .cursor_pointer()
        .hover(|s| s.bg(ink(CONTROL_HOVER)))
        .on_click(on_click)
        .child(octicon(icon, FG_MUTED))
}

fn repo_tab(
    id: &'static str,
    label: &'static str,
    icon: &'static str,
    count: Option<usize>,
    on: bool,
    on_click: OnClick,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Tab)
        .aria_label(label)
        .h_full()
        .flex()
        .flex_col()
        .justify_between()
        .child(
            div()
                .id(SharedString::from(format!("{id}-button")))
                .mt(px(8.))
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click(on_click)
                .child(octicon(icon, FG_MUTED))
                .child(div().when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).child(label))
                .when_some(count, |d, n| d.child(counter(n))),
        )
        .child(div().h(px(2.)).rounded(px(1.)).when(on, |d| d.bg(ink(UNDERLINE))))
}

fn counter(n: usize) -> impl IntoElement {
    div()
        .min_w(px(20.))
        .h(px(18.))
        .px(px(6.))
        .flex()
        .items_center()
        .justify_center()
        .rounded_full()
        .bg(tint(NEUTRAL_MUTED, 0.4))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(n.to_string())
}

/// A label, as GitHub's: a pill with a colour of its own.
fn label(text: impl Into<SharedString>, color: u32) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(7.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(tint(color, 0.5))
        .bg(tint(color, 0.15))
        .text_color(ink(color))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(text.into())
}

/// A role beside a name, as GitHub's "Author": an outlined pill.
fn role(text: &'static str) -> impl IntoElement {
    div()
        .flex_none()
        .px(px(7.))
        .h(px(20.))
        .flex()
        .items_center()
        .rounded_full()
        .border_1()
        .border_color(ink(BORDER))
        .text_color(ink(FG_MUTED))
        .text_size(px(12.))
        .font_weight(FontWeight::MEDIUM)
        .child(text)
}

fn button(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    icon: Option<&'static str>,
    on_click: OnClick,
) -> Button {
    styled_button(id, text, icon, on_click, false)
}

/// A button, GitHub's default or its green primary one.
fn styled_button(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    icon: Option<&'static str>,
    on_click: OnClick,
    green: bool,
) -> Button {
    let text = text.into();
    let (bg, hover, border, fg, icon_ink) = if green {
        (
            ink(SUCCESS_EMPHASIS).into(),
            ink(SUCCESS_BORDER),
            tint(0xFFFFFF, 0.1),
            0xFFFFFF,
            0xFFFFFF,
        )
    } else {
        (
            ink(CONTROL).into(),
            ink(CONTROL_HOVER),
            ink(BORDER).into(),
            FG,
            FG_MUTED,
        )
    };
    let label: Option<SharedString> = (!text.is_empty()).then(|| text.clone());
    div()
        .id(id.into())
        .test_support()
        .role(Role::Button)
        .aria_label(if text.is_empty() {
            SharedString::from("More")
        } else {
            text.clone()
        })
        .flex_none()
        .h(px(32.))
        .px(px(12.))
        .flex()
        .items_center()
        .gap(px(8.))
        .rounded(px(6.))
        .border_1()
        .border_color::<Hsla>(border)
        .bg::<Hsla>(bg)
        .text_color(ink(fg))
        .text_size(px(14.))
        .font_weight(FontWeight::MEDIUM)
        .cursor_pointer()
        .hover(move |s| s.bg(hover))
        .on_click(on_click)
        .when_some(icon, |d, icon| d.child(octicon(icon, icon_ink)))
        .when_some(label, |d, text| d.child(text))
}

fn small_button(id: impl Into<SharedString>, text: impl Into<SharedString>, on_click: OnClick) -> Button {
    button(id, text, None, on_click)
        .h(px(28.))
        .px(px(10.))
        .text_size(px(12.))
}

fn primary(
    id: impl Into<SharedString>,
    text: impl Into<SharedString>,
    icon: Option<&'static str>,
    on_click: OnClick,
) -> Button {
    styled_button(id, text, icon, on_click, true)
}

fn author_of(row: &ReviewRow) -> String {
    row.opened_by.clone().unwrap_or_else(|| "you".into())
}

/// Every review, as GitHub lists pull requests.
fn pulls(state: &State, send: &Send) -> AnyElement {
    let rows: Vec<ReviewRow> = match &state.reviews {
        Some(Ok(r)) => r.reviews.clone(),
        _ => Vec::new(),
    };
    let new: usize = rows.iter().map(|r| r.new).sum();
    let copy = send(Action::Run(Command::CopyPrompt));
    let _ = copy;
    div()
        .w_full()
        .max_w(px(1280.))
        .mx_auto()
        .px(px(32.))
        .py(px(24.))
        .flex()
        .flex_col()
        .gap(px(16.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .h(px(32.))
                        .flex()
                        .rounded(px(6.))
                        .border_1()
                        .border_color(ink(BORDER))
                        .child(
                            div()
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .bg(ink(CONTROL))
                                .border_r_1()
                                .border_color(ink(BORDER))
                                .rounded_l(px(6.))
                                .font_weight(FontWeight::MEDIUM)
                                .child("Filters")
                                .child(octicon("triangle-down", FG_MUTED)),
                        )
                        .child(
                            div()
                                .flex_1()
                                .px(px(12.))
                                .flex()
                                .items_center()
                                .gap(px(8.))
                                .bg(ink(BG))
                                .rounded_r(px(6.))
                                .text_color(ink(FG_MUTED))
                                .child(octicon("search", FG_MUTED))
                                .child("is:open is:review"),
                        ),
                )
                .child(primary(
                    "new-review",
                    "New pull request",
                    None,
                    send(Action::Copy {
                        text: "rb submit --title \"\"".into(),
                        notice: "Copied rb submit. Run it in a repository, or ask your agent to, and the pull request shows here.".into(),
                    }),
                )),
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
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .child(octicon("git-pull-request", FG))
                                .child(format!("{} Open", rows.len())),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .text_color(ink(FG_MUTED))
                                .child(octicon("comment", FG_MUTED))
                                .child(crate::model::plural(new, "new comment")),
                        )
                        .child(div().flex_1())
                        .children(["Author", "Source", "Comments", "Sort"].map(|what| {
                            div()
                                .flex()
                                .items_center()
                                .gap(px(2.))
                                .text_color(ink(FG_MUTED))
                                .child(what)
                                .child(octicon("triangle-down", FG_MUTED))
                        })),
                )
                .when(rows.is_empty(), |d| {
                    d.child(
                        div()
                            .py(px(48.))
                            .flex()
                            .flex_col()
                            .items_center()
                            .gap(px(8.))
                            .border_t_1()
                            .border_color(ink(BORDER))
                            .child(octicon("git-pull-request", FG_MUTED).size(px(24.)))
                            .child(div().text_size(px(20.)).font_weight(FontWeight::SEMIBOLD).child("No reviews yet"))
                            .child(
                                div()
                                    .text_color(ink(FG_MUTED))
                                    .child("Run rb submit in a repository, or rb pr owner/repo#12, and it shows here."),
                            ),
                    )
                })
                .children(rows.iter().enumerate().map(|(i, r)| pull_row(i, r, send))),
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
                .child("Agents open pull requests here with rb submit, and rb link 7 gives you the link to one."),
        )
        .into_any_element()
}

fn pull_row(i: usize, r: &ReviewRow, send: &Send) -> impl IntoElement {
    let title = r.title.clone().unwrap_or_else(|| r.name.clone());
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
        .child(div().pt(px(4.)).child(octicon("git-pull-request", SUCCESS)))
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
                        .child(div().text_size(px(16.)).font_weight(FontWeight::SEMIBOLD).child(title))
                        .when(r.new > 0, |d| d.child(label(format!("{} new", r.new), ACCENT)))
                        .when(r.local, |d| d.child(label("local", 0x8B949E)))
                        .when(r.github().is_some(), |d| d.child(label("github", DONE))),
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

/// One review as a pull request: its title, its tabs, and the page.
fn pull(
    workbench: &Workbench,
    state: &State,
    detail: &Detail,
    row: &ReviewRow,
    send: &Send,
    cx: &mut Context<Workbench>,
) -> AnyElement {
    let title = row.title.clone().unwrap_or_else(|| row.name.clone());
    let (added, removed) = detail.lines();
    let commits = detail.commits.len();
    let threads = detail.comments.len() + detail.context.len();
    let branch = row.branch.clone().unwrap_or_else(|| "HEAD".into());
    let files = state.view == View::Files;
    div()
        .w_full()
        .when(!files, |d| d.max_w(px(1280.)).mx_auto())
        .when(files, |d| d.flex_1().min_h_0())
        .px(px(32.))
        .pt(px(24.))
        .when(!files, |d| d.pb(px(48.)))
        .flex()
        .flex_col()
        .child(
            div()
                .flex()
                .items_start()
                .gap(px(16.))
                .child(
                    div()
                        .id("pull-title")
                        .test_support()
                        .flex_1()
                        .min_w_0()
                        .text_size(px(32.))
                        .line_height(px(42.))
                        .child(StyledText::new(format!("{title} #{}", row.number)).with_highlights([(
                            title.len()..title.len() + format!(" #{}", row.number).len(),
                            HighlightStyle {
                                color: Some(ink(FG_MUTED).into()),
                                font_weight: Some(FontWeight::LIGHT),
                                ..HighlightStyle::default()
                            },
                        )])),
                )
                .child(
                    div()
                        .pt(px(6.))
                        .flex()
                        .gap(px(8.))
                        .child(button(
                            "copy-link",
                            "Copy link",
                            Some("link"),
                            send(Action::Run(Command::CopyLink)),
                        ))
                        .child(primary(
                            "code-button",
                            "Code",
                            Some("code"),
                            send(Action::ShowView(View::Editor)),
                        )),
                ),
        )
        .child(
            div()
                .mt(px(8.))
                .pb(px(16.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .id("state")
                        .test_support()
                        .aria_label("Open")
                        .h(px(32.))
                        .px(px(12.))
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .rounded_full()
                        .bg(ink(SUCCESS_EMPHASIS))
                        .text_color(ink(0xFFFFFF))
                        .font_weight(FontWeight::MEDIUM)
                        .child(octicon("git-pull-request", 0xFFFFFF))
                        .child("Open"),
                )
                .child(div().font_weight(FontWeight::SEMIBOLD).child(author_of(row)))
                .child(div().text_color(ink(FG_MUTED)).child(format!(
                    "wants to merge {} into",
                    crate::model::plural(commits.max(1), "commit")
                )))
                .child(branch_name(&row.base))
                .child(div().text_color(ink(FG_MUTED)).child("from"))
                .child(branch_name(&branch))
                .when_some(row.github(), |d, github| {
                    d.child(div().text_color(ink(FG_MUTED)).child(format!("· review of {github}")))
                }),
        )
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .border_b_1()
                .border_color(ink(BORDER))
                .child(pull_tab(
                    "tab-conversation",
                    "Conversation",
                    "comment-discussion",
                    threads,
                    state.view == View::Conversation,
                    send(Action::ShowView(View::Conversation)),
                ))
                .child(pull_tab(
                    "tab-commits",
                    "Commits",
                    "git-commit",
                    commits,
                    state.view == View::Commits,
                    send(Action::ShowView(View::Commits)),
                ))
                .child(pull_tab(
                    "tab-files",
                    "Files changed",
                    "file-diff",
                    detail.files.len(),
                    files,
                    send(Action::ShowView(View::Files)),
                ))
                .child(div().flex_1())
                .child(
                    div()
                        .id("diffstat")
                        .test_support()
                        .aria_label(format!("{added} lines added, {removed} removed"))
                        .pb(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_family(kb_app::theme::mono())
                        .text_size(px(12.))
                        .child(div().text_color(ink(SUCCESS)).child(format!("+{added}")))
                        .child(div().text_color(ink(DANGER)).child(format!("−{removed}")))
                        .child(blocks(added, removed)),
                ),
        )
        .child(match state.view {
            View::Files => files_changed(workbench, state, detail, row, send, cx),
            View::Commits => commit_list(detail, row),
            _ => conversation(workbench, state, detail, row, send, cx),
        })
        .into_any_element()
}

fn branch_name(name: &str) -> impl IntoElement {
    div()
        .px(px(6.))
        .rounded(px(6.))
        .bg(tint(0x388BFD, 0.15))
        .text_color(ink(ACCENT))
        .font_family(kb_app::theme::mono())
        .text_size(px(12.))
        .line_height(px(20.))
        .child(name.to_string())
}

fn pull_tab(
    id: &'static str,
    text: &'static str,
    icon: &'static str,
    count: usize,
    on: bool,
    on_click: OnClick,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::Tab)
        .aria_label(text)
        .flex()
        .flex_col()
        .child(
            div()
                .id(SharedString::from(format!("{id}-button")))
                .h(px(40.))
                .px(px(8.))
                .mb(px(6.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .text_color(ink(if on { FG } else { FG_MUTED }))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .on_click(on_click)
                .child(octicon(icon, FG_MUTED))
                .child(div().when(on, |d| d.font_weight(FontWeight::SEMIBOLD)).child(text))
                .child(counter(count)),
        )
        .child(div().h(px(2.)).rounded(px(1.)).when(on, |d| d.bg(ink(UNDERLINE))))
}

/// GitHub's five squares: green for lines added, red for removed.
fn blocks(added: u64, removed: u64) -> impl IntoElement {
    let total = added + removed;
    let green = if total == 0 {
        0
    } else {
        ((added as f64 / total as f64) * 5.).round() as usize
    };
    let red = if total == 0 { 0 } else { 5 - green.min(5) };
    div().flex().gap(px(1.)).children((0..5).map(move |i| {
        div().size(px(8.)).rounded(px(1.)).bg(if i < green {
            ink(SUCCESS).into()
        } else if i < green + red {
            ink(DANGER).into()
        } else {
            tint(NEUTRAL_MUTED, 0.6)
        })
    }))
}

/// The branch's commits, as GitHub's Commits tab lists them.
fn commit_list(detail: &Detail, row: &ReviewRow) -> AnyElement {
    let mut list = div().mt(px(24.)).flex().flex_col().gap(px(16.));
    if detail.commits.is_empty() {
        return list
            .child(
                div()
                    .p(px(24.))
                    .rounded(px(6.))
                    .border_1()
                    .border_color(ink(BORDER))
                    .text_color(ink(FG_MUTED))
                    .child(format!(
                        "No commits since {} yet: the changes are in the working tree.",
                        row.base
                    )),
            )
            .into_any_element();
    }
    list = list.child(
        div()
            .flex()
            .items_center()
            .gap(px(8.))
            .text_color(ink(FG_MUTED))
            .child(octicon("git-commit", FG_MUTED))
            .child(format!(
                "Commits on {}",
                row.branch.clone().unwrap_or_else(|| "this branch".into())
            )),
    );
    list.child(
        div()
            .rounded(px(6.))
            .border_1()
            .border_color(ink(BORDER))
            .overflow_hidden()
            .children(detail.commits.iter().rev().enumerate().map(|(i, c)| {
                div()
                    .px(px(16.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(12.))
                    .when(i > 0, |d| d.border_t_1().border_color(ink(BORDER)))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .flex()
                            .flex_col()
                            .gap(px(2.))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(c.subject.clone()))
                            .child(
                                div()
                                    .flex()
                                    .items_center()
                                    .gap(px(6.))
                                    .text_size(px(12.))
                                    .text_color(ink(FG_MUTED))
                                    .child(markdown::avatar(&c.author, 16.))
                                    .child(
                                        div()
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(ink(FG))
                                            .child(c.author.clone()),
                                    )
                                    .child(format!("committed {}", ago(c.at))),
                            ),
                    )
                    .child(
                        div()
                            .px(px(8.))
                            .h(px(28.))
                            .flex()
                            .items_center()
                            .rounded(px(6.))
                            .border_1()
                            .border_color(ink(BORDER))
                            .font_family(kb_app::theme::mono())
                            .text_size(px(12.))
                            .text_color(ink(FG_MUTED))
                            .child(c.sha.chars().take(7).collect::<String>()),
                    )
            })),
    )
    .into_any_element()
}

/// The Conversation tab: the description, the commits, each thread, what
/// waits on you, and a box to comment on the whole pull request.
fn conversation(
    workbench: &Workbench,
    state: &State,
    detail: &Detail,
    row: &ReviewRow,
    send: &Send,
    cx: &mut Context<Workbench>,
) -> AnyElement {
    let field = workbench.composer.as_ref().map(|f| f.input.clone());
    let composer = state.composer.clone();
    let opener = author_of(row);
    let description = detail.context.iter().find(|c| c.kind == "description");
    // The timeline, in order: comments and notes by when they were made.
    enum Item<'a> {
        Note(&'a crate::api::ContextItem),
        Thread(&'a Comment),
        Commits,
    }
    let mut items: Vec<(u64, Item)> = Vec::new();
    for note in detail.context.iter().filter(|c| c.kind != "description") {
        items.push((note.at, Item::Note(note)));
    }
    for comment in &detail.comments {
        items.push((comment.at, Item::Thread(comment)));
    }
    if !detail.commits.is_empty() {
        let at = detail.commits.first().map_or(0, |c| c.at);
        items.push((at, Item::Commits));
    }
    items.sort_by_key(|(at, _)| *at);
    let mut timeline = div().flex().flex_col().relative();
    // The line down the timeline, behind its badges.
    timeline = timeline.child(
        div()
            .absolute()
            .top(px(0.))
            .bottom(px(0.))
            .left(px(72.))
            .w(px(2.))
            .bg(ink(BORDER_MUTED)),
    );
    timeline = timeline.child(comment_box(
        "description",
        &opener,
        row.opened_at.max(description.map_or(0, |d| d.at)),
        "opened this pull request",
        description
            .map(|d| d.text().to_string())
            .filter(|t| !t.trim().is_empty()),
        true,
    ));
    for (_, item) in &items {
        timeline = match item {
            Item::Note(note) => timeline.child(comment_box(
                format!("note-{}", note.id),
                &note.author,
                note.at,
                "commented",
                Some(match &note.title {
                    Some(title) => format!("**{title}**\n\n{}", note.text()),
                    None => note.text().to_string(),
                }),
                note.author == opener,
            )),
            Item::Commits => timeline.child(commits_item(detail, &opener)),
            Item::Thread(comment) => timeline.child(thread_item(
                state,
                detail,
                comment,
                composer.as_ref(),
                field.clone(),
                send,
            )),
        };
    }
    let main = div()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .child(timeline)
        .child(merge_box(state, detail, row, send))
        .child(pull_composer(composer.as_ref(), field, send));
    let _ = cx;
    div()
        .mt(px(24.))
        .flex()
        .gap(px(24.))
        .child(main)
        .child(sidebar(detail, row, send))
        .into_any_element()
}

/// A comment in the timeline: avatar, a box with a caret, its header and
/// its markdown.
fn comment_box(
    id: impl Into<SharedString>,
    author: &str,
    at: u64,
    verb: &str,
    body: Option<String>,
    by_opener: bool,
) -> impl IntoElement {
    let agent = is_agent(author);
    div()
        .id(id.into())
        .test_support()
        .pl(px(16.))
        .pb(px(16.))
        .flex()
        .gap(px(16.))
        .child(markdown::avatar(author, 40.))
        .child(
            div().flex_1().min_w_0().relative().child(
                div()
                    .rounded(px(6.))
                    .border_1()
                    .border_color(ink(BORDER))
                    .bg(ink(BG))
                    .overflow_hidden()
                    .child(
                        div()
                            .h(px(40.))
                            .px(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(6.))
                            .bg(ink(BG_MUTED))
                            .border_b_1()
                            .border_color(ink(BORDER))
                            .child(div().font_weight(FontWeight::SEMIBOLD).child(author.to_string()))
                            .child(div().text_color(ink(FG_MUTED)).child(format!("{verb} {}", ago(at))))
                            .child(div().flex_1())
                            .when(agent, |d| d.child(role("agent")))
                            .when(by_opener, |d| d.child(role("Author")))
                            .child(octicon("kebab-horizontal", FG_MUTED)),
                    )
                    .child(
                        div()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(match body {
                                Some(body) => github_markdown(&body).into_any_element(),
                                None => div()
                                    .italic()
                                    .text_color(ink(FG_MUTED))
                                    .child("No description provided.")
                                    .into_any_element(),
                            })
                            .child(
                                div()
                                    .size(px(28.))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .rounded_full()
                                    .border_1()
                                    .border_color(ink(BORDER))
                                    .child(octicon("smiley", FG_MUTED)),
                            ),
                    ),
            ),
        )
}

/// A timeline badge: a round icon on the line.
fn badge(icon: &'static str, color: u32, fill: u32) -> impl IntoElement {
    div()
        .flex_none()
        .size(px(32.))
        .rounded_full()
        .flex()
        .items_center()
        .justify_center()
        .bg(ink(fill))
        .border_2()
        .border_color(ink(BG))
        .child(octicon(icon, color))
}

fn commits_item(detail: &Detail, opener: &str) -> impl IntoElement {
    div()
        .pl(px(56.))
        .pb(px(16.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(badge("git-commit", FG_MUTED, CONTROL))
                .child(markdown::avatar(opener, 20.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(opener.to_string()))
                .child(div().text_color(ink(FG_MUTED)).child(format!(
                    "added {} {}",
                    crate::model::plural(detail.commits.len(), "commit"),
                    ago(detail.commits.last().map_or(0, |c| c.at))
                ))),
        )
        .children(detail.commits.iter().take(20).map(|c| {
            div()
                .pl(px(40.))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .child(octicon("git-commit", FG_MUTED))
                .child(markdown::avatar(&c.author, 16.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .text_color(ink(FG_MUTED))
                        .child(c.subject.clone()),
                )
                .child(
                    div()
                        .font_family(kb_app::theme::mono())
                        .text_color(ink(FG_MUTED))
                        .child(c.sha.chars().take(7).collect::<String>()),
                )
        }))
}

fn is_agent(author: &str) -> bool {
    let lower = author.to_lowercase();
    !author.contains('@') && (lower.contains("claude") || lower.ends_with("agent") || lower == "codex")
}

/// A thread in the timeline: who reviewed, and the thread on its lines.
fn thread_item(
    state: &State,
    detail: &Detail,
    comment: &Comment,
    composer: Option<&Composer>,
    field: Option<Entity<TextareaState>>,
    send: &Send,
) -> impl IntoElement {
    let id = comment.id;
    let suggested = comment.suggested && comment.verdict.is_none();
    let verb = if comment.suggested {
        "reviewed their own change"
    } else {
        "reviewed"
    };
    div()
        .id(SharedString::from(format!("timeline-{id}")))
        .test_support()
        .pl(px(56.))
        .pb(px(16.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(badge("eye", FG_MUTED, CONTROL))
                .child(markdown::avatar(&comment.author, 20.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(comment.author.clone()))
                .child(
                    div()
                        .text_color(ink(FG_MUTED))
                        .child(format!("{verb} {}", ago(comment.at))),
                )
                .when(suggested, |d| d.child(label("Waiting for you", ATTENTION)))
                .when(comment.resolved, |d| d.child(label("Resolved", 0x8B949E))),
        )
        .child(
            div()
                .pl(px(40.))
                .child(thread_box(state, detail, comment, composer, field, send, true)),
        )
}

/// A thread on lines of a file, as GitHub draws a review thread: the
/// file's name, the lines it's on, the messages, and what you can do.
fn thread_box(
    state: &State,
    detail: &Detail,
    comment: &Comment,
    composer: Option<&Composer>,
    field: Option<Entity<TextareaState>>,
    send: &Send,
    with_lines: bool,
) -> impl IntoElement {
    let id = comment.id;
    let replying = composer.filter(|c| c.reply_to == Some(id));
    let lang = language(&comment.path);
    let lines = if with_lines {
        snippet(state, detail, comment)
    } else {
        Vec::new()
    };
    let mut messages = vec![(comment.author.clone(), comment.body.clone(), comment.at)];
    messages.extend(comment.replies.iter().map(|r| (r.author.clone(), r.body.clone(), r.at)));
    let last = messages.len() - 1;
    div()
        .id(SharedString::from(format!("thread-{id}")))
        .test_support()
        .role(Role::Group)
        .aria_label(format!("Comment on {} {}", comment.path, comment.place()))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG))
        .overflow_hidden()
        .when(with_lines, |d| {
            d.child(
                div()
                    .h(px(40.))
                    .px(px(16.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .bg(ink(BG_MUTED))
                    .border_b_1()
                    .border_color(ink(BORDER))
                    .child(
                        div()
                            .id(SharedString::from(format!("thread-file-{id}")))
                            .test_support()
                            .role(Role::Link)
                            .aria_label(format!("Open {} in Files changed", comment.path))
                            .font_family(kb_app::theme::mono())
                            .text_size(px(12.))
                            .cursor_pointer()
                            .hover(|s| s.text_color(ink(ACCENT)))
                            .on_click(send(Action::JumpTo(comment.path.clone(), Some(comment.line))))
                            .child(comment.path.clone()),
                    )
                    .when(comment.outdated, |d| d.child(label("Outdated", ATTENTION))),
            )
            .when(!lines.is_empty(), |d| {
                d.child(
                    div()
                        .font_family(kb_app::theme::mono())
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .border_b_1()
                        .border_color(ink(BORDER))
                        .children(lines.iter().map(|l| diff_line(l, &lang))),
                )
            })
        })
        .children(messages.into_iter().enumerate().map(|(n, (author, body, at))| {
            div()
                .id(SharedString::from(format!("message-{id}-{n}")))
                .test_support()
                .aria_label(format!("{author}: {body}"))
                .px(px(16.))
                .pt(px(12.))
                .pb(px(4.))
                .flex()
                .gap(px(8.))
                .when(n > 0, |d| d.border_t_1().border_color(ink(BORDER_MUTED)))
                .child(markdown::avatar(&author, 24.))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .flex()
                        .flex_col()
                        .gap(px(4.))
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(6.))
                                .child(div().font_weight(FontWeight::SEMIBOLD).child(author.clone()))
                                .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(ago(at)))
                                .when(is_agent(&author), |d| d.child(role("agent")))
                                .when(n == last && comment.new, |d| {
                                    d.child(
                                        div()
                                            .id(SharedString::from(format!("new-{id}")))
                                            .test_support()
                                            .aria_label("New to you")
                                            .child(label("New", ACCENT)),
                                    )
                                })
                                .when(n == 0 && comment.suggested, |d| {
                                    let (text, tone) = match comment.verdict {
                                        Some(Verdict::Accepted) => ("Accepted", SUCCESS),
                                        Some(Verdict::Dismissed) => ("Dismissed", 0x8B949E),
                                        None => ("Self-review", ATTENTION),
                                    };
                                    d.child(label(text, tone))
                                }),
                        )
                        .child(github_markdown(&body)),
                )
        }))
        .child(
            div()
                .px(px(16.))
                .py(px(12.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .bg(ink(BG_MUTED))
                .border_t_1()
                .border_color(ink(BORDER))
                .map(|d| match (replying, field) {
                    (Some(composer), Some(field)) => d.child(composer_field(composer, &field, send, "Reply")),
                    _ => d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(markdown::avatar("you", 24.))
                            .child(
                                div()
                                    .id(SharedString::from(format!("reply-button-{id}")))
                                    .test_support()
                                    .role(Role::Button)
                                    .aria_label("Reply")
                                    .flex_1()
                                    .h(px(32.))
                                    .px(px(12.))
                                    .flex()
                                    .items_center()
                                    .rounded(px(6.))
                                    .border_1()
                                    .border_color(ink(BORDER))
                                    .bg(ink(BG))
                                    .text_color(ink(FG_MUTED))
                                    .cursor_text()
                                    .on_click(send(Action::StartReply(id)))
                                    .child("Reply…"),
                            ),
                    ),
                })
                .child(
                    div()
                        .flex()
                        .items_center()
                        .gap(px(8.))
                        .when(comment.suggested && comment.verdict.is_none(), |d| {
                            d.child(
                                primary(
                                    format!("accept-{id}"),
                                    "Accept",
                                    None,
                                    send(Action::Judge(id, Some(Verdict::Accepted))),
                                )
                                .h(px(28.))
                                .px(px(10.))
                                .text_size(px(12.)),
                            )
                            .child(small_button(
                                format!("dismiss-{id}"),
                                "Dismiss",
                                send(Action::Judge(id, Some(Verdict::Dismissed))),
                            ))
                        })
                        .when(comment.suggested && comment.verdict.is_some(), |d| {
                            d.child(small_button(
                                format!("undo-verdict-{id}"),
                                "Undo",
                                send(Action::Judge(id, None)),
                            ))
                        })
                        .when(comment.new, |d| {
                            d.child(small_button(format!("ack-{id}"), "Ack", send(Action::Ack(id, false))))
                        })
                        .child(div().flex_1())
                        .child(if comment.resolved {
                            small_button(
                                format!("unresolve-{id}"),
                                "Unresolve conversation",
                                send(Action::Resolve(id, false)),
                            )
                        } else {
                            small_button(
                                format!("resolve-{id}"),
                                "Resolve conversation",
                                send(Action::Resolve(id, true)),
                            )
                        }),
                ),
        )
}

/// What's being written, with Cancel and its send button.
fn composer_field(
    composer: &Composer,
    field: &Entity<TextareaState>,
    send: &Send,
    verb: &'static str,
) -> impl IntoElement {
    div()
        .id("composer")
        .test_support()
        .key_context(super::COMPOSER)
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .rounded(px(6.))
                .border_1()
                .border_color(ink(ACCENT))
                .bg(ink(BG))
                .px(px(8.))
                .py(px(4.))
                .text_size(px(14.))
                .child(Textarea::new(field).min_h(px(72.)).max_h(px(280.)).appearance(false)),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(8.))
                .child(
                    div()
                        .flex_1()
                        .flex()
                        .items_center()
                        .gap(px(4.))
                        .text_size(px(12.))
                        .text_color(ink(FG_MUTED))
                        .child(octicon("markdown", FG_MUTED))
                        .child("Markdown is supported · ⌘Enter sends"),
                )
                .child(small_button("composer-cancel", "Cancel", send(Action::Dismiss)))
                .child(
                    primary(
                        "composer-send",
                        if composer.sending { "Sending…" } else { verb },
                        None,
                        send(Action::Send),
                    )
                    .h(px(28.))
                    .px(px(10.))
                    .text_size(px(12.)),
                ),
        )
}

/// What waits on you before you're done, where GitHub has its merge box.
fn merge_box(state: &State, detail: &Detail, row: &ReviewRow, send: &Send) -> impl IntoElement {
    let new = state.new_comments();
    let waiting = detail
        .comments
        .iter()
        .filter(|c| c.suggested && c.verdict.is_none() && !c.resolved)
        .count();
    let viewed = detail.files.iter().filter(|c| c.seen).count();
    let total = detail.files.len();
    let open = detail.comments.iter().filter(|c| !c.resolved).count();
    let all_clear = new == 0 && waiting == 0 && viewed == total;
    let check = |id: &'static str, done: bool, title: String, detail: String| {
        div()
            .id(id)
            .test_support()
            .aria_label(title.clone())
            .px(px(16.))
            .py(px(12.))
            .flex()
            .gap(px(12.))
            .border_b_1()
            .border_color(ink(BORDER))
            .child(
                div()
                    .size(px(32.))
                    .flex_none()
                    .rounded_full()
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(ink(if done { SUCCESS_EMPHASIS } else { 0x9E6A03 }))
                    .child(octicon(if done { "check" } else { "alert" }, 0xFFFFFF)),
            )
            .child(
                div()
                    .flex()
                    .flex_col()
                    .child(div().font_weight(FontWeight::SEMIBOLD).child(title))
                    .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(detail)),
            )
    };
    div()
        .id("merge-box")
        .test_support()
        .mt(px(8.))
        .pb(px(16.))
        .flex()
        .gap(px(16.))
        .child(
            div().pl(px(16.)).child(
                div()
                    .size(px(40.))
                    .rounded(px(6.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .bg(ink(if all_clear { SUCCESS_EMPHASIS } else { CONTROL }))
                    .child(octicon("git-pull-request", if all_clear { 0xFFFFFF } else { FG_MUTED })),
            ),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .rounded(px(6.))
                .border_1()
                .border_color(ink(if all_clear { SUCCESS_BORDER } else { BORDER }))
                .overflow_hidden()
                .child(check(
                    "check-new",
                    new == 0,
                    if new == 0 {
                        "No new comments".into()
                    } else {
                        format!(
                            "{} {} you",
                            crate::model::plural(new, "new comment"),
                            if new == 1 { "needs" } else { "need" }
                        )
                    },
                    if new == 0 {
                        "Every answer since you last looked has been read.".into()
                    } else {
                        "Someone answered since you last did. Reply, or Ack to mark them read.".into()
                    },
                ))
                .child(check(
                    "check-self-review",
                    waiting == 0,
                    if waiting == 0 {
                        "No self-review comments waiting".into()
                    } else {
                        format!(
                            "{} waiting for you",
                            crate::model::plural(waiting, "self-review comment")
                        )
                    },
                    "Accept the ones the agent should act on; rb pull gives it only those.".into(),
                ))
                .child(check(
                    "check-viewed",
                    viewed == total,
                    format!("{viewed} of {} viewed", crate::model::plural(total, "file")),
                    "Viewed is Mark as Seen: the editor stops colouring the file.".into(),
                ))
                .child(
                    div()
                        .px(px(16.))
                        .py(px(16.))
                        .flex()
                        .items_center()
                        .gap(px(12.))
                        .bg(ink(BG_MUTED))
                        .child(
                            div()
                                .flex()
                                .child(
                                    primary(
                                        "copy-for-agent",
                                        "Copy for agent",
                                        None,
                                        send(Action::Run(Command::CopyPrompt)),
                                    )
                                    .rounded_r(px(0.)),
                                )
                                .child(
                                    primary(
                                        "copy-for-agent-more",
                                        "",
                                        Some("triangle-down"),
                                        send(Action::Run(Command::CopySelfReview)),
                                    )
                                    .px(px(8.))
                                    .rounded_l(px(0.))
                                    .border_l_1()
                                    .border_color(tint(0x000000, 0.3)),
                                ),
                        )
                        .child(
                            div()
                                .flex()
                                .items_center()
                                .gap(px(4.))
                                .text_color(ink(FG_MUTED))
                                .child("or have your agent run")
                                .child(
                                    div()
                                        .px(px(4.))
                                        .rounded(px(6.))
                                        .bg(tint(NEUTRAL_MUTED, 0.4))
                                        .font_family(kb_app::theme::mono())
                                        .text_size(px(12.))
                                        .text_color(ink(FG))
                                        .child(format!("rb pull {}", row.number)),
                                )
                                .child(format!("· {}", crate::model::plural(open, "open thread"))),
                        ),
                ),
        )
}

/// The box at the foot of the conversation, for a comment on the whole
/// pull request. It's kept with the review as a note.
fn pull_composer(composer: Option<&Composer>, field: Option<Entity<TextareaState>>, send: &Send) -> impl IntoElement {
    let writing = composer.filter(|c| c.path.is_empty() && c.reply_to.is_none());
    div()
        .id("pull-composer")
        .test_support()
        .mt(px(8.))
        .pl(px(16.))
        .flex()
        .gap(px(16.))
        .child(markdown::avatar("you", 40.))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .rounded(px(6.))
                .border_1()
                .border_color(ink(BORDER))
                .overflow_hidden()
                .child(
                    div()
                        .h(px(40.))
                        .px(px(8.))
                        .flex()
                        .items_end()
                        .gap(px(4.))
                        .bg(ink(BG_MUTED))
                        .border_b_1()
                        .border_color(ink(BORDER))
                        .child(
                            div()
                                .px(px(12.))
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .rounded_t(px(6.))
                                .border_1()
                                .border_b_0()
                                .border_color(ink(BORDER))
                                .bg(ink(BG))
                                .child("Write"),
                        )
                        .child(
                            div()
                                .px(px(12.))
                                .h(px(32.))
                                .flex()
                                .items_center()
                                .text_color(ink(FG_MUTED))
                                .child("Preview"),
                        )
                        .child(div().flex_1())
                        .child(
                            div().h(px(36.)).flex().items_center().gap(px(12.)).pr(px(8.)).children(
                                [
                                    "heading",
                                    "bold",
                                    "italic",
                                    "quote",
                                    "code",
                                    "link",
                                    "list-unordered",
                                    "list-ordered",
                                    "tasklist",
                                    "mention",
                                ]
                                .map(|icon| octicon(icon, FG_MUTED)),
                            ),
                        ),
                )
                .child(div().p(px(8.)).map(|d| {
                    match (writing, field) {
                        (Some(composer), Some(field)) => d.child(composer_field(composer, &field, send, "Comment")),
                        _ => d.child(
                            div()
                                .id("leave-a-comment")
                                .test_support()
                                .role(Role::Button)
                                .aria_label("Leave a comment")
                                .h(px(100.))
                                .p(px(8.))
                                .rounded(px(6.))
                                .border_1()
                                .border_color(ink(BORDER))
                                .bg(ink(BG_INSET))
                                .text_color(ink(FG_MUTED))
                                .cursor_text()
                                .on_click(send(Action::StartPullComment))
                                .child("Leave a comment"),
                        ),
                    }
                }))
                .when(writing.is_none(), |d| {
                    d.child(
                        div()
                            .px(px(8.))
                            .pb(px(8.))
                            .flex()
                            .items_center()
                            .gap(px(8.))
                            .child(
                                div()
                                    .flex_1()
                                    .flex()
                                    .items_center()
                                    .gap(px(4.))
                                    .text_size(px(12.))
                                    .text_color(ink(FG_MUTED))
                                    .child(octicon("markdown", FG_MUTED))
                                    .child("Markdown is supported"),
                            )
                            .child(
                                button(
                                    "remove-review",
                                    "Remove review",
                                    Some("trash"),
                                    send(Action::Run(Command::RemoveReview)),
                                )
                                .text_color(ink(DANGER)),
                            )
                            .child(primary(
                                "comment-button",
                                "Comment",
                                None,
                                send(Action::StartPullComment),
                            )),
                    )
                }),
        )
}

/// The column on the right: who's involved, labels, where it comes from,
/// and its link.
fn sidebar(detail: &Detail, row: &ReviewRow, send: &Send) -> impl IntoElement {
    let mut people: Vec<String> = Vec::new();
    for c in &detail.comments {
        for who in std::iter::once(&c.author).chain(c.replies.iter().map(|r| &r.author)) {
            if !people.contains(who) {
                people.push(who.clone());
            }
        }
    }
    if let Some(opener) = &row.opened_by
        && !people.contains(opener)
    {
        people.insert(0, opener.clone());
    }
    let section = |title: &'static str, body: AnyElement| {
        div()
            .py(px(16.))
            .flex()
            .flex_col()
            .gap(px(8.))
            .border_b_1()
            .border_color(ink(BORDER_MUTED))
            .child(
                div()
                    .flex()
                    .items_center()
                    .text_size(px(12.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(ink(FG_MUTED))
                    .child(div().flex_1().child(title))
                    .child(octicon("gear", FG_MUTED)),
            )
            .child(body)
    };
    let reviewers = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .children(people.iter().filter(|p| Some(*p) != row.opened_by.as_ref()).map(|p| {
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_size(px(12.))
                .child(markdown::avatar(p, 20.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(p.clone()))
                .child(div().flex_1())
                .child(octicon("comment", FG_MUTED))
        }))
        .when(people.iter().all(|p| Some(p) == row.opened_by.as_ref()), |d| {
            d.child(
                div()
                    .text_size(px(12.))
                    .text_color(ink(FG_MUTED))
                    .child("No reviews yet"),
            )
        });
    let waiting = detail
        .comments
        .iter()
        .filter(|c| c.suggested && c.verdict.is_none())
        .count();
    let labels = div()
        .flex()
        .flex_wrap()
        .gap(px(4.))
        .when(row.new > 0, |d| d.child(label(format!("{} new", row.new), ACCENT)))
        .when(waiting > 0, |d| d.child(label("self-review", ATTENTION)))
        .when(row.local, |d| d.child(label("local", 0x8B949E)))
        .when(row.github().is_some(), |d| d.child(label("github", DONE)))
        .when(
            row.new == 0 && waiting == 0 && !row.local && row.github().is_none(),
            |d| d.child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child("None yet")),
        );
    let development = div()
        .flex()
        .flex_col()
        .gap(px(6.))
        .text_size(px(12.))
        .when_some(row.github(), |d, github| {
            d.child(
                div()
                    .flex()
                    .items_center()
                    .gap(px(6.))
                    .child(octicon("git-pull-request", SUCCESS))
                    .child(div().text_color(ink(FG)).child(github)),
            )
        })
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .child(octicon("git-branch", FG_MUTED))
                .child(row.branch.clone().unwrap_or_else(|| "HEAD".into())),
        )
        .child(
            div()
                .flex()
                .items_center()
                .gap(px(6.))
                .text_color(ink(FG_MUTED))
                .child(octicon("file-directory-fill", FG_MUTED))
                .child(
                    div()
                        .min_w_0()
                        .overflow_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(row.path.clone()),
                ),
        );
    let link = row
        .link
        .clone()
        .unwrap_or_else(|| format!("http://localhost:7420/pull/{}", row.number));
    let link = div()
        .id("pull-link")
        .test_support()
        .role(Role::Button)
        .aria_label(format!("Copy {link}"))
        .h(px(28.))
        .px(px(8.))
        .flex()
        .items_center()
        .gap(px(6.))
        .rounded(px(6.))
        .border_1()
        .border_color(ink(BORDER))
        .bg(ink(BG_INSET))
        .cursor_pointer()
        .on_click(send(Action::Run(Command::CopyLink)))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .font_family(kb_app::theme::mono())
                .text_size(px(12.))
                .child(link.trim_start_matches("http://").to_string()),
        )
        .child(octicon("copy", FG_MUTED));
    let participants = div()
        .flex()
        .gap(px(4.))
        .children(people.iter().map(|p| markdown::avatar(p, 26.)));
    div()
        .flex_none()
        .w(px(296.))
        .flex()
        .flex_col()
        .child(section("Reviewers", reviewers.into_any_element()))
        .child(section("Labels", labels.into_any_element()))
        .child(section("Development", development.into_any_element()))
        .child(section("Link", link.into_any_element()))
        .child(
            div()
                .py(px(16.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .child(
                    div()
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(ink(FG_MUTED))
                        .child(crate::model::plural(people.len(), "participant")),
                )
                .child(participants),
        )
}

/// Markdown, in GitHub's colours.
fn github_markdown(text: &str) -> impl IntoElement {
    div().text_color(ink(FG)).child(markdown::view(text))
}

/// One line of a unified diff.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiffLine {
    pub kind: LineKind,
    pub old: Option<u32>,
    pub new: Option<u32>,
    pub text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum LineKind {
    Same,
    Added,
    Removed,
    /// `@@ -1,7 +1,9 @@`, between hunks.
    Hunk,
}

/// A file's unified diff, hunks of changed lines with three lines around
/// them, as GitHub shows it.
pub fn unified(base: &str, head: &str) -> Vec<DiffLine> {
    let diff = TextDiff::from_lines(base, head);
    let mut out = Vec::new();
    for group in diff.grouped_ops(3) {
        let (Some(first), Some(last)) = (group.first(), group.last()) else {
            continue;
        };
        let old = first.old_range().start..last.old_range().end;
        let new = first.new_range().start..last.new_range().end;
        out.push(DiffLine {
            kind: LineKind::Hunk,
            old: None,
            new: None,
            text: format!(
                "@@ -{},{} +{},{} @@",
                old.start + 1,
                old.len(),
                new.start + 1,
                new.len()
            ),
        });
        for op in &group {
            for change in diff.iter_changes(op) {
                let text = change.value().trim_end_matches(['\n', '\r']).to_string();
                let old = change.old_index().map(|i| i as u32 + 1);
                let new = change.new_index().map(|i| i as u32 + 1);
                out.push(DiffLine {
                    kind: match change.tag() {
                        ChangeTag::Equal => LineKind::Same,
                        ChangeTag::Insert => LineKind::Added,
                        ChangeTag::Delete => LineKind::Removed,
                    },
                    old,
                    new,
                    text,
                });
            }
        }
    }
    out
}

/// The lines a thread is on and the three above them, from the file's
/// diff, as GitHub heads a thread in the conversation.
fn snippet(state: &State, detail: &Detail, comment: &Comment) -> Vec<DiffLine> {
    let Some(text) = state.texts.get(&comment.path) else {
        return Vec::new();
    };
    let head = text
        .head
        .as_ref()
        .and_then(|t| t.as_ref().ok())
        .cloned()
        .unwrap_or_default();
    let base = match detail.change(&comment.path) {
        Some(change) if change.status != Status::Added => text
            .base
            .as_ref()
            .and_then(|t| t.as_ref().ok())
            .cloned()
            .unwrap_or_default(),
        Some(_) => String::new(),
        None => head.clone(),
    };
    let lines = unified(&base, &head);
    let at = |l: &DiffLine| match comment.side {
        Side::Head => l.new == Some(comment.line),
        Side::Base => l.old == Some(comment.line) && l.kind == LineKind::Removed,
    };
    let Some(end) = lines.iter().position(at) else {
        return Vec::new();
    };
    let first = comment.first();
    let start = lines[..=end]
        .iter()
        .rposition(|l| match comment.side {
            Side::Head => l.new == Some(first),
            Side::Base => l.old == Some(first),
        })
        .unwrap_or(end)
        .saturating_sub(3);
    lines[start..=end]
        .iter()
        .filter(|l| l.kind != LineKind::Hunk)
        .cloned()
        .collect()
}

/// The language for a file's colours, by its extension.
fn language(path: &str) -> String {
    kb_app::syntax::language(path).to_string()
}

/// Code's colours, as GitHub's dark theme has them.
fn github_paint(token: kb_app::syntax::Token) -> HighlightStyle {
    use kb_app::syntax::Token;
    let color = |hex: u32| HighlightStyle {
        color: Some(ink(hex).into()),
        ..HighlightStyle::default()
    };
    match token {
        Token::Keyword | Token::Marker => color(0xFF7B72),
        Token::String | Token::Code | Token::Link => color(0xA5D6FF),
        Token::Comment => color(0x9198A1),
        Token::Number | Token::Key => color(0x79C0FF),
        Token::Type => color(0xFFA657),
        Token::Function => color(0xD2A8FF),
        Token::Heading => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..color(0x79C0FF)
        },
        Token::Emphasis => HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        },
    }
}

fn diff_line(line: &DiffLine, language: &str) -> impl IntoElement {
    let (row, number, marker) = match line.kind {
        LineKind::Added => (tint(0x2EA043, 0.15), tint(0x3FB950, 0.3), "+"),
        LineKind::Removed => (tint(0xF85149, 0.1), tint(0xF85149, 0.3), "-"),
        LineKind::Hunk => (tint(0x388BFD, 0.1), tint(0x388BFD, 0.15), ""),
        LineKind::Same => (tint(0x000000, 0.0), tint(0x000000, 0.0), " "),
    };
    let num = |n: Option<u32>| {
        div()
            .flex_none()
            .w(px(52.))
            .h_full()
            .pr(px(10.))
            .flex()
            .justify_end()
            .bg(number)
            .text_color(ink(FG_MUTED))
            .child(n.map(|n| n.to_string()).unwrap_or_default())
    };
    let code: AnyElement = if line.kind == LineKind::Hunk {
        div()
            .text_color(ink(FG_MUTED))
            .child(line.text.clone())
            .into_any_element()
    } else {
        let highlights: Vec<_> = kb_app::syntax::highlight(language, &line.text)
            .into_iter()
            .map(|(range, token)| (range, github_paint(token)))
            .collect();
        StyledText::new(if line.text.is_empty() {
            " ".to_string()
        } else {
            line.text.clone()
        })
        .with_highlights(if line.text.is_empty() { Vec::new() } else { highlights })
        .into_any_element()
    };
    div()
        .h(px(20.))
        .flex()
        .bg(row)
        .map(|d| {
            if line.kind == LineKind::Hunk {
                d.child(
                    div()
                        .flex_none()
                        .w(px(104.))
                        .h_full()
                        .flex()
                        .items_center()
                        .justify_center()
                        .bg(number)
                        .child(octicon("unfold", ACCENT)),
                )
            } else {
                d.child(num(line.old)).child(num(line.new))
            }
        })
        .child(
            div()
                .flex_none()
                .w(px(22.))
                .pl(px(8.))
                .text_color(ink(FG))
                .child(marker),
        )
        .child(
            div()
                .flex_1()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .child(code),
        )
}

/// The Files changed tab: the tree on the left, a box per file on the
/// right with its diff and its threads.
fn files_changed(
    workbench: &Workbench,
    state: &State,
    detail: &Detail,
    row: &ReviewRow,
    send: &Send,
    cx: &mut Context<Workbench>,
) -> AnyElement {
    let _ = (row, cx);
    let viewed = detail.files.iter().filter(|c| c.seen).count();
    let total = detail.files.len();
    let field = workbench.composer.as_ref().map(|f| f.input.clone());
    let at = state.at_file.as_ref().map(|(f, _)| f.clone());
    let threads: BTreeMap<&str, Vec<&Comment>> = detail.comments.iter().fold(BTreeMap::new(), |mut m, c| {
        m.entry(c.path.as_str()).or_default().push(c);
        m
    });
    let toolbar = div()
        .mt(px(16.))
        .h(px(48.))
        .flex()
        .items_center()
        .gap(px(8.))
        .border_b_1()
        .border_color(ink(BORDER))
        .child(icon_button(
            "toggle-file-tree",
            "Toggle the file tree",
            if state.file_tree {
                "sidebar-collapse"
            } else {
                "sidebar-expand"
            },
            send(Action::ToggleFileTree),
        ))
        .children(
            ["Changes from all commits", "File filter", "Conversations", "Jump to"].map(|what| {
                div()
                    .h(px(32.))
                    .px(px(8.))
                    .flex()
                    .items_center()
                    .gap(px(4.))
                    .rounded(px(6.))
                    .text_color(ink(FG_MUTED))
                    .font_weight(FontWeight::MEDIUM)
                    .child(what)
                    .child(octicon("triangle-down", FG_MUTED))
            }),
        )
        .child(div().flex_1())
        .child(
            div()
                .id("viewed-count")
                .test_support()
                .aria_label(format!("{viewed} of {total} files viewed"))
                .flex()
                .items_center()
                .gap(px(8.))
                .text_size(px(12.))
                .text_color(ink(FG_MUTED))
                .child(format!("{viewed} / {total} files viewed"))
                .child(
                    div()
                        .w(px(80.))
                        .h(px(8.))
                        .rounded_full()
                        .bg(tint(NEUTRAL_MUTED, 0.4))
                        .child(div().h_full().rounded_full().bg(ink(SUCCESS)).w(px(if total == 0 {
                            0.
                        } else {
                            80. * viewed as f32 / total as f32
                        }))),
                ),
        )
        .child(primary(
            "copy-for-agent",
            "Copy for agent",
            None,
            send(Action::Run(Command::CopyPrompt)),
        ));
    let tree = file_tree(state, detail, at.as_deref(), &threads, send);
    let boxes = div()
        .id("file-boxes")
        .track_scroll(&workbench.files_scroll)
        .overflow_y_scroll()
        .h_full()
        .flex_1()
        .min_w_0()
        .flex()
        .flex_col()
        .gap(px(16.))
        .pb(px(48.))
        .children(detail.files.iter().map(|change| {
            file_box(
                state,
                detail,
                change,
                threads.get(change.path.as_str()).cloned().unwrap_or_default(),
                at.as_deref() == Some(change.path.as_str()),
                field.clone(),
                send,
            )
        }));
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(toolbar)
        .child(
            div()
                .pt(px(16.))
                .flex_1()
                .min_h_0()
                .flex()
                .gap(px(16.))
                .when(state.file_tree, |d| d.child(tree))
                .child(boxes),
        )
        .into_any_element()
}

fn file_tree(
    state: &State,
    detail: &Detail,
    at: Option<&str>,
    threads: &BTreeMap<&str, Vec<&Comment>>,
    send: &Send,
) -> impl IntoElement {
    let _ = state;
    let paths: Vec<String> = detail.files.iter().map(|c| c.path.clone()).collect();
    let mut folders: BTreeSet<String> = BTreeSet::new();
    for path in &paths {
        let mut dir = String::new();
        for part in path.split('/').collect::<Vec<_>>().iter().rev().skip(1).rev() {
            if !dir.is_empty() {
                dir.push('/');
            }
            dir.push_str(part);
            folders.insert(dir.clone());
        }
    }
    let rows = crate::model::tree_rows(&paths, &folders);
    div()
        .id("file-tree")
        .test_support()
        .flex_none()
        .w(px(300.))
        .h_full()
        .overflow_y_scroll()
        .flex()
        .flex_col()
        .gap(px(8.))
        .child(
            div()
                .h(px(32.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .rounded(px(6.))
                .border_1()
                .border_color(ink(BORDER))
                .text_color(ink(FG_MUTED))
                .child(octicon("filter", FG_MUTED))
                .child("Filter changed files"),
        )
        .child(div().flex().flex_col().children(rows.into_iter().map(|r| {
            let change = detail.change(&r.path);
            let selected = at == Some(r.path.as_str());
            let (icon, color) = match change.map(|c| c.status) {
                Some(Status::Added) => ("diff-added", SUCCESS),
                Some(Status::Deleted) => ("diff-removed", DANGER),
                Some(Status::Renamed) => ("diff-renamed", FG_MUTED),
                Some(Status::Modified) => ("diff-modified", ATTENTION),
                None => ("file-directory-open-fill", 0x7D8590),
            };
            let talk = threads
                .get(r.path.as_str())
                .map(|t| t.iter().filter(|c| !c.resolved).count())
                .unwrap_or(0);
            let new = threads.get(r.path.as_str()).is_some_and(|t| t.iter().any(|c| c.new));
            let seen = change.is_some_and(|c| c.seen);
            div()
                .id(SharedString::from(format!("file-tree-{}", r.path)))
                .test_support()
                .role(Role::TreeItem)
                .aria_label(r.path.clone())
                .relative()
                .h(px(32.))
                .pl(px(8. + 16. * r.depth as f32))
                .pr(px(8.))
                .flex()
                .items_center()
                .gap(px(6.))
                .rounded(px(6.))
                .when(selected, |d| d.bg(ink(CONTROL)))
                .when(r.folder, |d| d.text_color(ink(FG_MUTED)))
                .cursor_pointer()
                .hover(|s| s.bg(ink(CONTROL_HOVER)))
                .when(!r.folder, |d| d.on_click(send(Action::JumpTo(r.path.clone(), None))))
                .when(selected, |d| {
                    d.child(
                        div()
                            .absolute()
                            .left(px(-8.))
                            .top(px(6.))
                            .w(px(4.))
                            .h(px(20.))
                            .rounded(px(2.))
                            .bg(ink(ACCENT)),
                    )
                })
                .child(octicon(
                    if r.folder { "file-directory-open-fill" } else { "file" },
                    if r.folder { 0x7D8590 } else { FG_MUTED },
                ))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .when(seen, |d| d.text_color(ink(FG_MUTED)))
                        .when(change.is_some_and(|c| c.status == Status::Deleted), |d| {
                            d.line_through()
                        })
                        .child(r.name.clone()),
                )
                .when(talk > 0, |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(2.))
                            .text_size(px(12.))
                            .text_color(ink(if new { ACCENT } else { FG_MUTED }))
                            .child(octicon("comment", if new { ACCENT } else { FG_MUTED }))
                            .child(talk.to_string()),
                    )
                })
                .when(!r.folder, |d| d.child(octicon(icon, color)))
        })))
}

#[allow(clippy::too_many_arguments)]
fn file_box(
    state: &State,
    detail: &Detail,
    change: &Change,
    threads: Vec<&Comment>,
    selected: bool,
    field: Option<Entity<TextareaState>>,
    send: &Send,
) -> impl IntoElement {
    let path = change.path.clone();
    let folded =
        state.folded.contains(&path) || (change.seen && !selected && !state.folded.contains(&format!("!{path}")));
    let (added, removed) = (change.added.unwrap_or(0), change.removed.unwrap_or(0));
    let lines = diff_for(state, change);
    let open_threads: Vec<&Comment> = threads.iter().copied().filter(|c| !c.resolved).collect();
    let language = language(&path);
    let composer = state.composer.clone();
    let mut body = div()
        .font_family(kb_app::theme::mono())
        .text_size(px(12.))
        .line_height(px(20.));
    match &lines {
        None => {
            body = body.child(div().p(px(16.)).text_color(ink(FG_MUTED)).child("Loading the diff…"));
        }
        Some(lines) if lines.is_empty() => {
            body = body.child(
                div()
                    .p(px(16.))
                    .font_family(kb_app::theme::sans())
                    .text_color(ink(FG_MUTED))
                    .child(match change.status {
                        Status::Renamed => "File renamed without changes.",
                        _ => "No changes to show.",
                    }),
            );
        }
        Some(lines) => {
            for line in lines.iter().take(1500) {
                body = body.child(diff_line(line, &language));
                let here: Vec<&&Comment> = open_threads
                    .iter()
                    .filter(|c| match c.side {
                        Side::Head => line.kind != LineKind::Removed && line.new == Some(c.line),
                        Side::Base => line.kind == LineKind::Removed && line.old == Some(c.line),
                    })
                    .collect();
                for comment in here {
                    body = body.child(
                        div()
                            .px(px(16.))
                            .py(px(8.))
                            .bg(ink(BG_MUTED))
                            .border_t_1()
                            .border_b_1()
                            .border_color(ink(BORDER))
                            .font_family(kb_app::theme::sans())
                            .text_size(px(14.))
                            .line_height(relative(1.5))
                            .child(thread_box(
                                state,
                                detail,
                                comment,
                                composer.as_ref(),
                                field.clone(),
                                send,
                                false,
                            )),
                    );
                }
            }
            if lines.len() > 1500 {
                body = body.child(
                    div()
                        .p(px(16.))
                        .font_family(kb_app::theme::sans())
                        .text_color(ink(FG_MUTED))
                        .child(
                            "Large diffs show their first 1,500 lines here. Open the file in the editor for the rest.",
                        ),
                );
            }
        }
    }
    div()
        .id(SharedString::from(format!("file-{path}")))
        .test_support()
        .role(Role::Group)
        .aria_label(path.clone())
        .flex_none()
        .rounded(px(6.))
        .border_1()
        .border_color(ink(if selected { ACCENT } else { BORDER }))
        .overflow_hidden()
        .child(
            div()
                .h(px(44.))
                .px(px(8.))
                .flex()
                .items_center()
                .gap(px(8.))
                .bg(ink(BG_MUTED))
                .when(!folded, |d| d.border_b_1().border_color(ink(BORDER)))
                .child(
                    div()
                        .id(SharedString::from(format!("fold-{path}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(if folded { "Show the diff" } else { "Hide the diff" })
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(ink(CONTROL_HOVER)))
                        .on_click(send(Action::FoldFile(
                            if change.seen && !state.folded.contains(&path) {
                                format!("!{path}")
                            } else {
                                path.clone()
                            },
                        )))
                        .child(octicon(if folded { "chevron-right" } else { "chevron-down" }, FG_MUTED)),
                )
                .child(
                    div()
                        .font_family(kb_app::theme::mono())
                        .text_size(px(12.))
                        .child(format!("{}", added + removed)),
                )
                .child(blocks(added, removed))
                .child(
                    div()
                        .id(SharedString::from(format!("file-name-{path}")))
                        .test_support()
                        .role(Role::Link)
                        .aria_label(format!("Open {path} in the editor"))
                        .min_w_0()
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_family(kb_app::theme::mono())
                        .text_size(px(12.))
                        .font_weight(FontWeight::SEMIBOLD)
                        .cursor_pointer()
                        .hover(|s| s.text_color(ink(ACCENT)))
                        .when(change.status == Status::Deleted, |d| {
                            d.line_through().text_color(ink(FG_MUTED))
                        })
                        .on_click(send(Action::JumpTo(path.clone(), None)))
                        .child(match &change.from {
                            Some(from) => format!("{from} → {path}"),
                            None => path.clone(),
                        }),
                )
                .child(octicon("copy", FG_MUTED))
                .child(div().flex_1())
                .when(!open_threads.is_empty(), |d| {
                    d.child(
                        div()
                            .flex()
                            .items_center()
                            .gap(px(4.))
                            .text_size(px(12.))
                            .text_color(ink(FG_MUTED))
                            .child(octicon("comment", FG_MUTED))
                            .child(open_threads.len().to_string()),
                    )
                })
                .child(
                    div()
                        .id(SharedString::from(format!("viewed-{path}")))
                        .test_support()
                        .role(Role::CheckBox)
                        .aria_label(if change.seen { "Viewed" } else { "Not viewed" })
                        .h(px(28.))
                        .px(px(8.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .rounded(px(6.))
                        .border_1()
                        .border_color(ink(if change.seen { 0x1F6FEB } else { BORDER }))
                        .bg(if change.seen {
                            tint(0x388BFD, 0.15)
                        } else {
                            ink(CONTROL).into()
                        })
                        .text_size(px(12.))
                        .cursor_pointer()
                        .on_click(send(Action::MarkSeen(vec![path.clone()], change.seen)))
                        .child(
                            div()
                                .size(px(14.))
                                .rounded(px(3.))
                                .flex()
                                .items_center()
                                .justify_center()
                                .border_1()
                                .border_color(ink(if change.seen { ACCENT } else { FG_MUTED }))
                                .when(change.seen, |d| {
                                    d.bg(ink(ACCENT)).child(octicon("check", 0xFFFFFF).size(px(12.)))
                                }),
                        )
                        .child("Viewed"),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("open-{path}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Open {path} in the editor"))
                        .size(px(28.))
                        .flex()
                        .items_center()
                        .justify_center()
                        .rounded(px(6.))
                        .cursor_pointer()
                        .hover(|s| s.bg(ink(CONTROL_HOVER)))
                        .on_click(send(Action::OpenInEditor(path.clone())))
                        .child(octicon("file-code", FG_MUTED)),
                ),
        )
        .when(!folded, |d| d.child(body))
}

/// A file's diff, once both sides are read: `None` until then.
fn diff_for(state: &State, change: &Change) -> Option<Vec<DiffLine>> {
    let text: &Text = state.texts.get(&change.path)?;
    let head = match change.status {
        Status::Deleted => String::new(),
        _ => text.head.as_ref()?.as_ref().ok()?.clone(),
    };
    let base = match change.status {
        Status::Added => String::new(),
        _ => text.base.as_ref()?.as_ref().ok()?.clone(),
    };
    Some(unified(&base, &head))
}
