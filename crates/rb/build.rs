//! Embeds the new editor, rb-app built for the browser, when `RB_WEB_DIST`
//! names its built folder (scripts/build-web.sh writes it to
//! target/web-rb). Without it, `rb web --next` says this rb doesn't carry it.

use std::fmt::Write;
use std::path::Path;

fn main() {
    println!("cargo::rerun-if-env-changed=RB_WEB_DIST");
    let mut out = String::from(
        "// Written by build.rs: the new editor's files, gzipped.\n\
         pub static ASSETS: &[(&str, &str, &str, &[u8])] = &[\n",
    );
    if let Some(dist) = std::env::var_os("RB_WEB_DIST") {
        let dist = Path::new(&dist);
        println!("cargo::rerun-if-changed={}", dist.display());
        let mut names: Vec<String> = std::fs::read_dir(dist)
            .unwrap_or_else(|e| panic!("RB_WEB_DIST is {}, which can't be read: {e}", dist.display()))
            .map(|e| e.unwrap().file_name().to_string_lossy().into_owned())
            .filter(|n| n.ends_with(".gz"))
            .collect();
        names.sort();
        if !names.iter().any(|n| n == "index.html.gz") {
            panic!(
                "RB_WEB_DIST is {}, but it has no index.html.gz. Run scripts/build-web.sh first.",
                dist.display()
            );
        }
        for name in names {
            let file = dist.join(&name).canonicalize().unwrap();
            let bytes = std::fs::read(&file).unwrap();
            let served = format!("/{}", name.trim_end_matches(".gz"));
            let kind = match served.rsplit('.').next() {
                Some("html") => "text/html; charset=utf-8",
                Some("js") => "text/javascript; charset=utf-8",
                Some("wasm") => "application/wasm",
                _ => "application/octet-stream",
            };
            writeln!(
                out,
                "    ({served:?}, {kind:?}, \"{:016x}\", include_bytes!({:?})),",
                fnv(&bytes),
                file.to_string_lossy()
            )
            .unwrap();
        }
    }
    out.push_str("];\n");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("next_assets.rs");
    std::fs::write(target, out).unwrap();
}

/// A hash of the bytes, for the files' ETags.
fn fnv(bytes: &[u8]) -> u64 {
    bytes.iter().fold(0xcbf29ce484222325, |h, b| {
        (h ^ u64::from(*b)).wrapping_mul(0x100000001b3)
    })
}
