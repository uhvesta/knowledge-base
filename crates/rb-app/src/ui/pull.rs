//! The pull request view: rb's reviews drawn the way GitHub draws pull
//! requests, with its skeleton and its dark colours. `/pulls` lists them,
//! and `/pull/7` shows one: its conversation, its commits and its files
//! changed. The Code tab goes back to the editor.

use gpui_kit::component::input::{Textarea, TextareaState};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use similar::{ChangeTag, TextDiff};

use super::{Workbench, ago, markdown};

pub(super) mod comments;
pub(crate) mod defs;
pub(super) mod files;
pub(super) mod hit;
pub(super) mod lists;
pub(super) mod manage;
pub(super) mod sessions;
use crate::api::{Change, Comment, Detail, ReviewRow, Side, Status, Verdict};
use crate::model::{Action, Command, Composer, State, Text, View};

/// A name in Files changed under the pointer with ⌘, Ctrl or ⌥ down: a
/// link to its definition, underlined.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct PullHover {
    pub path: String,
    pub side: Side,
    pub line: u32,
    pub span: std::ops::Range<usize>,
    pub word: String,
    pub at: Point<Pixels>,
}

impl PullHover {
    pub(crate) fn as_word(&self) -> crate::model::Word {
        crate::model::Word {
            path: self.path.clone(),
            line: self.line,
            word: self.word.clone(),
            side: self.side,
            col: Some(self.span.start as u32),
        }
    }

    fn same(&self, other: &PullHover) -> bool {
        self.path == other.path && self.side == other.side && self.line == other.line && self.span == other.span
    }
}

impl Workbench {
    /// The pointer moved over a name in Files changed, or off it.
    pub(crate) fn pull_hovered(&mut self, hover: Option<PullHover>, cx: &mut Context<Self>) {
        let hover = hover.filter(|h| self.read(|s| s.uh_extras && s.leads(&h.as_word()) != Some(false)));
        let same = match (&self.pull_hover, &hover) {
            (Some(a), Some(b)) => a.same(b),
            (None, None) => true,
            _ => false,
        };
        if !same {
            self.pull_hover = hover;
            cx.notify();
        }
    }
}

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
    /// The green button under the pointer.
    pub const SUCCESS_HOVER: u32 = 0x2EA044;
    pub const DANGER: u32 = 0xF85149;
    pub const ATTENTION: u32 = 0xD29922;
    pub const DONE: u32 = 0xAB7DF8;
    pub const BORDER: u32 = 0x3D444D;
    pub const BORDER_MUTED: u32 = 0x2F353D;
    pub const CONTROL: u32 = 0x212830;
    pub const CONTROL_HOVER: u32 = 0x262C36;
    pub const UNDERLINE: u32 = 0xF78166;
    pub const NEUTRAL_MUTED: u32 = 0x656C76;
    /// A label that says nothing good or bad.
    pub const NEUTRAL: u32 = 0x8B949E;
    /// On a button or a tick in a full colour. A shade off white, so that a
    /// skin can tell it from [`crate::theme::BRIGHT`].
    pub const ON_COLOR: u32 = 0xFFFFFD;
    pub const FOLDER: u32 = 0x7D8590;
    pub const VIEWED: u32 = 0x1F6FEB;
    pub const RESOLVED: u32 = 0x1A7F37;
    /// Behind a diff's lines and their numbers, thinned out: a hunk's
    /// header, and the lines picked for a comment. Added and removed lines
    /// take [`SUCCESS_BORDER`], [`SUCCESS`] and [`DANGER`].
    pub const HUNK: u32 = 0x388BFD;
    pub const PICKED: u32 = 0xBB8009;
    /// Code.
    pub const KEYWORD: u32 = 0xFF7B72;
    pub const STRING: u32 = 0xA5D6FF;
    pub const COMMENT: u32 = 0x9198A1;
    pub const NUMBER: u32 = 0x79C0FF;
    pub const TYPE: u32 = 0xFFA657;
    pub const FUNCTION: u32 = 0xD2A8FF;
}

use primer::*;

fn ink(hex: u32) -> Rgba {
    gpui_kit::rgb(crate::skin::color(hex))
}

fn tint(hex: u32, a: f32) -> Hsla {
    let mut c: Hsla = ink(hex).into();
    c.a = a;
    c
}

