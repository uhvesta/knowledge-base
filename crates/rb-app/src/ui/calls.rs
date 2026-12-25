//! The Calls panel, drawn for both views: a tab beside Files in Files
//! changed's left column, and the CALLS section of the editor's pull
//! request side bar. The rows are the same (`crate::calls`); the colours,
//! the marks and the headers are each view's own.

use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;

use super::{Workbench, icons, pull};
use crate::api::Status;
use crate::calls::{Edit, Row, Scope, Tests, What};
use crate::model::{Action, State};
use crate::theme;

/// A view's colours and measures.
#[derive(Clone, Copy)]
struct Look {
    /// Files changed, as GitHub; otherwise the editor, as VS Code.
    github: bool,
    text: u32,
    muted: u32,
    accent: u32,
    link: u32,
    border: u32,
    guide: u32,
    /// Behind what's chosen, and under the pointer.
    chosen: u32,
    hover: u32,
    added: u32,
    changed: u32,
    removed: u32,
    row: f32,
    /// The size of the header's words.
    small: f32,
}

const GITHUB: Look = Look {
    github: true,
    text: pull::primer::FG,
    muted: pull::primer::FG_MUTED,
    accent: pull::primer::ACCENT,
    link: pull::primer::ACCENT,
    border: pull::primer::BORDER,
    guide: pull::primer::BORDER_MUTED,
    chosen: pull::primer::CONTROL,
    hover: pull::primer::CONTROL_HOVER,
    added: pull::primer::SUCCESS,
    changed: pull::primer::ATTENTION,
    removed: pull::primer::DANGER,
    row: 24.,
    small: 12.,
};

const VSCODE: Look = Look {
    github: false,
    text: theme::TEXT,
    muted: theme::MUTED,
    accent: theme::FOCUS,
    link: theme::LINK,
    border: 0x3C3C3C,
    guide: 0x404040,
    chosen: 0x3A3D41,
    hover: theme::HOVER,
    added: theme::ADDED,
    changed: theme::MODIFIED,
    removed: theme::DELETED,
    row: 22.,
    small: 11.,
};

/// How far in each level is.
const INDENT: f32 = 13.;
/// Where the first level's chevron is.
const EDGE: f32 = 4.;

type Me = WeakEntity<Workbench>;

fn act(me: &Me, action: Action) -> impl Fn(&ClickEvent, &mut Window, &mut App) + 'static {
    let me = me.clone();
    move |_, _, cx| {
        cx.stop_propagation();
        let action = action.clone();
        me.update(cx, |this, cx| this.send(action, cx)).ok();
    }
}

fn glyph(look: Look, name: &str, ink: u32) -> Svg {
    if look.github {
        pull::octicon(name, ink)
    } else {
        icons::glyph(name, ink)
    }
}

/// A choice of a few words side by side, one of them on.
fn choice(
    look: Look,
    id: &'static str,
    label: &'static str,
    options: Vec<(&'static str, &'static str, bool, Action)>,
    me: &Me,
) -> impl IntoElement {
    div()
        .id(id)
        .test_support()
        .role(Role::RadioGroup)
        .aria_label(label)
        .flex_none()
        .h(px(24.))
        .flex()
        .rounded(px(6.))
        .border_1()
        .border_color(theme::color(look.border))
        .overflow_hidden()
        .font_weight(FontWeight::NORMAL)
        .children(options.into_iter().map(|(id, text, on, action)| {
            div()
                .id(id)
                .test_support()
                .role(Role::RadioButton)
                .aria_label(if on {
                    format!("{text}, chosen")
                } else {
                    text.to_string()
                })
                .h_full()
                .px(px(if look.github { 7. } else { 6. }))
                .flex()
                .items_center()
                .text_size(px(look.small))
                .text_color(theme::color(if on { look.text } else { look.muted }))
                .when(on, |d| {
                    d.bg(theme::color(look.chosen)).font_weight(FontWeight::SEMIBOLD)
                })
                .cursor_pointer()
                .hover(|s| s.bg(theme::color(look.hover)))
                .on_click(act(me, action))
                .child(text)
        }))
}

