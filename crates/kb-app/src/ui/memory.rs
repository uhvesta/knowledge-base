//! The Memory sheet: what's kept for one vault, which vault each folder's
//! agents save to, and which agents know of kb.

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::layers::{Layer, Reach, SavesTo, Setup, SetupChange, VaultMemory};

use super::Workspace;
use crate::assets::icon;
use crate::format::{now, since};
use crate::model::{Action, MemoryMenu, MemorySheet};
use crate::theme::*;

const WIDTH: f32 = 716.;
const PADDING: f32 = 24.;
const ON: u32 = 0x34A853;
const SELECT: f32 = 26.;

pub(super) fn view(sheet: &MemorySheet, cx: &mut Context<Workspace>) -> AnyElement {
    let body = match (&sheet.setup, sheet.shown()) {
        (Some(setup), Some(vault)) => content(sheet, setup, vault, cx),
        (Some(_), None) => vec![note_line("There's no vault here to set memory up for.").into_any_element()],
        (None, _) => vec![note_line("Reading how memory is set up…").into_any_element()],
    };
    let asking = sheet.confirm.as_ref().and_then(|v| sheet.setup.as_ref()?.vault(v));
    div()
        .id("memory-veil")
        .test_support()
        .absolute()
        .inset_0()
        .bg(rgba(0x14161E46))
        .occlude()
        .flex()
        .justify_center()
        .items_start()
        .pt(px(40.))
        .pb(px(24.))
        .on_mouse_down(
            MouseButton::Left,
            cx.listener(|this, _: &MouseDownEvent, _, cx| this.send(Action::CloseMemory, cx)),
        )
        .child(match asking {
            Some(vault) => turn_on(vault, cx).into_any_element(),
            None => card("memory", "Memory", WIDTH)
                .max_h_full()
                .overflow_y_scroll()
                .child(
                    div()
                        .flex()
                        .items_center()
                        .justify_between()
                        .child(title("Memory", 18.))
                        .child(link("memory-done", "Done", cx, |this, _, cx| {
                            this.send(Action::CloseMemory, cx)
                        })),
                )
                .child(
                    div()
                        .mt(px(4.))
                        .text_color(color(MUTED))
                        .child("Set for one vault at a time. Everything starts off."),
                )
                .children(body)
                .into_any_element(),
        })
        .into_any_element()
}

/// A white card over the window, which keeps presses on it from closing it.
fn card(
    id: &'static str,
    label: &'static str,
    width: f32,
) -> impl IntoElement + ParentElement + Styled + StatefulInteractiveElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(Role::Dialog)
        .aria_label(label)
        .flex()
        .flex_col()
        .flex_none()
        .w(px(width))
        .p(px(PADDING))
        .rounded(px(12.))
        .bg(color(WHITE))
        .shadow(vec![BoxShadow {
            color: shadow(0.22),
            offset: point(px(0.), px(16.)),
            blur_radius: px(48.),
            spread_radius: px(0.),
            inset: false,
        }])
        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
}

fn title(text: &'static str, size: f32) -> Div {
    div().text_size(px(size)).font_weight(FontWeight::BOLD).child(text)
}

fn heading(text: &'static str) -> Div {
    div().font_weight(FontWeight::SEMIBOLD).child(text)
}

fn note_line(text: &'static str) -> Div {
    div().mt(px(16.)).text_color(color(MUTED)).child(text)
}

fn link(
    id: &'static str,
    label: &'static str,
    cx: &mut Context<Workspace>,
    run: fn(&mut Workspace, &mut Window, &mut Context<Workspace>),
) -> impl IntoElement + use<> {
    div()
        .id(id)
        .test_support()
        .role(Role::Button)
        .aria_label(label)
        .font_weight(FontWeight::MEDIUM)
        .text_color(color(LINK))
        .cursor_pointer()
        .on_click(cx.listener(move |this, _: &ClickEvent, window, cx| run(this, window, cx)))
        .child(label)
}

fn button(
    id: String,
    label: String,
    main: bool,
    cx: &mut Context<Workspace>,
    action: Action,
) -> impl IntoElement + use<> {
    div()
        .id(SharedString::from(id))
        .test_support()
        .role(Role::Button)
        .aria_label(label.clone())
        .flex_none()
        .px(px(12.))
        .py(px(5.))
        .rounded(px(6.))
        .border_1()
        .border_color(color(if main { ACCENT } else { CONTROL }))
        .font_weight(if main { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
        .bg(color(if main { ACCENT } else { WHITE }))
        .text_color(color(if main { WHITE } else { TEXT }))
        .cursor_pointer()
        .when(!main, |d| d.hover(|s| s.bg(color(HOVER))))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(action.clone(), cx)))
        .child(label)
}

