//! The window that picks a vault: at first launch, and from File › Open
//! Vault. It lists the vaults this computer knows, the CLI's too, and has
//! a button that picks any folder, which becomes a vault if it isn't one.

use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::*;
use kb_core::Actor;

use crate::assets::icon;
use crate::launch;
use crate::theme::*;

type OnOpen = Rc<dyn Fn(PathBuf, &mut Window, &mut App)>;

pub struct Welcome {
    actor: Actor,
    on_open: OnOpen,
    /// The vaults to offer, by name, the one used last first.
    vaults: Vec<(String, PathBuf)>,
    choosing: bool,
    error: Option<String>,
}

impl Welcome {
    /// `on_open` gets the vault's root once one is picked or made.
    pub fn new(actor: Actor, on_open: impl Fn(PathBuf, &mut Window, &mut App) + 'static) -> Welcome {
        Welcome {
            actor,
            on_open: Rc::new(on_open),
            vaults: Vec::new(),
            choosing: false,
            error: None,
        }
    }

    /// Offers these vaults, by name, before the folder picker.
    pub fn with_vaults(self, vaults: Vec<(String, PathBuf)>) -> Welcome {
        Welcome { vaults, ..self }
    }

    fn open_known(&mut self, root: PathBuf, window: &mut Window, cx: &mut Context<Self>) {
        let on_open = self.on_open.clone();
        on_open(root, window, cx);
    }

    fn choose(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.choosing {
            return;
        }
        self.choosing = true;
        self.error = None;
        cx.notify();
        let picked = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: false,
            prompt: Some("Open".into()),
        });
        let actor = self.actor.clone();
        cx.spawn_in(window, async move |this, cx| {
            let folder = match picked.await {
                Ok(Ok(Some(mut paths))) => paths.pop(),
                Ok(Err(error)) => {
                    let message = format!("the folder picker didn't open: {error}");
                    this.update(cx, |this, cx| this.done(Some(message), cx)).ok();
                    return;
                }
                _ => None,
            };
            let Some(folder) = folder else {
                this.update(cx, |this, cx| this.done(None, cx)).ok();
                return;
            };
            let opened = launch::open_or_make(&folder, actor);
            this.update_in(cx, |this, window, cx| match opened {
                Ok(root) => {
                    this.done(None, cx);
                    let on_open = this.on_open.clone();
                    on_open(root, window, cx);
                }
                Err(error) => this.done(Some(error), cx),
            })
            .ok();
        })
        .detach();
    }

    fn done(&mut self, error: Option<String>, cx: &mut Context<Self>) {
        self.choosing = false;
        self.error = error;
        cx.notify();
    }
}

impl Render for Welcome {
    fn render(&mut self, _window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        div()
            .id("welcome")
            .size_full()
            .flex()
            .flex_col()
            .items_center()
            .justify_center()
            .gap(px(14.))
            .px(px(48.))
            .bg(color(WHITE))
            .font_family(sans())
            .text_size(px(13.))
            .text_color(color(TEXT))
            .child(
                div()
                    .size(px(64.))
                    .flex()
                    .items_center()
                    .justify_center()
                    .rounded(px(15.))
                    .bg(color(ACCENT))
                    .child(svg().path(icon("note")).size(px(34.)).text_color(color(WHITE))),
            )
            .child(
                div()
                    .mt(px(6.))
                    .text_size(px(22.))
                    .font_weight(FontWeight::SEMIBOLD)
                    .child("Knowledge Base"),
            )
            .child(
                div()
                    .max_w(px(380.))
                    .text_center()
                    .line_height(px(19.))
                    .text_color(color(MUTED))
                    .child(if self.vaults.is_empty() {
                        "Choose the folder that holds your notes. If it isn't a vault yet, \
                         Knowledge Base makes it one, with its history kept in git."
                    } else {
                        "Open one of your vaults, or choose another folder. A folder that \
                         isn't a vault yet becomes one, with its history kept in git."
                    }),
            )
            .when(!self.vaults.is_empty(), |d| {
                let rows = self.vaults.iter().enumerate().map(|(i, (name, root))| {
                    let root = root.clone();
                    div()
                        .id(SharedString::from(format!("vault-{i}")))
                        .test_support()
                        .role(Role::Button)
                        .aria_label(format!("Open {name}"))
                        .px(px(12.))
                        .py(px(7.))
                        .flex()
                        .flex_col()
                        .rounded(px(7.))
                        .cursor_pointer()
                        .hover(|s| s.bg(color(HOVER)))
                        .on_click(cx.listener(move |this, _, window, cx| this.open_known(root.clone(), window, cx)))
                        .child(div().font_weight(FontWeight::MEDIUM).child(name.clone()))
                        .child(
                            div()
                                .text_size(px(12.))
                                .text_color(color(MUTED))
                                .truncate()
                                .child(root_label(&self.vaults[i].1)),
                        )
                });
                d.child(
                    div()
                        .id("known-vaults")
                        .w(px(400.))
                        .max_h(px(176.))
                        .overflow_y_scroll()
                        .p(px(4.))
                        .rounded(px(9.))
                        .border_1()
                        .border_color(color(HAIRLINE))
                        .children(rows),
                )
            })
            .child(
                div()
                    .id("choose-vault")
                    .test_support()
                    .role(Role::Button)
                    .aria_label("Choose a folder")
                    .mt(px(8.))
                    .px(px(16.))
                    .h(px(30.))
                    .flex()
                    .items_center()
                    .rounded(px(7.))
                    .bg(color(ACCENT))
                    .text_color(color(WHITE))
                    .font_weight(FontWeight::MEDIUM)
                    .cursor_pointer()
                    .when(self.choosing, |d| d.opacity(0.6))
                    .hover(|s| s.bg(color(SELECTION)))
                    .on_click(cx.listener(|this, _, window, cx| this.choose(window, cx)))
                    .child("Choose a folder…"),
            )
            .when_some(self.error.clone(), |d, error| {
                d.child(
                    div()
                        .id("welcome-error")
                        .test_support()
                        .role(Role::Alert)
                        .aria_label(error.clone())
                        .max_w(px(420.))
                        .text_center()
                        .text_color(color(DANGER))
                        .child(error),
                )
            })
    }
}

/// A folder as people write it: `~/notes` for one in the home folder.
fn root_label(root: &std::path::Path) -> String {
    let home = std::env::var_os("HOME").map(PathBuf::from);
    match home.as_deref().and_then(|h| root.strip_prefix(h).ok()) {
        Some(rest) => format!("~/{}", rest.display()),
        None => root.display().to_string(),
    }
}