/// This file or All files.
fn scopes(look: Look, state: &State, me: &Me) -> impl IntoElement {
    let on = state.calls.scope;
    choice(
        look,
        "calls-scope",
        "Which files",
        vec![
            (
                "calls-this-file",
                "This file",
                on == Scope::File,
                Action::CallsScope(Scope::File),
            ),
            (
                "calls-all-files",
                "All files",
                on == Scope::Review,
                Action::CallsScope(Scope::Review),
            ),
        ],
        me,
    )
}

/// The row under the header: Changed only for one file, how many files
/// otherwise, and the tests filter.
fn filters(look: Look, state: &State, me: &Me) -> impl IntoElement {
    let on = state.calls.changed_only;
    let tests = state.calls.tests;
    let left: AnyElement = match state.calls.scope {
        Scope::File => div()
            .id("calls-changed-only")
            .test_support()
            .role(Role::CheckBox)
            .aria_label(if on { "Changed only, on" } else { "Changed only, off" })
            .flex_none()
            .h(px(24.))
            .pl(px(6.))
            .pr(px(8.))
            .flex()
            .items_center()
            .gap(px(6.))
            .rounded(px(6.))
            .border_1()
            .border_color(theme::color(if on { look.accent } else { look.border }))
            .when(on, |d| d.bg(theme::alpha(look.accent, 0.15)))
            .text_size(px(look.small))
            .text_color(theme::color(if on { look.text } else { look.muted }))
            .cursor_pointer()
            .hover(|s| s.bg(theme::color(look.hover)))
            .on_click(act(me, Action::CallsChangedOnly(!on)))
            .child(
                div()
                    .size(px(13.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(3.))
                    .border_1()
                    .border_color(theme::color(if on { look.accent } else { look.muted }))
                    .when(on, |d| {
                        d.bg(theme::color(look.accent))
                            .child(glyph(look, "check", theme::BRIGHT).size(px(11.)))
                    }),
            )
            .child("Changed only")
            .into_any_element(),
        Scope::Review => {
            let count = match state.calls_slot().and_then(|s| s.panel.as_ref()) {
                Some(Ok(panel)) => {
                    crate::model::plural(crate::calls::review_files(&panel.0, &state.calls).len(), "file")
                }
                _ => String::new(),
            };
            div()
                .id("calls-count")
                .test_support()
                .pl(px(4.))
                .text_size(px(12.))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(theme::color(look.text))
                .child(count)
                .into_any_element()
        }
    };
    let option = |id, text, value| (id, text, tests == value, Action::CallsTests(value));
    div()
        .flex_none()
        .flex()
        .items_center()
        .gap(px(6.))
        .child(left)
        .child(div().flex_1())
        .child(
            div()
                .text_size(px(look.small))
                .text_color(theme::color(look.muted))
                .child("Tests"),
        )
        .child(choice(
            look,
            "calls-tests",
            "Tests",
            vec![
                option("calls-tests-show", "Show", Tests::Show),
                option("calls-tests-hide", "Hide", Tests::Hide),
                option("calls-tests-only", "Only", Tests::Only),
            ],
            me,
        ))
}

/// A line in place of the rows, with a button when there's a way on.
fn note(look: Look, id: &'static str, text: String, button: Option<(&'static str, Action)>, me: &Me) -> AnyElement {
    div()
        .id(id)
        .test_support()
        .aria_label(text.clone())
        .px(px(8.))
        .py(px(8.))
        .flex()
        .flex_col()
        .gap(px(8.))
        .text_size(px(12.))
        .text_color(theme::color(look.muted))
        .child(div().whitespace_normal().child(text))
        .when_some(button, |d, (text, action)| {
            d.child(
                div().flex().child(
                    div()
                        .id("calls-turn-uh-on")
                        .test_support()
                        .role(Role::Button)
                        .aria_label(text)
                        .h(px(26.))
                        .px(px(10.))
                        .flex()
                        .items_center()
                        .rounded(px(if look.github { 6. } else { 3. }))
                        .bg(theme::color(if look.github {
                            pull::primer::SUCCESS_EMPHASIS
                        } else {
                            theme::ACCENT
                        }))
                        .text_color(theme::color(theme::BRIGHT))
                        .cursor_pointer()
                        .on_click(act(me, action))
                        .child(text),
                ),
            )
        })
        .into_any_element()
}