/// An Octicon, 16 pixels.
pub(super) fn octicon(name: &str, color: u32) -> Svg {
    svg()
        .flex_none()
        .path(SharedString::from(format!("kb/octicon/{name}.svg")))
        .size(px(16.))
        .text_color(ink(color))
}

/// A button, as `test_support` gives it back.
type Button = gpui_kit::base::ObservedElement<Stateful<Div>>;

/// What a click does.
pub(super) type OnClick = Box<dyn Fn(&ClickEvent, &mut Window, &mut App)>;

/// Makes a click send an action.
pub(super) type Send = std::rc::Rc<dyn Fn(Action) -> OnClick>;

pub(super) fn sender(cx: &mut Context<Workbench>) -> Send {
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

/// The session card a chip opens, over the editor view too.
pub(super) fn session_card(state: &State, cx: &mut Context<Workbench>) -> Option<AnyElement> {
    let send = sender(cx);
    sessions::card(state, &send)
}

/// The whole page, for whichever view shows.
pub fn view(workbench: &Workbench, state: &State, cx: &mut Context<Workbench>) -> AnyElement {
    let send = sender(cx);
    let row = state.review.as_deref().and_then(|n| state.review_row(n)).cloned();
    let count = match &state.reviews {
        Some(Ok(r)) => r.reviews.len(),
        _ => 0,
    };
    if state.view == View::Files
        && let (Some(detail), Some(row)) = (state.detail(), &row)
    {
        let page = files::page(workbench, state, detail, row, count, &send, cx);
        return frame(workbench, page, state, &send);
    }
    let body: AnyElement = match state.view {
        View::Pulls | View::Editor | View::Comments => lists::page(workbench, state, &send, &cx.entity().downgrade()),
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
    // The whole page scrolls, header and all, as GitHub's does.
    let page = div()
        .id("pull-scroll")
        .size_full()
        .overflow_y_scroll()
        .track_scroll(&workbench.pull_scroll)
        .when(!state.piece, |d| {
            d.child(header(state, row.as_ref(), &send, &cx.entity().downgrade()))
        })
        .child(body)
        .into_any_element();
    frame(workbench, page, state, &send)
}

/// The page in the view's frame, with a notice over it when there is one,
/// and an agent session's card when one is open.
fn frame(workbench: &Workbench, page: AnyElement, state: &State, send: &Send) -> AnyElement {
    div()
        .id("pull-view")
        .test_support()
        .size_full()
        .relative()
        .bg(ink(BG))
        .text_color(ink(FG))
        .font_family(crate::skin::sans())
        .text_size(px(14.))
        .line_height(relative(1.5))
        .child(page)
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
        .children(sessions::card(state, send))
        .children(manage::dialogs(workbench, state, send))
        .into_any_element()
}

/// GitHub's header: the bar with the repository's name, and its tabs.
fn header(state: &State, row: Option<&ReviewRow>, send: &Send, me: &WeakEntity<Workbench>) -> impl IntoElement {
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
                .child(lists::crumb(state, row, send, me))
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
                    send(if row.is_some() && state.view != View::Pulls {
                        // As `.` on a pull request: the editor in pull
                        // request mode.
                        Action::OpenPullMode(false)
                    } else {
                        Action::ShowView(View::Editor)
                    }),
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
        .child(lists::tabs(state, row, send))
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
            ink(SUCCESS_HOVER),
            tint(ON_COLOR, 0.1),
            ON_COLOR,
            ON_COLOR,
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

/// Gives the agent the comments that wait, in a piece, where the app does
/// that; and what rb web has instead.
fn give_button(id: &'static str, state: &State, row: &ReviewRow, send: &Send) -> Option<Button> {
    let text: SharedString = match (state.piece, row.pending) {
        (false, _) => "Copy for agent".into(),
        (true, 0) => return None,
        (true, n) => format!("Send {}", crate::model::plural(n, "comment")).into(),
    };
    Some(primary(id, text, None, send(Action::Run(Command::CopyPrompt))))
}

fn author_of(row: &ReviewRow) -> String {
    row.opened_by.clone().unwrap_or_else(|| "you".into())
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
    div()
        .w_full()
        .max_w(px(1280.))
        .mx_auto()
        .px(px(if state.piece { 24. } else { 32. }))
        .pt(px(if state.piece { 18. } else { 24. }))
        .pb(px(48.))
        .flex()
        .flex_col()
        .child(pull_head(state, detail, row, send))
        .child(match state.view {
            View::Commits => commit_list(detail, row),
            _ => conversation(workbench, state, detail, row, send, cx),
        })
        .into_any_element()
}

/// Its number after its title. One that nobody gave a number has none, and
/// neither has one whose title ends with it.
fn number_of(row: &ReviewRow) -> String {
    match row.number {
        0 => String::new(),
        n if row.title.as_ref().is_some_and(|t| t.ends_with(&format!("#{n}"))) => String::new(),
        n => format!(" #{n}"),
    }
}

/// Changes that an app shows and that nobody asks to merge.
fn plain(state: &State, row: &ReviewRow) -> bool {
    state.piece && row.base.is_empty()
}

/// The pull request's title, its state and its tabs.
fn pull_head(state: &State, detail: &Detail, row: &ReviewRow, send: &Send) -> Div {
    let title = row.title.clone().unwrap_or_else(|| row.name.clone());
    let (added, removed) = detail.lines();
    let commits = detail.commits.len();
    let threads = detail.comments.len() + detail.context.len();
    let branch = row.branch.clone().unwrap_or_else(|| "HEAD".into());
    let files = state.view == View::Files;
    let number = number_of(row);
    let plain = plain(state, row);
    div()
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
                        .map(|d| {
                            if state.piece {
                                d.text_size(px(26.)).line_height(px(34.))
                            } else {
                                d.text_size(px(32.)).line_height(px(42.))
                            }
                        })
                        .child(crate::ui::select::styled(
                            "title",
                            0,
                            format!("{title}{number}"),
                            [(
                                title.len()..title.len() + number.len(),
                                HighlightStyle {
                                    color: Some(ink(FG_MUTED).into()),
                                    font_weight: Some(FontWeight::LIGHT),
                                    ..HighlightStyle::default()
                                },
                            )],
                        )),
                )
                .child(
                    div()
                        .pt(px(if state.piece { 1. } else { 6. }))
                        .flex()
                        .gap(px(8.))
                        .when(!state.piece || row.link.is_some(), |d| {
                            d.child(button(
                                "copy-link",
                                "Copy link",
                                Some("link"),
                                send(Action::Run(Command::CopyLink)),
                            ))
                        })
                        .child(primary(
                            "code-button",
                            "Code",
                            Some("code"),
                            send(Action::OpenPullMode(false)),
                        )),
                ),
        )
        .children((!plain).then(|| {
            div()
                .mt(px(8.))
                .pb(px(16.))
                .flex()
                .flex_wrap()
                .items_center()
                .gap(px(8.))
                .child(manage::state_badge(row))
                .children(manage::head_marks(row))
                .child(
                    div()
                        .font_weight(FontWeight::SEMIBOLD)
                        .child(sel("author", author_of(row))),
                )
                .child(div().text_color(ink(FG_MUTED)).child(sel(
                    "merge",
                    format!(
                        "wants to merge {}",
                        row.merges(if state.piece { commits } else { commits.max(1) })
                    ),
                )))
                .child(branch_name(&row.base))
                .child(div().text_color(ink(FG_MUTED)).child(sel("from", "from")))
                .child(branch_name(&branch))
                .when_some(row.github(), |d, github| {
                    d.child(div().text_color(ink(FG_MUTED)).child(format!("· review of {github}")))
                })
                .children(
                    detail
                        .sessions
                        .iter()
                        .take(4)
                        .enumerate()
                        .filter_map(|(i, s)| sessions::chip(format!("head-chip-{i}"), Some(&s.meta), send)),
                )
        }))
        .when(plain, |d| d.gap(px(8.)))
        .child(
            div()
                .flex()
                .items_end()
                .gap(px(8.))
                .border_b_1()
                .border_color(ink(BORDER))
                .when(state.piece, |d| d.overflow_x_hidden())
                .child(pull_tab(
                    "tab-conversation",
                    "Conversation",
                    "comment-discussion",
                    threads,
                    state.view == View::Conversation,
                    send(Action::ShowView(View::Conversation)),
                ))
                .when(!plain || commits > 0, |d| {
                    d.child(pull_tab(
                        "tab-commits",
                        "Commits",
                        "git-commit",
                        commits,
                        state.view == View::Commits,
                        send(Action::ShowView(View::Commits)),
                    ))
                })
                .child(pull_tab(
                    "tab-files",
                    "Files changed",
                    "file-diff",
                    detail.files.len(),
                    files,
                    send(Action::ShowView(View::Files)),
                ))
                .child(div().flex_1())
                .when(manage::can_post(row) && !files, |d| {
                    d.child(
                        div()
                            .pb(px(10.))
                            .child(manage::finish_button("head-finish-review", row, send)),
                    )
                })
                .child(
                    div()
                        .id("diffstat")
                        .test_support()
                        .aria_label(format!("{added} lines added, {removed} removed"))
                        .pb(px(10.))
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .font_family(crate::skin::mono())
                        .text_size(px(12.))
                        .child(div().text_color(ink(SUCCESS)).child(format!("+{added}")))
                        .child(div().text_color(ink(DANGER)).child(format!("−{removed}")))
                        .child(blocks(added, removed)),
                ),
        )
}

fn branch_name(name: &str) -> impl IntoElement {
    div()
        .px(px(6.))
        .rounded(px(6.))
        .bg(tint(HUNK, 0.15))
        .text_color(ink(ACCENT))
        .font_family(crate::skin::mono())
        .text_size(px(12.))
        .line_height(px(20.))
        .child(sel("branch", name.to_string()))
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
                            .child(
                                div()
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .child(sel("subject", c.subject.clone())),
                            )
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
                            .font_family(crate::skin::mono())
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
    let filter = state.session_filter.as_deref();
    let mut items: Vec<(u64, Item)> = Vec::new();
    for note in detail
        .context
        .iter()
        .filter(|c| c.kind != "description" && filter.is_none())
    {
        items.push((note.at, Item::Note(note)));
    }
    for comment in &detail.comments {
        let touched = sessions::shown(filter, comment.meta.as_ref())
            || comment.replies.iter().any(|r| sessions::shown(filter, r.meta.as_ref()));
        if touched {
            items.push((comment.at, Item::Thread(comment)));
        }
    }
    if detail.commits.iter().any(|c| sessions::shown(filter, c.meta.as_ref())) {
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
    let said = !plain(state, row) || description.is_some();
    timeline = timeline.children(said.then(|| {
        comment_box(
            "description",
            &opener,
            row.opened_at.max(description.map_or(0, |d| d.at)),
            "opened this pull request",
            description
                .map(|d| d.text().to_string())
                .filter(|t| !t.trim().is_empty()),
            true,
            sessions::chip("chip-opened", row.opened_meta.as_ref(), send),
            state.piece,
        )
    }));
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
                None,
                state.piece,
            )),
            Item::Commits => timeline.child(commits_item(detail, &opener, filter, send)),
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
        .children(sessions::filter_banner(state, send))
        .child(timeline)
        .children(manage::stack_box(state, row, send))
        .child(merge_box(state, detail, row, send))
        .child(pull_composer(state, composer.as_ref(), field, row, send));
    let _ = cx;
    div()
        .mt(px(24.))
        .flex()
        .gap(px(24.))
        // Beside the conversation where there's room, and under it otherwise.
        .when(state.piece, |d| d.flex_wrap())
        .child(main.when(state.piece, |d| d.flex_basis(px(540.))))
        .child(sidebar(workbench, state, detail, row, send))
        .into_any_element()
}

