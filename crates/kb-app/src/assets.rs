//! The app's icons, with gpui-kit's for its components.

use std::borrow::Cow;

use gpui_kit::{AssetSource, Result, SharedString};

macro_rules! icons {
    ($($name:literal),* $(,)?) => {
        &[$((concat!("kb/", $name, ".svg"), include_bytes!(concat!("../icons/", $name, ".svg")))),*]
    };
}

const ICONS: &[(&str, &[u8])] = icons![
    "arrow-down",
    "arrow-right",
    "caret",
    "check",
    "chevron-down",
    "chevron-right",
    "clock",
    "close",
    "comment",
    "copy",
    "external",
    "graph",
    "history",
    "inspector",
    "more",
    "note",
    "plus",
    "search",
    "sidebar",
    "terminal",
    "upload",
];

/// VS Code's own icons, for rb's editor, which looks like VS Code.
const VSCODE_ICONS: &[(&str, &[u8])] = include!("vscode_icons.rs");

/// GitHub's Octicons, for rb web's pull request view, which looks like
/// GitHub's.
const OCTICONS: &[(&str, &[u8])] = include!("octicons.rs");

fn ours() -> impl Iterator<Item = &'static (&'static str, &'static [u8])> {
    ICONS.iter().chain(VSCODE_ICONS).chain(OCTICONS)
}

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ours().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => kit_load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut found: Vec<SharedString> = ours()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect();
        found.extend(kit_list(path)?);
        Ok(found)
    }
}

#[cfg(not(target_family = "wasm"))]
fn kit_load(path: &str) -> Result<Option<Cow<'static, [u8]>>> {
    gpui_kit::assets::Assets.load(path)
}

#[cfg(not(target_family = "wasm"))]
fn kit_list(path: &str) -> Result<Vec<SharedString>> {
    gpui_kit::assets::Assets.list(path)
}

/// gpui-kit's default icons, embedded for the browser by build.rs.
#[cfg(target_family = "wasm")]
const KIT_ICONS: &[(&str, &[u8])] = include!(concat!(env!("OUT_DIR"), "/kit_icons.rs"));

#[cfg(target_family = "wasm")]
fn kit_load(path: &str) -> Result<Option<Cow<'static, [u8]>>> {
    Ok(KIT_ICONS
        .iter()
        .find(|(name, _)| *name == path)
        .map(|(_, bytes)| Cow::Borrowed(*bytes)))
}

#[cfg(target_family = "wasm")]
fn kit_list(path: &str) -> Result<Vec<SharedString>> {
    Ok(KIT_ICONS
        .iter()
        .filter(|(name, _)| name.starts_with(path))
        .map(|(name, _)| (*name).into())
        .collect())
}

/// The path of one of the app's icons.
pub fn icon(name: &'static str) -> SharedString {
    debug_assert!(ours().any(|(path, _)| path.strip_prefix("kb/").and_then(|p| p.strip_suffix(".svg")) == Some(name)));
    SharedString::from(format!("kb/{name}.svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads() {
        for (path, _) in ours() {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
    }
}