/// The rows, or what to say when there are none.
fn body(look: Look, workbench: &Workbench, state: &State, me: &Me) -> AnyElement {
    if !state.uh_on() {
        return note(
            look,
            "calls-uh-off",
            "The list of calls needs uh, which is off.".into(),
            Some(("Turn uh on", Action::SetUh(true))),
            me,
        );
    }
    if state.calls.scope == Scope::File && state.calls_file().is_none() {
        return note(look, "calls-note", "Open a file to see its calls.".into(), None, me);
    }
    let panel = match state.calls_slot().and_then(|s| s.panel.as_ref()) {
        None => return note(look, "calls-note", "Reading the calls…".into(), None, me),
        Some(Err(e)) => return note(look, "calls-note", e.clone(), None, me),
        Some(Ok(panel)) => panel.0.clone(),
    };
    let rows = Rc::new(state.calls_rows());
    if rows.is_empty() {
        let file = panel.files.first();
        let empty = file.is_none_or(|f| f.items.is_empty() && f.tests.is_empty());
        let text = match (state.calls.scope, state.calls.tests) {
            _ if empty && state.calls.scope == Scope::File => "There are no functions or types in this file.",
            _ if empty => "The review touches no functions.",
            (Scope::File, _) if state.calls.changed_only => "Nothing in this list was changed.",
            (_, Tests::Only) => "No tests here.",
            _ => "Only tests here.",
        };
        return note(look, "calls-note", text.into(), None, me);
    }
    let at = state.calls.at.clone();
    let count = rows.len();
    let me_too = me;
    let me = me.clone();
    let statuses: std::collections::HashMap<String, Status> = state
        .detail()
        .map(|d| d.files.iter().map(|f| (f.path.clone(), f.status)).collect())
        .unwrap_or_default();
    let missing = panel.missing.clone();
    let list = uniform_list("calls-rows", count, move |range, _, _| {
        range
            .map(|i| {
                let mut row = rows[i].clone();
                // A file is marked as its own tree marks it.
                if let What::File(path) = &row.what {
                    row.edit = statuses.get(path).map(|s| match s {
                        Status::Added => Edit::Added,
                        Status::Deleted => Edit::Removed,
                        _ => Edit::Changed,
                    });
                }
                let row = &row;
                let node = match row.what {
                    What::Node(n) => panel.nodes.get(n),
                    _ => None,
                };
                // The row you went to, and quieter, the same function
                // where else it shows.
                let here = at.as_ref().is_some_and(|a| a.key == row.key);
                let same = !here
                    && at
                        .as_ref()
                        .zip(node)
                        .is_some_and(|(a, n)| a.file == n.file && a.line == n.line && a.name == n.name);
                draw(look, i, row, here, same, &me)
            })
            .collect()
    })
    .track_scroll(&workbench.calls_scroll)
    .flex_1()
    .min_h_0();
    if missing.is_empty() {
        return list.into_any_element();
    }
    div()
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .child(list)
        .child(note(look, "calls-missing", missing, None, me_too))
        .into_any_element()
}