fn content(sheet: &MemorySheet, setup: &Setup, vault: &VaultMemory, cx: &mut Context<Workspace>) -> Vec<AnyElement> {
    let picked = |place: &str| Action::ShowMemoryOf(place.to_string());
    let vaults = setup
        .vaults
        .iter()
        .map(|v| Choice::of(v, v.place == vault.place, picked(&v.place)))
        .collect();
    let mut out = vec![
        div()
            .mt(px(16.))
            .flex()
            .items_center()
            .gap(px(12.))
            .child(div().font_weight(FontWeight::MEDIUM).child("Vault"))
            .child(select(
                "memory-vault".into(),
                "Vault",
                vault.name.clone(),
                140.,
                sheet.menu == Some(MemoryMenu::Vault),
                MemoryMenu::Vault,
                vaults,
                cx,
            ))
            .child(
                div()
                    .min_w_0()
                    .whitespace_nowrap()
                    .overflow_hidden()
                    .text_ellipsis()
                    .text_color(color(MUTED))
                    .child(match &vault.reach {
                        Reach::Here => "On this computer only. No remote.".to_string(),
                        Reach::Remote(to) => format!("Syncs to {to}."),
                        Reach::Server(url) => format!("On another computer, at {url}."),
                    }),
            )
            .into_any_element(),
        div()
            .mt(px(16.))
            .px(px(14.))
            .rounded(px(8.))
            .bg(color(BOARD))
            .children(Layer::ALL.into_iter().map(|layer| switch_row(vault, layer, cx)))
            .into_any_element(),
    ];
    out.push(
        div()
            .mt(px(18.))
            .flex()
            .items_center()
            .justify_between()
            .child(heading("Where agents save"))
            .child(link("memory-add-folder", "Add a folder…", cx, |this, _, cx| {
                this.add_memory_folder(cx)
            }))
            .into_any_element(),
    );
    out.push(
        div()
            .mt(px(2.))
            .mb(px(8.))
            .text_size(px(12.))
            .text_color(color(MUTED))
            .child("Picked by the folder an agent works in.")
            .into_any_element(),
    );
    let rows: Vec<AnyElement> = setup
        .folders
        .iter()
        .enumerate()
        .map(|(i, row)| folder_row(sheet, setup, i, row, cx))
        .collect();
    out.push(bordered().children(rows).into_any_element());
    if !setup.agents.is_empty() {
        out.push(div().mt(px(18.)).mb(px(8.)).child(heading("Agents")).into_any_element());
        let rows = setup.agents.iter().enumerate().map(|(i, agent)| {
            let id = agent.id.clone();
            row(i)
                .child(
                    div()
                        .w(px(132.))
                        .flex_none()
                        .font_weight(FontWeight::MEDIUM)
                        .child(agent.name.clone()),
                )
                .child(
                    div()
                        .w(px(116.))
                        .flex_none()
                        .flex()
                        .items_center()
                        .gap(px(6.))
                        .map(|d| {
                            let (tint, state) = match (agent.connected, agent.outdated) {
                                (true, true) => (PENDING, "Out of date"),
                                (true, _) => (SYNCED, "Connected"),
                                _ => (MUTED, "Not connected"),
                            };
                            d.text_color(color(tint))
                                .when(agent.connected, |d| {
                                    d.child(div().size(px(6.)).rounded_full().bg(color(tint)))
                                })
                                .child(state)
                        }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_color(color(SOFT))
                        .when(agent.connected, |d| {
                            d.child(if agent.records {
                                "Lessons and history"
                            } else {
                                "Lessons. Can read history, can't save it yet"
                            })
                        }),
                )
                .when(!agent.connected || agent.outdated, |d| {
                    let connecting = sheet.connecting.as_ref() == Some(&id);
                    d.child(button(
                        format!("memory-connect-{id}"),
                        match (connecting, agent.outdated) {
                            (true, _) => "Connecting…",
                            (_, true) => "Update",
                            _ => "Connect",
                        }
                        .into(),
                        false,
                        cx,
                        Action::ChangeMemory(SetupChange::Connect { agent: id }),
                    ))
                })
                .into_any_element()
        });
        let rows: Vec<AnyElement> = rows.collect();
        out.push(bordered().children(rows).into_any_element());
    }
    out.push(
        div()
            .mt(px(16.))
            .flex()
            .items_center()
            .gap(px(6.))
            .text_size(px(12.))
            .text_color(color(MUTED))
            .child("The same in a terminal:")
            .child(
                div()
                    .font_family(mono())
                    .text_size(px(11.))
                    .text_color(color(TEXT))
                    .child("kb memory"),
            )
            .into_any_element(),
    );
    out
}

fn bordered() -> Div {
    div()
        .flex()
        .flex_col()
        .rounded(px(8.))
        .border_1()
        .border_color(color(HAIRLINE))
}

/// A row of a bordered list.
fn row(index: usize) -> Div {
    div()
        .flex()
        .items_center()
        .h(px(39.))
        .px(px(14.))
        .when(index > 0, |d| d.border_t_1().border_color(color(HAIRLINE)))
}

fn switch_row(vault: &VaultMemory, layer: Layer, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    // Speaking up is about history, so it has nothing to say without it.
    let dead = layer == Layer::Speak && !vault.switches.history;
    let on = vault.switches.is_on(layer);
    let what = match layer {
        Layer::Lessons => {
            "Fixes, decisions and rules worth keeping. When a problem comes back, the agent asks you before it saves the fix."
        }
        Layer::History => {
            "A short record of each agent session: what was asked, what failed, and how it ended. Saves by itself."
        }
        Layer::Speak => {
            "Adds a line to your prompt when earlier work is related, as with “continue fixing infra flake issues”."
        }
    };
    let state = match layer {
        _ if dead => "Needs History".to_string(),
        _ if !on => "Off".into(),
        Layer::Lessons => match (vault.facts, vault.waiting) {
            (Some(n), 0) => format!("{n} saved"),
            (Some(n), waiting) => format!("{n} saved, {waiting} waiting for you"),
            (None, _) => "On".into(),
        },
        Layer::History => vault
            .switches
            .history_since
            .map_or("On".into(), |at| format!("On since {}", since(at, &now()))),
        Layer::Speak => "On".into(),
    };
    let change = Action::ChangeMemory(SetupChange::Turn {
        vault: vault.place.clone(),
        layer,
        on: !on,
    });
    div()
        .flex()
        .items_center()
        .gap(px(24.))
        .py(px(10.))
        .when(layer != Layer::Lessons, |d| {
            d.border_t_1().border_color(color(FIGURE_BORDER))
        })
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(heading(layer.name()).text_color(color(if dead { MUTED } else { TEXT })))
                .child(
                    div()
                        .mt(px(3.))
                        .max_w(px(430.))
                        .text_size(px(12.))
                        .line_height(relative(1.4))
                        .text_color(color(if dead { MUTED } else { SOFT }))
                        .child(what),
                ),
        )
        .child(
            div()
                .flex_none()
                .flex()
                .flex_col()
                .items_end()
                .gap(px(5.))
                .child(
                    div()
                        .id(SharedString::from(format!("memory-{}", layer.id())))
                        .test_support()
                        .role(Role::Switch)
                        .aria_label(layer.name())
                        .aria_toggled(if on { Toggled::True } else { Toggled::False })
                        .w(px(35.))
                        .h(px(20.))
                        .p(px(2.))
                        .rounded_full()
                        .flex()
                        .when(on, |d| d.justify_end())
                        .bg(color(match (dead, on) {
                            (true, _) => SEGMENTED,
                            (_, true) => ON,
                            _ => CONTROL,
                        }))
                        .child(div().size(px(16.)).rounded_full().bg(color(WHITE)))
                        .when(!dead, |d| {
                            d.cursor_pointer()
                                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(change.clone(), cx)))
                        }),
                )
                .child(
                    div()
                        .id(SharedString::from(format!("memory-{}-state", layer.id())))
                        .test_support()
                        .aria_label(state.clone())
                        .text_size(px(11.))
                        .text_color(color(if on { SYNCED } else { MUTED }))
                        .child(state),
                ),
        )
}

