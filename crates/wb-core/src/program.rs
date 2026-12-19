//! Finding the programs a harness or a part starts, such as `copilot` and
//! `rb`. An app opened from the Finder gets a short `PATH` without
//! Homebrew's or npm's folders, so those are looked in too.

use std::ffi::OsString;
use std::path::PathBuf;

/// The folders looked in after `PATH`.
pub fn usual_folders() -> Vec<PathBuf> {
    let mut folders: Vec<PathBuf> = ["/opt/homebrew/bin", "/usr/local/bin", "/home/linuxbrew/.linuxbrew/bin"]
        .iter()
        .map(PathBuf::from)
        .collect();
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let home = PathBuf::from(home);
        for sub in [".local/bin", ".npm-global/bin", ".volta/bin", ".bun/bin", "bin"] {
            folders.push(home.join(sub));
        }
    }
    if let Some(appdata) = std::env::var_os("APPDATA") {
        folders.push(PathBuf::from(appdata).join("npm"));
    }
    folders
}

/// `PATH` with the usual folders after it, for a program started from an
/// app, so a script it runs finds `node` and the like too.
pub fn path() -> OsString {
    let mut folders: Vec<PathBuf> = std::env::var_os("PATH")
        .map(|p| std::env::split_paths(&p).collect())
        .unwrap_or_default();
    for folder in usual_folders() {
        if !folders.contains(&folder) {
            folders.push(folder);
        }
    }
    std::env::join_paths(folders).unwrap_or_default()
}

/// The program called `name` on `PATH` or in the usual folders.
pub fn find(name: &str) -> Option<PathBuf> {
    let names: Vec<String> = if cfg!(windows) {
        vec![format!("{name}.exe"), format!("{name}.cmd"), name.to_string()]
    } else {
        vec![name.to_string()]
    };
    std::env::split_paths(&path())
        .flat_map(|dir| names.iter().map(move |n| dir.join(n)))
        .find(|candidate| candidate.is_file())
}