fn draw(look: Look, i: usize, row: &Row, here: bool, same: bool, me: &Me) -> AnyElement {
    let ink = theme::color;
    let toggles = row.opens.then(|| match &row.what {
        What::Folder(path) => Action::TogglePullFolder(path.clone()),
        _ => Action::CallsToggle(row.key.clone()),
    });
    let goes = matches!(row.what, What::Node(_));
    let mono = goes || matches!(row.what, What::Tests);
    let name = match row.what {
        // The editor colours names by what happened to them, as its tree.
        What::Node(_) | What::File(_) if !look.github && row.edit.is_some() => edit_ink(look, row.edit),
        What::Folder(_) => look.muted,
        What::Unchanged => look.link,
        _ if row.way => look.muted,
        _ => look.text,
    };
    let said = match row.edit {
        Some(Edit::Added) => ", added",
        Some(Edit::Changed) => ", changed",
        Some(Edit::Removed) => ", removed",
        None if row.inside => ", something inside changed",
        None => "",
    };
    let inner = div()
        .id(("calls-row", i))
        .test_support()
        .role(Role::TreeItem)
        .aria_label(format!("{}{}{said}", row.word_spaced(), row.name))
        .aria_selected(here)
        .when(row.opens, |d| d.aria_expanded(row.open))
        .relative()
        .w_full()
        .h(px(look.row))
        .pl(px(EDGE + INDENT * row.depth as f32))
        .pr(px(8.))
        .flex()
        .items_center()
        .rounded(px(if look.github { 6. } else { 4. }))
        .when(here && look.github, |d| d.bg(ink(look.chosen)))
        .when(here && !look.github, |d| {
            d.bg(ink(theme::SELECTED)).border_1().border_color(ink(theme::FOCUS))
        })
        .when(same, |d| d.bg(theme::alpha(look.chosen, 0.5)))
        .when(!here, |d| d.hover(|s| s.bg(ink(look.hover))))
        .cursor_pointer()
        .map(|d| match (goes, &toggles) {
            (true, _) => {
                let me = me.clone();
                let key = row.key.clone();
                d.on_click(move |_, _, cx| {
                    cx.stop_propagation();
                    let key = key.clone();
                    me.update(cx, |this, cx| {
                        let from = this.files_at();
                        this.send(Action::CallsGo(key, from), cx)
                    })
                    .ok();
                })
            }
            (false, Some(toggle)) => d.on_click(act(me, toggle.clone())),
            (false, None) => d,
        })
        .when(here && look.github, |d| {
            d.child(
                div()
                    .absolute()
                    .left_0()
                    .top(px(4.))
                    .bottom(px(4.))
                    .w(px(3.))
                    .rounded(px(2.))
                    .bg(ink(look.accent)),
            )
        })
        .children((0..row.depth).map(|level| {
            div()
                .absolute()
                .top_0()
                .bottom_0()
                .left(px(EDGE + 8. + INDENT * level as f32))
                .w(px(1.))
                .bg(ink(look.guide))
        }))
        .child(match toggles {
            Some(toggle) => div()
                .id(("calls-open", i))
                .test_support()
                .role(Role::Button)
                .aria_label(if row.open { "Close" } else { "Open" })
                .flex_none()
                .w(px(18.))
                .h_full()
                .flex()
                .items_center()
                .on_click(act(me, toggle))
                .child(
                    glyph(
                        look,
                        if row.open { "chevron-down" } else { "chevron-right" },
                        look.muted,
                    )
                    .size(px(if look.github { 14. } else { 16. })),
                )
                .into_any_element(),
            None => div().flex_none().w(px(18.)).into_any_element(),
        })
        .when(
            !row.word.is_empty() && !(row.word.ends_with('.') && crowded(look, row)),
            |d| {
                let owner = row.word.ends_with('.');
                d.child(
                    div()
                        .flex_none()
                        .when(!owner, |d| d.mr(px(6.)))
                        .when(owner, |d| d.font_family(kb_app::theme::mono()))
                        .text_size(px(12.))
                        .text_color(ink(look.muted))
                        .child(row.word.clone()),
                )
            },
        )
        .child(
            div()
                .min_w_0()
                .overflow_hidden()
                .whitespace_nowrap()
                .text_ellipsis()
                .when(mono, |d| d.font_family(kb_app::theme::mono()))
                .text_size(px(if mono { 12. } else { 13. }))
                .when(row.edit == Some(Edit::Removed), |d| d.line_through())
                .text_color(ink(name))
                .child(match (&row.what, row.count) {
                    (What::Unchanged, Some(n)) => format!("{n} unchanged"),
                    _ => row.name.clone(),
                }),
        )
        .when_some(row.count.filter(|_| row.what != What::Unchanged), |d, n| {
            d.child(small(look, n.to_string()))
        })
        .when(row.again, |d| {
            d.child(
                glyph(look, if look.github { "sync" } else { "refresh" }, look.muted)
                    .ml(px(6.))
                    .size(px(12.)),
            )
        })
        .when(!row.away.is_empty(), |d| d.child(small(look, row.away.clone())))
        .child(div().flex_1())
        .children(mark(look, row));
    div()
        .w_full()
        .when(!look.github, |d| d.px(px(4.)))
        .child(inner)
        .into_any_element()
}