fn folder_row(
    sheet: &MemorySheet,
    setup: &Setup,
    index: usize,
    saves: &SavesTo,
    cx: &mut Context<Workspace>,
) -> AnyElement {
    let to = |vault: Option<String>| {
        Action::ChangeMemory(SetupChange::SaveTo {
            folder: saves.folder.clone(),
            vault,
        })
    };
    let mut choices: Vec<Choice> = setup
        .vaults
        .iter()
        .map(|v| Choice::of(v, saves.vault.as_ref() == Some(&v.place), to(Some(v.place.clone()))))
        .collect();
    // An unset `any other folder` isn't the same as saving nothing.
    let nothing = saves.vault.is_none() && !saves.unset;
    choices.push(Choice {
        name: "Don't save".into(),
        detail: "agents in these folders leave no record".into(),
        state: String::new(),
        good: false,
        picked: nothing,
        action: to(None),
    });
    if let Some(folder) = &saves.folder {
        choices.push(Choice {
            name: "Remove this folder".into(),
            detail: "its agents save where any other folder's do".into(),
            state: String::new(),
            good: false,
            picked: false,
            action: Action::ChangeMemory(SetupChange::Forget { folder: folder.clone() }),
        });
    }
    let shown = match &saves.vault {
        Some(place) => setup.vault(place).map_or_else(|| place.clone(), |v| v.name.clone()),
        None if saves.unset => "No vault yet".into(),
        None => "Don't save".into(),
    };
    let menu = MemoryMenu::Folder(index);
    row(index)
        .child(
            div()
                .w(px(196.))
                .flex_none()
                .pr(px(12.))
                .whitespace_nowrap()
                .overflow_hidden()
                .text_ellipsis()
                .map(|d| match &saves.folder {
                    Some(_) => d.font_family(mono()).text_size(px(12.)).child(saves.shown.clone()),
                    None => d.child("Any other folder"),
                }),
        )
        .child(
            div()
                .w(px(54.))
                .flex_none()
                .child(svg().path(icon("arrow-right")).size(px(14.)).text_color(color(MUTED))),
        )
        .child(select(
            format!("memory-folder-{index}"),
            "Save to",
            shown,
            140.,
            sheet.menu == Some(menu),
            menu,
            choices,
            cx,
        ))
        .into_any_element()
}

