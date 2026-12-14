//! The first-launch window: choosing a folder opens it as a vault, making
//! it one if it isn't.

use std::cell::RefCell;
use std::path::PathBuf;
use std::rc::Rc;

use gpui_kit::test::TestWindowExt as _;
use gpui_kit::{AppContext as _, TestAppContext, WindowHandle, px, size};
use kb_app::ui::welcome::Welcome;
use kb_core::{Actor, Vault};

struct Harness {
    window: WindowHandle<gpui_kit::base::Root>,
    opened: Rc<RefCell<Option<PathBuf>>>,
}

fn open(cx: &mut TestAppContext) -> Harness {
    cx.update(gpui_kit::init);
    let opened = Rc::new(RefCell::new(None));
    let window = cx.open_window(size(px(560.), px(400.)), |window, cx| {
        let opened = opened.clone();
        let welcome = cx.new(|_| {
            Welcome::new(Actor::Human("jeff".into()), move |root, _, _| {
                *opened.borrow_mut() = Some(root);
            })
        });
        gpui_kit::base::Root::new(welcome, window, cx)
    });
    Harness { window, opened }
}

fn choose(cx: &mut TestAppContext, app: &Harness, folder: Option<PathBuf>) {
    cx.update_window(app.window.into(), |_, window, cx| {
        window.render_frame(cx);
        window.click("choose-vault", cx);
    })
    .unwrap();
    cx.run_until_parked();
    assert!(cx.did_prompt_for_paths(), "the folder picker opens");
    cx.simulate_path_prompt_response(move |options| {
        assert!(options.directories && !options.files && !options.multiple);
        folder.map(|f| vec![f])
    });
    cx.run_until_parked();
}

#[gpui_kit::test]
fn a_plain_folder_becomes_a_vault_and_opens(cx: &mut TestAppContext) {
    let app = open(cx);
    let dir = tempfile::tempdir().unwrap();
    choose(cx, &app, Some(dir.path().into()));
    let root = app.opened.borrow().clone().expect("the vault opens");
    assert!(Vault::open(&root, Actor::Human("jeff".into())).is_ok());
}

#[gpui_kit::test]
fn a_folder_inside_a_vault_opens_that_vault(cx: &mut TestAppContext) {
    let app = open(cx);
    let dir = tempfile::tempdir().unwrap();
    Vault::init(dir.path(), Actor::Human("jeff".into())).unwrap();
    let inside = dir.path().join("projects");
    std::fs::create_dir(&inside).unwrap();
    choose(cx, &app, Some(inside));
    let root = app.opened.borrow().clone().expect("the vault opens");
    assert_eq!(root.canonicalize().unwrap(), dir.path().canonicalize().unwrap());
}

#[gpui_kit::test]
fn cancelling_the_picker_opens_nothing(cx: &mut TestAppContext) {
    let app = open(cx);
    choose(cx, &app, None);
    assert!(app.opened.borrow().is_none());
    // The button works again.
    let dir = tempfile::tempdir().unwrap();
    choose(cx, &app, Some(dir.path().into()));
    assert!(app.opened.borrow().is_some());
}