/// A comment in the timeline: avatar, a box with a caret, its header and
/// its markdown.
#[allow(clippy::too_many_arguments)]
fn comment_box(
    id: impl Into<SharedString>,
    author: &str,
    at: u64,
    verb: &str,
    body: Option<String>,
    by_opener: bool,
    chip: Option<AnyElement>,
    piece: bool,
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
                            .children(chip)
                            .child(div().flex_1())
                            .when(agent, |d| d.child(role("agent")))
                            .when(by_opener, |d| d.child(role("Author")))
                            // These do nothing yet, which an app shows no button for.
                            .when(!piece, |d| d.child(octicon("kebab-horizontal", FG_MUTED))),
                    )
                    .child(
                        div()
                            .p(px(16.))
                            .flex()
                            .flex_col()
                            .gap(px(16.))
                            .child(match body {
                                Some(body) => div()
                                    .id("body")
                                    .test_support()
                                    .child(github_markdown(&body))
                                    .into_any_element(),
                                None => div()
                                    .italic()
                                    .text_color(ink(FG_MUTED))
                                    .child("No description provided.")
                                    .into_any_element(),
                            })
                            .when(!piece, |d| {
                                d.child(
                                    div()
                                        .size(px(28.))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .rounded_full()
                                        .border_1()
                                        .border_color(ink(BORDER))
                                        .child(octicon("smiley", FG_MUTED)),
                                )
                            }),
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

fn commits_item(detail: &Detail, opener: &str, filter: Option<&str>, send: &Send) -> impl IntoElement {
    let commits: Vec<&crate::api::Commit> = detail
        .commits
        .iter()
        .filter(|c| sessions::shown(filter, c.meta.as_ref()))
        .collect();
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
                    crate::model::plural(commits.len(), "commit"),
                    ago(commits.last().map_or(0, |c| c.at))
                ))),
        )
        .children(commits.iter().take(20).enumerate().map(|(n, c)| {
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
                        .child(sel("subject", c.subject.clone())),
                )
                .children(sessions::chip(format!("commit-chip-{n}"), c.meta.as_ref(), send))
                .child(
                    div()
                        .font_family(crate::skin::mono())
                        .text_color(ink(FG_MUTED))
                        .child(c.sha.chars().take(7).collect::<String>()),
                )
        }))
}