/// A row of a menu.
struct Choice {
    name: String,
    detail: String,
    state: String,
    good: bool,
    picked: bool,
    action: Action,
}

impl Choice {
    fn of(vault: &VaultMemory, picked: bool, action: Action) -> Choice {
        let reach = match &vault.reach {
            Reach::Here => "no remote".to_string(),
            Reach::Remote(to) => format!("syncs to {to}"),
            Reach::Server(_) => "through its kb serve".into(),
        };
        let on = vault.switches.history;
        Choice {
            name: vault.name.clone(),
            detail: format!("{}, {reach}", vault.shown),
            state: format!("history {}", if on { "on" } else { "off" }),
            good: on,
            picked,
            action,
        }
    }
}

/// A field that opens a menu of vaults under it.
#[expect(clippy::too_many_arguments, reason = "each is drawn once")]
fn select(
    id: String,
    label: &'static str,
    value: String,
    width: f32,
    open: bool,
    menu: MemoryMenu,
    choices: Vec<Choice>,
    cx: &mut Context<Workspace>,
) -> impl IntoElement + use<> {
    let id = SharedString::from(id);
    let to = if open { None } else { Some(menu) };
    let rows = if open {
        choices
            .into_iter()
            .enumerate()
            .map(|(i, choice)| choice_row(&id, i, choice, cx).into_any_element())
            .collect()
    } else {
        Vec::new()
    };
    div()
        .relative()
        .flex_none()
        .child(
            div()
                .id(id)
                .test_support()
                .role(Role::Button)
                .aria_label(format!("{label}: {value}"))
                .aria_expanded(open)
                .flex()
                .items_center()
                .justify_between()
                .gap(px(8.))
                .w(px(width))
                .h(px(SELECT))
                .px(px(10.))
                .rounded(px(6.))
                .border_1()
                .border_color(color(if open { ACCENT } else { CONTROL }))
                .bg(color(WHITE))
                .font_weight(FontWeight::MEDIUM)
                .cursor_pointer()
                .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(Action::OpenMemoryMenu(to), cx)))
                .child(
                    div()
                        .min_w_0()
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(value),
                )
                .child(
                    svg()
                        .path(icon("chevron-down"))
                        .size(px(10.))
                        .flex_none()
                        .text_color(color(SOFT)),
                ),
        )
        .when(open, |d| {
            d.child(
                div().absolute().top(px(SELECT + 4.)).left_0().child(
                    deferred(
                        anchored().snap_to_window_with_margin(px(12.)).child(
                            div()
                                .id("memory-menu")
                                .test_support()
                                .role(Role::Menu)
                                .aria_label(label)
                                .occlude()
                                .w(px(400.))
                                .p(px(4.))
                                .flex()
                                .flex_col()
                                .rounded(px(8.))
                                .bg(color(WHITE))
                                .border_1()
                                .border_color(color(CONTROL))
                                .shadow(vec![BoxShadow {
                                    color: shadow(0.16),
                                    offset: point(px(0.), px(10.)),
                                    blur_radius: px(28.),
                                    spread_radius: px(0.),
                                    inset: false,
                                }])
                                .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                                .children(rows),
                        ),
                    )
                    .with_priority(1),
                ),
            )
        })
}