/// Whether a row's owner, name and file are too long together for the
/// column, so that the owner, which its row's label still says, gives way.
fn crowded(look: Look, row: &Row) -> bool {
    let letters = (row.word.chars().count() + row.name.chars().count()) as f32 * 7.3;
    let away = match row.away.chars().count() {
        0 => 0.,
        n => 7. + n as f32 * 6.,
    };
    let room = if look.github { 300. } else { 291. } - EDGE - 18. - 32. - INDENT * row.depth as f32;
    letters + away > room
}

fn small(look: Look, text: String) -> impl IntoElement {
    div()
        .flex_shrink(1.)
        .min_w(px(14.))
        .overflow_hidden()
        .whitespace_nowrap()
        .text_ellipsis()
        .ml(px(7.))
        .text_size(px(11.))
        .text_color(theme::color(look.muted))
        .child(text)
}

fn edit_ink(look: Look, edit: Option<Edit>) -> u32 {
    match edit {
        Some(Edit::Added) => look.added,
        Some(Edit::Changed) => look.changed,
        Some(Edit::Removed) => look.removed,
        None => look.text,
    }
}

/// What the review did to a row, as the view's file tree marks it, or a
/// dot for a change inside a closed one.
fn mark(look: Look, row: &Row) -> Option<AnyElement> {
    let ink = edit_ink(look, row.edit);
    let spaced = || div().flex_none().ml(px(6.)).flex().items_center();
    let Some(edit) = row.edit else {
        return row.inside.then(|| {
            spaced()
                .mr(px(if look.github { 5. } else { 2. }))
                .child(div().size(px(6.)).rounded_full().bg(theme::color(look.changed)))
                .into_any_element()
        });
    };
    Some(if look.github {
        let name = match edit {
            Edit::Added => "diff-added",
            Edit::Changed => "diff-modified",
            Edit::Removed => "diff-removed",
        };
        spaced().child(glyph(look, name, ink)).into_any_element()
    } else {
        let letter = match edit {
            Edit::Added => "A",
            Edit::Changed => "M",
            Edit::Removed => "D",
        };
        spaced()
            .text_size(px(12.))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(theme::color(ink))
            .child(letter)
            .into_any_element()
    })
}

