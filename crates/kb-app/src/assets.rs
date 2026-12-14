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
    "comment",
    "graph",
    "history",
    "inspector",
    "note",
    "plus",
    "search",
    "sidebar",
    "terminal",
];

pub struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> Result<Option<Cow<'static, [u8]>>> {
        match ICONS.iter().find(|(name, _)| *name == path) {
            Some((_, bytes)) => Ok(Some(Cow::Borrowed(bytes))),
            None => gpui_kit::assets::Assets.load(path),
        }
    }

    fn list(&self, path: &str) -> Result<Vec<SharedString>> {
        let mut found: Vec<SharedString> = ICONS
            .iter()
            .filter(|(name, _)| name.starts_with(path))
            .map(|(name, _)| (*name).into())
            .collect();
        found.extend(gpui_kit::assets::Assets.list(path)?);
        Ok(found)
    }
}

/// The path of one of the app's icons.
pub fn icon(name: &'static str) -> SharedString {
    debug_assert!(
        ICONS
            .iter()
            .any(|(path, _)| path.strip_prefix("kb/").and_then(|p| p.strip_suffix(".svg")) == Some(name))
    );
    SharedString::from(format!("kb/{name}.svg"))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn every_icon_loads() {
        for (path, _) in ICONS {
            assert!(Assets.load(path).unwrap().is_some(), "{path}");
        }
    }
}