fn choice_row(menu: &str, index: usize, choice: Choice, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let action = choice.action;
    div()
        .id(SharedString::from(format!("{menu}-{index}")))
        .test_support()
        .role(Role::MenuItem)
        .aria_label(choice.name.clone())
        .flex()
        .items_center()
        .gap(px(10.))
        .px(px(10.))
        .py(px(6.))
        .rounded(px(5.))
        .cursor_pointer()
        .when(choice.picked, |d| d.bg(color(NODE_FIRST)))
        .hover(|s| s.bg(color(HOVER)))
        .on_click(cx.listener(move |this, _: &ClickEvent, _, cx| this.send(action.clone(), cx)))
        .child(div().w(px(12.)).flex_none().when(choice.picked, |d| {
            d.child(svg().path(icon("check")).size(px(12.)).text_color(color(ACCENT)))
        }))
        .child(
            div()
                .flex_1()
                .min_w_0()
                .child(div().font_weight(FontWeight::MEDIUM).child(choice.name))
                .child(
                    div()
                        .text_size(px(11.))
                        .text_color(color(MUTED))
                        .whitespace_nowrap()
                        .overflow_hidden()
                        .text_ellipsis()
                        .child(choice.detail),
                ),
        )
        .child(
            div()
                .flex_none()
                .text_size(px(11.))
                .text_color(color(if choice.good { SYNCED } else { MUTED }))
                .child(choice.state),
        )
}

/// What turning history on does and where its records go, before it's on.
fn turn_on(vault: &VaultMemory, cx: &mut Context<Workspace>) -> impl IntoElement + use<> {
    let (kind, lines) = match &vault.reach {
        Reach::Here => (
            "a vault with no remote",
            vec!["Records stay in this vault, on this computer.".to_string()],
        ),
        Reach::Remote(to) => (
            "a vault that syncs to a remote",
            vec![
                format!("Records go wherever this vault is pushed: {to}"),
                "Anyone who can read that repository can read them.".into(),
            ],
        ),
        Reach::Server(url) => (
            "a vault on another computer",
            vec![
                format!("Records go to that computer: {url}"),
                "Anyone who can use that vault can read them. History has to be on there too: kb memory on history."
                    .into(),
            ],
        ),
    };
    let here = vault.reach == Reach::Here;
    let facts = [
        "Saves one small file per agent session, and keeps it up to date until the session ends.",
        "Holds your prompts in short, the errors, the commits and how it ended. Passwords and tokens it recognizes are taken out first.",
        if here {
            "Kept apart from your notes: not in the tree, the graph or search."
        } else {
            "You can delete a record later, but git keeps the old copy."
        },
    ];
    let label = if here {
        "Turn on".to_string()
    } else {
        format!("Turn on for {}", vault.name)
    };
    card("memory-turn-on", "Turn on History", 560.)
        .mt(px(60.))
        .child(title("Turn on History", 15.5))
        .child(
            div()
                .mt(px(4.))
                .text_color(color(MUTED))
                .child(format!("{}, {kind}", vault.name)),
        )
        .child(
            div()
                .id("memory-where")
                .test_support()
                .aria_label(lines.join(" "))
                .mt(px(14.))
                .px(px(12.))
                .py(px(10.))
                .rounded(px(7.))
                .flex()
                .flex_col()
                .gap(px(4.))
                .font_weight(FontWeight::MEDIUM)
                .bg(color(if here { 0xEAF5EE } else { 0xFDF0E1 }))
                .text_color(color(if here { SYNCED } else { PENDING }))
                .children(lines),
        )
        .child(
            div()
                .mt(px(14.))
                .flex()
                .flex_col()
                .gap(px(8.))
                .text_color(color(SOFT))
                .line_height(relative(1.4))
                .children(facts.map(|fact| {
                    div()
                        .flex()
                        .gap(px(10.))
                        .child(
                            div()
                                .mt(px(7.))
                                .size(px(4.))
                                .flex_none()
                                .rounded_full()
                                .bg(color(MUTED)),
                        )
                        .child(div().flex_1().min_w_0().child(fact))
                })),
        )
        .child(
            div()
                .mt(px(20.))
                .flex()
                .justify_end()
                .gap(px(10.))
                .child(button(
                    "memory-cancel".into(),
                    "Cancel".into(),
                    false,
                    cx,
                    Action::AnswerMemory(false),
                ))
                .child(button(
                    "memory-confirm".into(),
                    label,
                    true,
                    cx,
                    Action::AnswerMemory(true),
                )),
        )
}