/// Files or Calls, over Files changed's left column, with This file or All
/// files on the same row once Calls shows.
pub(super) fn tabs(state: &State, me: &Me) -> impl IntoElement {
    let look = GITHUB;
    let tab = |id: &'static str, text: &'static str, on: bool, action: Action| {
        div()
            .id(id)
            .test_support()
            .role(Role::Tab)
            .aria_label(text)
            .aria_selected(on)
            .relative()
            .h_full()
            .px(px(8.))
            .flex()
            .items_center()
            .text_color(theme::color(if on { look.text } else { look.muted }))
            .when(on, |d| d.font_weight(FontWeight::SEMIBOLD))
            .cursor_pointer()
            .on_click(act(me, action))
            .child(text)
            .when(on, |d| {
                d.child(
                    div()
                        .absolute()
                        .left_0()
                        .right_0()
                        .bottom(px(-1.))
                        .h(px(2.))
                        .rounded(px(1.))
                        .bg(theme::color(pull::primer::UNDERLINE)),
                )
            })
    };
    div()
        .id("files-tabs")
        .flex_none()
        .h(px(34.))
        .flex()
        .items_center()
        .gap(px(4.))
        .border_b_1()
        .border_color(theme::color(look.border))
        .text_size(px(14.))
        .child(tab("tab-files", "Files", !state.calls.shown, Action::ShowCalls(false)))
        .child(tab("tab-calls", "Calls", state.calls.shown, Action::ShowCalls(true)))
        .child(div().flex_1())
        .when(state.calls.shown, |d| d.child(scopes(look, state, me)))
}

/// The panel under those tabs.
pub(super) fn github(workbench: &Workbench, state: &State, me: &Me) -> impl IntoElement {
    let name = state
        .calls_file()
        .filter(|_| state.calls.scope == Scope::File)
        .map(|f| f.rsplit('/').next().unwrap_or(f).to_string());
    div()
        .id("calls")
        .test_support()
        .role(Role::Tree)
        .aria_label("Calls")
        .flex_1()
        .min_h_0()
        .flex()
        .flex_col()
        .gap(px(4.))
        .child(filters(GITHUB, state, me))
        .when_some(name, |d, name| {
            d.child(
                div()
                    .id("calls-file")
                    .test_support()
                    .flex_none()
                    .pl(px(4.))
                    .text_size(px(13.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .overflow_hidden()
                    .whitespace_nowrap()
                    .text_ellipsis()
                    .child(name),
            )
        })
        .child(body(GITHUB, workbench, state, me))
}

/// The CALLS section of the editor's side bar: its heading, which opens
/// and closes it, and the panel.
pub(super) fn section(workbench: &Workbench, state: &State, me: &Me) -> impl IntoElement {
    let look = VSCODE;
    let open = state.calls.shown;
    let name = state
        .calls_file()
        .filter(|_| open && state.calls.scope == Scope::File)
        .map(|f| f.rsplit('/').next().unwrap_or(f).to_string());
    div()
        .id("calls")
        .test_support()
        .when(open, |d| d.flex_1().min_h_0())
        .flex_none()
        .when(open, |d| d.flex_1().min_h_0())
        .flex()
        .flex_col()
        .child(
            div()
                .id("calls-heading")
                .test_support()
                .role(Role::Button)
                .aria_label("Calls")
                .aria_expanded(open)
                .flex_none()
                .h(px(if open { 30. } else { 24. }))
                .flex()
                .items_center()
                .gap(px(2.))
                .px(px(8.))
                .border_t_1()
                .border_color(theme::color(theme::BORDER))
                .text_size(px(11.))
                .font_weight(FontWeight::BOLD)
                .text_color(theme::color(theme::TEXT))
                .cursor_pointer()
                .on_click(act(me, Action::ShowCalls(!open)))
                .child(icons::glyph(if open { "chevron-down" } else { "chevron-right" }, theme::TEXT).size(px(14.)))
                .child(div().flex_none().child("CALLS"))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .pl(px(6.))
                        .overflow_hidden()
                        .whitespace_nowrap()
                        .text_ellipsis()
                        .font_weight(FontWeight::NORMAL)
                        .text_size(px(12.))
                        .text_color(theme::color(look.muted))
                        .child(name.unwrap_or_default()),
                )
                .when(open, |d| d.child(scopes(look, state, me))),
        )
        .when(open, |d| {
            d.child(div().px(px(8.)).pb(px(4.)).child(filters(look, state, me)))
                .child(body(look, workbench, state, me))
        })
}