pub(super) fn is_agent(author: &str) -> bool {
    let lower = author.to_lowercase();
    !author.contains('@')
        && (lower.contains("claude") || lower.ends_with("agent") || lower == "codex" || lower == "cheaphand")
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
    // On the whole change, which an app may keep as a comment.
    let whole = comment.path.is_empty();
    let verb = if whole {
        "commented"
    } else if comment.suggested {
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
                .child(badge(if whole { "comment" } else { "eye" }, FG_MUTED, CONTROL))
                .child(markdown::avatar(&comment.author, 20.))
                .child(div().font_weight(FontWeight::SEMIBOLD).child(comment.author.clone()))
                .child(
                    div()
                        .text_color(ink(FG_MUTED))
                        .child(format!("{verb} {}", ago(comment.at))),
                )
                .when(suggested, |d| d.child(label("Waiting for you", ATTENTION)))
                .when(comment.resolved, |d| d.child(label("Resolved", NEUTRAL))),
        )
        .child(
            div()
                .pl(px(40.))
                .child(thread_box(state, detail, comment, composer, field, send, !whole)),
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
    let mut messages = vec![(
        comment.author.clone(),
        comment.body.clone(),
        comment.at,
        comment.meta.clone(),
        false,
    )];
    messages.extend(
        comment
            .replies
            .iter()
            .map(|r| (r.author.clone(), r.body.clone(), r.at, r.meta.clone(), r.resolves)),
    );
    let changed: Vec<_> = comment.replies.iter().map(|r| r.changed.clone()).collect();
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
                            .font_family(crate::skin::mono())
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
                        .font_family(crate::skin::mono())
                        .text_size(px(12.))
                        .line_height(px(20.))
                        .border_b_1()
                        .border_color(ink(BORDER))
                        .children(lines.iter().map(|l| diff_line(l, &lang))),
                )
            })
        })
        .children(
            messages
                .into_iter()
                .enumerate()
                .map(|(n, (author, body, at, meta, resolves))| {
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
                                        .child(
                                            div()
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .child(sel("author", author.clone())),
                                        )
                                        .child(div().text_size(px(12.)).text_color(ink(FG_MUTED)).child(ago(at)))
                                        .when(is_agent(&author) || meta.is_some(), |d| d.child(role("agent")))
                                        .children(sessions::chip(format!("chip-{id}-{n}"), meta.as_ref(), send))
                                        .when(resolves, |d| d.child(label("Resolved this", SUCCESS)))
                                        .when(n == 0, |d| d.children(manage::pending_mark(state, comment)))
                                        .when(n == last && comment.new, |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!("new-{id}")))
                                                    .test_support()
                                                    .aria_label("New to you")
                                                    .child(label("New", ACCENT)),
                                            )
                                        })
                                        .when(n == 0 && comment.note, |d| {
                                            d.child(
                                                div()
                                                    .id(SharedString::from(format!("note-mark-{id}")))
                                                    .test_support()
                                                    .aria_label("An agent's note on what this hunk does and why")
                                                    .flex()
                                                    .items_center()
                                                    .gap(px(4.))
                                                    .child(octicon("light-bulb", FG_MUTED).size(px(12.)))
                                                    .child(label("Hunk note", NEUTRAL)),
                                            )
                                        })
                                        .when(n == 0 && comment.suggested, |d| {
                                            let (text, tone) = match comment.verdict {
                                                Some(Verdict::Accepted) => ("Accepted", SUCCESS),
                                                Some(Verdict::Dismissed) => ("Dismissed", NEUTRAL),
                                                None => ("Self-review", ATTENTION),
                                            };
                                            d.child(label(text, tone))
                                        })
                                        .when(n == 0 && comment.draft, |d| d.child(label("Not sent yet", NEUTRAL))),
                                )
                                .child(github_markdown(&body))
                                .children(n.checked_sub(1).and_then(|r| changed[r].as_ref()).map(|c| {
                                    div()
                                        .flex()
                                        .gap(px(4.))
                                        .text_size(px(12.))
                                        .text_color(ink(FG_MUTED))
                                        .child("changed")
                                        .child(
                                            div()
                                                .id(SharedString::from(format!("changed-{id}-{n}")))
                                                .test_support()
                                                .role(Role::Link)
                                                .aria_label(format!("Go to {} line {}", c.path, c.line))
                                                .font_family(crate::skin::mono())
                                                .text_color(ink(ACCENT))
                                                .cursor_pointer()
                                                .hover(|s| s.underline())
                                                .on_click(send(Action::JumpTo(c.path.clone(), Some(c.line))))
                                                .child(format!("{}:{}", c.path, c.line)),
                                        )
                                })),
                        )
                }),
        )
        .when(comment.awaits, |d| {
            d.child(
                div()
                    .id(SharedString::from(format!("awaits-{id}")))
                    .test_support()
                    .px(px(16.))
                    .py(px(10.))
                    .flex()
                    .items_center()
                    .gap(px(8.))
                    .border_t_1()
                    .border_color(ink(BORDER_MUTED))
                    .text_size(px(12.))
                    .text_color(ink(FG_MUTED))
                    .child(div().size(px(8.)).rounded_full().bg(ink(ACCENT)))
                    .child("Working on it"),
            )
        })
        .when(comment.draft, |d| {
            d.child(div().px(px(16.)).pb(px(12.)).flex().justify_end().child(small_button(
                format!("remove-{id}"),
                "Remove",
                send(Action::Resolve(id, true)),
            )))
        })
        .when(!comment.draft, |d| {
            d.child(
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
                        (Some(composer), Some(field)) => {
                            d.child(composer_field(state, composer, &field, send, "Reply"))
                        }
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
                            // The conversation's own header says so there.
                            .when(comment.resolved && !with_lines && !comment.path.is_empty(), |d| {
                                d.child(
                                    div()
                                        .id(SharedString::from(format!("resolved-{id}")))
                                        .test_support()
                                        .child(label("✓ Resolved", RESOLVED)),
                                )
                            })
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
        })
}

