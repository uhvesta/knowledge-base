//! In the browser gpui-kit downloads its icons on demand, which needs a
//! server for them. Embed the same default set it embeds on the desktop.
//! On Windows, give the app its icon.

use std::{env, fmt::Write, fs, path::PathBuf};

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    if env::var("CARGO_CFG_TARGET_OS").as_deref() == Ok("windows") {
        println!("cargo:rerun-if-changed=bundle/app.rc");
        println!("cargo:rerun-if-changed=bundle/icon.ico");
        embed_resource::compile_for("bundle/app.rc", ["knowledge-base"], embed_resource::NONE)
            .manifest_optional()
            .unwrap();
    }
    let out = PathBuf::from(env::var_os("OUT_DIR").unwrap()).join("kit_icons.rs");
    let mut table = String::from("&[");
    if env::var("CARGO_CFG_TARGET_FAMILY").as_deref() == Ok("wasm") {
        let icons = PathBuf::from(env::var_os("DEP_GPUI_KIT_DEFAULT_ICONS_ICONS_DIR").expect("gpui-kit-assets' icons"));
        let list = icons.join("../../default-icons.txt");
        println!("cargo:rerun-if-changed={}", list.display());
        for path in fs::read_to_string(&list).unwrap().lines() {
            let path = path.trim();
            if path.is_empty() || path.starts_with('#') {
                continue;
            }
            let file = icons.join(path.trim_start_matches("icons/"));
            write!(
                table,
                "({path:?}, include_bytes!({:?}).as_slice()),",
                file.display().to_string()
            )
            .unwrap();
        }
    }
    table.push(']');
    fs::write(out, table).unwrap();
}
