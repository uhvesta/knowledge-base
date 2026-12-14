//! `knowledge-base`: the desktop app. Opens a window over a vault: the
//! folder named on the command line, else `KB_VAULT`, else the vault it was
//! started in, else the one it had open last. With none of those it asks
//! for a folder. A second argument names a note to open first.

// A window, not a console, on Windows.
#![cfg_attr(all(windows, not(debug_assertions)), windows_subsystem = "windows")]

use std::path::PathBuf;
use std::sync::Arc;

use gpui_kit::*;
use kb_app::assets::Assets;
use kb_app::launch;
use kb_app::local::LocalBackend;
use kb_app::ui::welcome::Welcome;
use kb_app::ui::{self, Workspace};
use kb_core::Actor;
use tokio::runtime::Handle;

actions!(kb_app, [Quit, OpenVault]);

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
    let arg = std::env::args_os().nth(1).map(PathBuf::from);
    let env = std::env::var_os("KB_VAULT").map(PathBuf::from);
    let vault = launch::pick(arg, env, std::env::current_dir().ok());
    let open = std::env::args().nth(2);

    gpui_kit::application().with_assets(Assets).run(move |cx| {
        gpui_kit::init(cx);
        ui::bind_keys(cx);
        let (quit, open_vault_key) = if cfg!(target_os = "macos") {
            ("cmd-q", "cmd-o")
        } else {
            ("ctrl-q", "ctrl-o")
        };
        cx.bind_keys([
            KeyBinding::new(quit, Quit, None),
            KeyBinding::new(open_vault_key, OpenVault, None),
        ]);
        cx.on_action(|_: &Quit, cx| cx.quit());
        cx.on_action({
            let handle = handle.clone();
            move |_: &OpenVault, cx| choose_vault(handle.clone(), cx)
        });
        cx.set_menus([
            Menu::new("Knowledge Base").items([MenuItem::action("Quit Knowledge Base", Quit)]),
            Menu::new("File").items([MenuItem::action("Open Vault…", OpenVault)]),
        ]);
        cx.on_window_closed(|cx, _| {
            if cx.windows().is_empty() {
                cx.quit();
            }
        })
        .detach();

        match vault {
            Some(root) => open_vault(root, open, &handle, cx).detach_and_log_err(cx),
            None => open_welcome(handle.clone(), cx),
        }
    });
    drop(runtime);
}

/// Opens a window over the vault at `root`, and remembers it for next time.
fn open_vault(
    root: PathBuf,
    note: Option<String>,
    handle: &Handle,
    cx: &mut App,
) -> Task<Result<(AnyWindowHandle, Entity<ui::Shell>)>> {
    launch::remember(&root);
    let backend = Arc::new(LocalBackend::new(root.clone(), person()));
    let watch = match kb_app::watch::watch(&root, handle) {
        Ok(watch) => Some(watch),
        Err(error) => {
            eprintln!("knowledge-base: {error}");
            None
        }
    };
    let name = root
        .file_name()
        .map(|n| n.to_string_lossy().into_owned())
        .unwrap_or_else(|| "Knowledge Base".into());
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(1280.), px(800.)),
            cx,
        ))),
        window_min_size: Some(size(px(760.), px(480.))),
        // On macOS the window draws its own title bar around the traffic
        // lights; elsewhere the system's frame stays.
        titlebar: Some(TitlebarOptions {
            title: Some(name.into()),
            appears_transparent: cfg!(target_os = "macos"),
            traffic_light_position: Some(point(px(20.), px(19.))),
        }),
        app_owns_titlebar_drag: cfg!(target_os = "macos"),
        app_id: Some("dev.knowledge-base.app".into()),
        ..Default::default()
    };
    let spawn = kb_app::spawn_on(handle);
    gpui_kit::open_window(options, cx, move |window, cx| {
        let workspace = cx.new(|cx| {
            let mut workspace = Workspace::new(backend, spawn, window, cx);
            if let Some((watch, changes)) = watch {
                workspace.listen(Box::new(watch), changes, cx);
            }
            if let Some(title) = note {
                workspace.send(kb_app::model::Action::Open(title), cx);
            }
            workspace
        });
        cx.new(|cx| ui::Shell::new(workspace, cx))
    })
}

/// The first-launch window, which asks for a folder and then gives way to
/// the vault's window.
fn open_welcome(handle: Handle, cx: &mut App) {
    let options = WindowOptions {
        window_bounds: Some(WindowBounds::Windowed(Bounds::centered(
            None,
            size(px(560.), px(400.)),
            cx,
        ))),
        titlebar: Some(TitlebarOptions {
            title: Some("Knowledge Base".into()),
            ..Default::default()
        }),
        is_resizable: false,
        app_id: Some("dev.knowledge-base.app".into()),
        ..Default::default()
    };
    gpui_kit::open_window(options, cx, move |_, cx| {
        cx.new(|_| {
            Welcome::new(person(), move |root, window, cx| {
                let welcome = window.window_handle();
                let opening = open_vault(root, None, &handle, cx);
                cx.spawn(async move |cx| match opening.await {
                    Ok(_) => {
                        cx.update(|cx| welcome.update(cx, |_, window, _| window.remove_window()))
                            .ok();
                    }
                    Err(error) => eprintln!("knowledge-base: couldn't open the vault's window: {error}"),
                })
                .detach();
            })
        })
    })
    .detach_and_log_err(cx);
}

/// File › Open Vault: another window, over the folder picked.
fn choose_vault(handle: Handle, cx: &mut App) {
    let picked = cx.prompt_for_paths(PathPromptOptions {
        files: false,
        directories: true,
        multiple: false,
        prompt: Some("Open".into()),
    });
    cx.spawn(async move |cx| {
        let Ok(Ok(Some(mut paths))) = picked.await else { return };
        let Some(folder) = paths.pop() else { return };
        match launch::open_or_make(&folder, person()) {
            Ok(root) => {
                cx.update(|cx| open_vault(root, None, &handle, cx).detach_and_log_err(cx));
            }
            Err(error) => eprintln!("knowledge-base: {error}"),
        }
    })
    .detach();
}