/// What's being written, with Cancel and its send button.
fn composer_field(
    state: &State,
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
                .child(Textarea::new(field).appearance(false)),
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
                        .child(format!(
                            "Markdown is supported · {}Enter {}",
                            if state.mac { "⌘" } else { "Ctrl+" },
                            // A comment in a piece waits for the app's own Send.
                            if state.piece && verb != "Reply" {
                                "adds it"
                            } else {
                                "sends"
                            }
                        )),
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
                    .child(octicon(if done { "check" } else { "alert" }, ON_COLOR)),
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
                    .child(octicon("git-pull-request", if all_clear { ON_COLOR } else { FG_MUTED })),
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
                .children((!state.piece).then(|| check(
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
                )))
                .child(check(
                    "check-viewed",
                    viewed == total,
                    format!("{viewed} of {} viewed", crate::model::plural(total, "file")),
                    if state.piece {
                        "Tick a file off in Files changed once you've read it.".into()
                    } else {
                        "Viewed is Mark as Seen: the editor stops colouring the file.".into()
                    },
                ))
                .when(state.piece, |d| {
                    d.child(
                        div()
                            .px(px(16.))
                            .py(px(16.))
                            .flex()
                            .items_center()
                            .gap(px(12.))
                            .bg(ink(BG_MUTED))
                            .children(give_button("give-comments", state, row, send))
                            .child(div().min_w_0().text_color(ink(FG_MUTED)).child(match (row.pending, open) {
                                (0, 0) => "Comment on any line in Files changed. The agent sees nothing until you send it.".to_string(),
                                (0, n) => crate::model::plural(n, "open thread"),
                                _ => "The agent answers each one here.".to_string(),
                            })),
                    )
                })
                .when(!state.piece, |d| d.child(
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
                                        .font_family(crate::skin::mono())
                                        .text_size(px(12.))
                                        .text_color(ink(FG))
                                        .child(format!("rb pull {}", row.number)),
                                )
                                .child(format!("· {}", crate::model::plural(open, "open thread"))),
                        ),
                )),
        )
}

