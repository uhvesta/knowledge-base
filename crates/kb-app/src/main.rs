//! `knowledge-base`: the desktop app. Opens one window over a vault: the
//! folder named on the command line, else `KB_VAULT`, else the current one.
//! A second argument names a note to open first.

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::*;
use kb_app::assets::Assets;
use kb_app::local::LocalBackend;
use kb_app::ui::{self, Workspace};
use kb_core::Actor;

actions!(kb_app, [Quit]);

fn vault() -> PathBuf {
    let chosen = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("KB_VAULT").map(PathBuf::from))
        .unwrap_or_else(|| std::env::current_dir().unwrap_or_else(|_| PathBuf::from(".")));
    std::fs::canonicalize(&chosen).unwrap_or(chosen)
}

/// The person, by their login name. The app is the one place that acts as
/// them; the CLI has its own identity.
fn person() -> Actor {
    let name = ["USER", "USERNAME"]
        .iter()
        .find_map(|key| std::env::var(key).ok())
        .map(|name| name.trim().to_string())
        .filter(|name| !name.is_empty())
        .unwrap_or_else(|| "me".into());
    Actor::Human(name)
}

fn main() {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .thread_name("kb-app")
        .build()
        .expect("couldn't start the app's background threads");
    let handle = runtime.handle().clone();
    let root = vault();
    let open = std::env::args().nth(2);
    let backend = Arc::new(LocalBackend::new(root.clone(), person()));

    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        ui::bind_keys(cx);
        let quit = if cfg!(target_os = "macos") { "cmd-q" } else { "ctrl-q" };
        cx.bind_keys([KeyBinding::new(quit, Quit, None)]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.set_menus([Menu::new("Knowledge Base").items([MenuItem::action("Quit Knowledge Base", Quit)])]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        let watch = match kb_app::watch::watch(&root, &handle) {
            Ok(watch) => Some(watch),
            Err(error) => {
                eprintln!("knowledge-base: {error}");
                None
            }
        };
        let options = WindowOptions {
            window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
                None,
                size(px(1280.), px(800.)),
                cx,
            ))),
            window_min_size: Some(size(px(760.), px(480.))),
            // On macOS the window draws its own title bar around the
            // traffic lights; elsewhere the system's frame stays.
            titlebar: Some(TitlebarOptions {
                title: Some("Knowledge Base".into()),
                appears_transparent: cfg!(target_os = "macos"),
                traffic_light_position: Some(point(px(20.), px(19.))),
            }),
            app_owns_titlebar_drag: cfg!(target_os = "macos"),
            app_id: Some("dev.knowledge-base.app".into()),
            ..Default::default()
        };
        gpui_kit::open_window(options, cx, move |window, cx| {
            cx.new(|cx| {
                let mut workspace = Workspace::new(backend, kb_app::spawn_on(&handle), window, cx);
                if let Some((watch, changes)) = watch {
                    workspace.listen(Box::new(watch), changes, cx);
                }
                if let Some(title) = open {
                    workspace.send(kb_app::model::Action::Open(title), cx);
                }
                workspace
            })
        })
        .detach_and_log_err(cx);
    });
    drop(runtime);
}
