//! Embeds the web app when `KB_WEB_DIST` names its built folder.

use std::fmt::Write;
use std::path::Path;

fn main() {
    println!("cargo::rerun-if-env-changed=KB_WEB_DIST");
    let mut out = String::from("static EMBEDDED: &[(&str, &[u8])] = &[\n");
    if let Some(dist) = std::env::var_os("KB_WEB_DIST") {
        let dist = Path::new(&dist);
        println!("cargo::rerun-if-changed={}", dist.display());
        let mut files = Vec::new();
        collect(dist, dist, &mut files);
        files.sort();
        if files.is_empty() {
            panic!(
                "KB_WEB_DIST is set to {}, but that folder has no files. Build the web app first.",
                dist.display()
            );
        }
        for (name, path) in files {
            writeln!(out, "    ({name:?}, include_bytes!({path:?})),").unwrap();
        }
    }
    out.push_str("];\n");
    let target = Path::new(&std::env::var("OUT_DIR").unwrap()).join("web_assets.rs");
    std::fs::write(target, out).unwrap();
}

fn collect(root: &Path, dir: &Path, files: &mut Vec<(String, String)>) {
    let entries = std::fs::read_dir(dir).unwrap_or_else(|e| panic!("can't read {}: {e}", dir.display()));
    for entry in entries {
        let path = entry.unwrap().path();
        if path.is_dir() {
            collect(root, &path, files);
        } else {
            let name = path.strip_prefix(root).unwrap().to_string_lossy().replace('\\', "/");
            files.push((name, path.canonicalize().unwrap().to_string_lossy().into_owned()));
        }
    }
}