/// The box at the foot of the conversation, for a comment on the whole
/// pull request. It's kept with the review as a note.
fn pull_composer(
    state: &State,
    composer: Option<&Composer>,
    field: Option<Entity<TextareaState>>,
    row: &ReviewRow,
    send: &Send,
) -> impl IntoElement {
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
                        (Some(composer), Some(field)) => {
                            d.child(composer_field(state, composer, &field, send, "Comment"))
                        }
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
                            .when(!state.piece, |d| {
                                d.child(
                                    button(
                                        "remove-review",
                                        "Remove review",
                                        Some("trash"),
                                        send(Action::Run(Command::RemoveReview)),
                                    )
                                    .text_color(ink(DANGER)),
                                )
                                .children(manage::foot_buttons(row, send))
                            })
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
fn sidebar(workbench: &Workbench, state: &State, detail: &Detail, row: &ReviewRow, send: &Send) -> impl IntoElement {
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
                    // There's nothing to set, in a piece.
                    .when(!state.piece, |d| d.child(octicon("gear", FG_MUTED))),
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
        .when(row.local, |d| d.child(label("local", NEUTRAL)))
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
                .child(sel("branch", row.branch.clone().unwrap_or_else(|| "HEAD".into()))),
        )
        .when(!state.piece || !row.path.is_empty(), |d| {
            d.child(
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
            )
        });
    // One that an app shows may have none.
    let linked = !state.piece || row.link.is_some();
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
                .font_family(crate::skin::mono())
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
        .when(!state.piece, |d| {
            d.children(manage::sidebar_sections(workbench, state, row, send))
                .child(section("Sessions", sessions::sidebar_box(detail, send)))
                .child(section("Labels", labels.into_any_element()))
        })
        .when(!plain(state, row), |d| {
            d.child(section("Development", development.into_any_element()))
        })
        .when(linked, |d| d.child(section("Link", link.into_any_element())))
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

/// Text that selects and copies, numbered in reading order.
fn sel(kind: &str, text: impl Into<SharedString>) -> gpui_kit::base::SelectableText {
    crate::ui::select::text(kind, text)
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

/// [`unified`], showing some of the lines it would leave out too: ranges of
/// the file as it is now, both ends counted.
pub fn unified_with(base: &str, head: &str, also: &[(u32, u32)]) -> Vec<DiffLine> {
    if also.is_empty() {
        return unified(base, head);
    }
    let diff = TextDiff::from_lines(base, head);
    let lines: Vec<DiffLine> = diff
        .iter_all_changes()
        .map(|change| DiffLine {
            kind: match change.tag() {
                ChangeTag::Equal => LineKind::Same,
                ChangeTag::Insert => LineKind::Added,
                ChangeTag::Delete => LineKind::Removed,
            },
            old: change.old_index().map(|i| i as u32 + 1),
            new: change.new_index().map(|i| i as u32 + 1),
            text: change.value().trim_end_matches(['\n', '\r']).to_string(),
        })
        .collect();
    let mut shown: Vec<bool> = lines
        .iter()
        .map(|l| {
            l.new
                .is_some_and(|n| also.iter().any(|(from, to)| (*from..=*to).contains(&n)))
        })
        .collect();
    for (i, line) in lines.iter().enumerate() {
        if line.kind != LineKind::Same {
            let to = (i + 4).min(lines.len());
            shown[i.saturating_sub(3)..to].fill(true);
        }
    }
    let mut out = Vec::new();
    let mut i = 0;
    while i < lines.len() {
        if !shown[i] {
            i += 1;
            continue;
        }
        let end = shown[i..].iter().position(|s| !s).map_or(lines.len(), |n| i + n);
        let hunk = &lines[i..end];
        let side = |of: fn(&DiffLine) -> Option<u32>| {
            let mut numbers = hunk.iter().filter_map(of);
            let first = numbers.next();
            // With none of its lines in the hunk, a side is where they'd go.
            let before = || lines[..i].iter().rev().find_map(of).map_or(1, |n| n + 1);
            (
                first.unwrap_or_else(before),
                usize::from(first.is_some()) + numbers.count(),
            )
        };
        let ((old, removed), (new, added)) = (side(|l| l.old), side(|l| l.new));
        out.push(DiffLine {
            kind: LineKind::Hunk,
            old: None,
            new: None,
            text: format!("@@ -{old},{removed} +{new},{added} @@"),
        });
        out.extend(hunk.iter().cloned());
        i = end;
    }
    out
}

/// The lines a thread is on and the three above them, from the file's
/// diff, as GitHub heads a thread in the conversation.
fn snippet(state: &State, detail: &Detail, comment: &Comment) -> Vec<DiffLine> {
    // A file outside the change shows no diff, so no lines.
    let Some(diff) = files::diff(state, detail.change(&comment.path)) else {
        return Vec::new();
    };
    let lines = &diff.lines;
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
        Token::Keyword | Token::Marker => color(KEYWORD),
        Token::String | Token::Code | Token::Link => color(STRING),
        Token::Comment => color(COMMENT),
        Token::Number | Token::Key => color(NUMBER),
        Token::Type => color(TYPE),
        Token::Function => color(FUNCTION),
        Token::Heading => HighlightStyle {
            font_weight: Some(FontWeight::BOLD),
            ..color(NUMBER)
        },
        Token::Emphasis => HighlightStyle {
            font_weight: Some(FontWeight::SEMIBOLD),
            ..HighlightStyle::default()
        },
    }
}

fn diff_line(line: &DiffLine, language: &str) -> impl IntoElement {
    let (row, number, marker) = match line.kind {
        LineKind::Added => (tint(SUCCESS_BORDER, 0.15), tint(SUCCESS, 0.3), "+"),
        LineKind::Removed => (tint(DANGER, 0.1), tint(DANGER, 0.3), "-"),
        LineKind::Hunk => (tint(HUNK, 0.1), tint(HUNK, 0.15), ""),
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
    // Lines with the same text are told apart by their numbers.
    let n = (line.old.unwrap_or(0) as usize) << 20 | line.new.unwrap_or(0) as usize;
    let code: AnyElement = if line.kind == LineKind::Hunk {
        div()
            .text_color(ink(FG_MUTED))
            .child(crate::ui::select::styled("hunk", n, line.text.clone(), []))
            .into_any_element()
    } else {
        let highlights: Vec<_> = kb_app::syntax::highlight(language, &line.text)
            .into_iter()
            .map(|(range, token)| (range, github_paint(token)))
            .collect();
        crate::ui::select::styled(
            "code",
            n,
            if line.text.is_empty() {
                crate::ui::select::BLANK.to_string()
            } else {
                line.text.clone()
            },
            if line.text.is_empty() { Vec::new() } else { highlights },
        )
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

#[cfg(test)]
mod tests {
    use super::{LineKind, unified, unified_with};

    #[test]
    fn a_diff_shows_the_lines_asked_for_with_its_changes() {
        let text = |changed: bool| -> String {
            (1..=60)
                .map(|n| match n {
                    40 if changed => "forty\nand more\n".to_string(),
                    _ => format!("line {n}\n"),
                })
                .collect()
        };
        let (base, head) = (text(false), text(true));
        let hunks = |also: &[(u32, u32)]| -> Vec<String> {
            unified_with(&base, &head, also)
                .into_iter()
                .filter(|l| l.kind == LineKind::Hunk)
                .map(|l| l.text)
                .collect()
        };
        assert_eq!(hunks(&[]), ["@@ -37,7 +37,8 @@"]);
        // Lines away from the change are a hunk of their own, those by it
        // join its hunk, and past the end there are none.
        assert_eq!(hunks(&[(5, 9)]), ["@@ -5,5 +5,5 @@", "@@ -37,7 +37,8 @@"]);
        assert_eq!(
            hunks(&[(30, 38), (58, 99)]),
            ["@@ -30,14 +30,15 @@", "@@ -57,4 +58,4 @@"]
        );
        // Asking for what already shows changes nothing.
        assert_eq!(unified_with(&base, &head, &[(38, 39)]), unified(&base, &head));
    }
}
