//! rb's settings, which `rb config` lists and changes. They're kept in
//! `~/.config/rb/config.toml` (or `$XDG_CONFIG_HOME/rb/config.toml`), under
//! the names the command takes, so either way of changing one works.

use std::path::{Path, PathBuf};

use serde_json::{Value, json};
use toml_edit::DocumentMut;

use crate::Error;

/// A setting: on or off, and on until someone turns it off.
#[derive(Debug)]
pub struct Setting {
    pub name: &'static str,
    /// What it's for, for the list and for the file.
    pub about: &'static str,
}

pub const UH_EXTRAS: Setting = Setting {
    name: "uh-extras",
    about: "What uh adds to rb web: the Calls panel, peek, go to definition and the uh button.",
};

pub const CALLS_PANEL: Setting = Setting {
    name: "calls-panel",
    about: "The Calls panel, for when you want the rest of uh's extras without it.",
};

pub const SETTINGS: &[&Setting] = &[&UH_EXTRAS, &CALLS_PANEL];

/// The settings as they are now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Config {
    pub uh_extras: bool,
    pub calls_panel: bool,
}

impl Default for Config {
    fn default() -> Config {
        Config {
            uh_extras: true,
            calls_panel: true,
        }
    }
}

impl Config {
    fn get(&self, setting: &Setting) -> bool {
        if setting.name == UH_EXTRAS.name {
            self.uh_extras
        } else {
            self.calls_panel
        }
    }

    /// Whether the Calls panel shows: it's one of uh's extras too.
    pub fn calls(&self) -> bool {
        self.uh_extras && self.calls_panel
    }
}

pub fn file() -> Result<PathBuf, Error> {
    agent_setup::mode_file("rb")
        .map(|f| f.with_file_name("config.toml"))
        .ok_or_else(|| Error::new("Set HOME so rb knows where to keep its settings."))
}

/// The settings in the file, or as they come when there's no file.
pub fn load() -> Result<Config, Error> {
    read(&file()?)
}

fn read(file: &Path) -> Result<Config, Error> {
    let doc = document(file)?;
    let on = |setting: &Setting| match doc.get(setting.name) {
        None => Ok(true),
        Some(value) => value
            .as_bool()
            .ok_or_else(|| Error::new(format!("{} in {} is true or false.", setting.name, file.display()))),
    };
    Ok(Config {
        uh_extras: on(&UH_EXTRAS)?,
        calls_panel: on(&CALLS_PANEL)?,
    })
}

fn document(file: &Path) -> Result<DocumentMut, Error> {
    let text = match std::fs::read_to_string(file) {
        Ok(text) => text,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => String::new(),
        Err(e) => return Err(Error::new(format!("Couldn't read {}: {e}", file.display()))),
    };
    text.parse::<DocumentMut>()
        .map_err(|e| Error::new(format!("{} isn't TOML rb can read:\n{e}", file.display())))
}

/// The setting called `name`, with `_` as good as `-`.
fn named(name: &str) -> Result<&'static Setting, Error> {
    let wanted = name.replace('_', "-").to_ascii_lowercase();
    SETTINGS.iter().copied().find(|s| s.name == wanted).ok_or_else(|| {
        let names: Vec<&str> = SETTINGS.iter().map(|s| s.name).collect();
        Error::new(format!("rb has no setting {name:?}. It has {}.", names.join(" and ")))
    })
}

/// Turns a setting on or off in the file, leaving the rest of the file as
/// it was, comments and all.
fn set(file: &Path, setting: &Setting, on: bool) -> Result<(), Error> {
    let mut doc = document(file)?;
    match doc.get_mut(setting.name).and_then(|item| item.as_value_mut()) {
        Some(value) => {
            let around = value.decor().clone();
            *value = on.into();
            *value.decor_mut() = around;
        }
        None => {
            // Before any table, where a plain key belongs, with what it does.
            doc.insert(setting.name, toml_edit::value(on));
            if let Some(mut key) = doc.key_mut(setting.name) {
                key.leaf_decor_mut().set_prefix(format!("# {}\n", setting.about));
            }
        }
    }
    let failed = |e: std::io::Error| Error::new(format!("Couldn't write {}: {e}", file.display()));
    if let Some(dir) = file.parent() {
        std::fs::create_dir_all(dir).map_err(failed)?;
    }
    std::fs::write(file, doc.to_string()).map_err(failed)
}

fn word(on: bool) -> &'static str {
    if on { "on" } else { "off" }
}

/// `rb config`: lists the settings, shows one, or changes it. Gives what
/// to print, and the same for --json.
pub fn run(name: Option<&str>, value: Option<bool>) -> Result<(String, Value), Error> {
    let file = file()?;
    let Some(name) = name else {
        let config = read(&file)?;
        let mut text = String::new();
        for s in SETTINGS {
            text.push_str(&format!("{:<12} {:<4} {}\n", s.name, word(config.get(s)), s.about));
        }
        text.push_str(&format!(
            "\n`rb config {} off` turns one off. They're kept in {}.",
            UH_EXTRAS.name,
            file.display()
        ));
        let mut all = json!({ "file": file });
        for s in SETTINGS {
            all[s.name] = json!(config.get(s));
        }
        return Ok((text, all));
    };
    let setting = named(name)?;
    let Some(on) = value else {
        let on = read(&file)?.get(setting);
        return Ok((word(on).to_string(), json!({ setting.name: on, "file": file })));
    };
    set(&file, setting, on)?;
    let config = read(&file)?;
    let mut text = format!(
        "{} is {}. Reload rb web to see it.\nKept in {}.",
        setting.name,
        word(on),
        file.display()
    );
    if setting.name == CALLS_PANEL.name && on && !config.uh_extras {
        text.push_str(&format!(
            "\nThe panel stays away while {} is off: `rb config {} on` brings both back.",
            UH_EXTRAS.name, UH_EXTRAS.name
        ));
    }
    Ok((text, json!({ setting.name: on, "file": file })))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn settings_are_on_until_turned_off_and_the_file_keeps_its_comments() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("rb/config.toml");
        assert_eq!(read(&file).unwrap(), Config::default());

        set(&file, &CALLS_PANEL, false).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert_eq!(text, format!("# {}\ncalls-panel = false\n", CALLS_PANEL.about));
        let config = read(&file).unwrap();
        assert!(config.uh_extras && !config.calls_panel && !config.calls());

        std::fs::write(&file, "# Mine.\nuh-extras = true # keep\n\n[later]\nx = 1\n").unwrap();
        set(&file, &UH_EXTRAS, false).unwrap();
        set(&file, &CALLS_PANEL, true).unwrap();
        let text = std::fs::read_to_string(&file).unwrap();
        assert!(text.starts_with("# Mine.\nuh-extras = false # keep\n"), "{text}");
        assert!(
            text.contains("calls-panel = true\n") && text.contains("[later]\nx = 1\n"),
            "{text}"
        );
        let config = read(&file).unwrap();
        assert!(!config.uh_extras && config.calls_panel && !config.calls());
    }

    #[test]
    fn a_file_that_isnt_right_is_said_and_left_alone() {
        let dir = tempfile::tempdir().unwrap();
        let file = dir.path().join("config.toml");
        std::fs::write(&file, "uh-extras = \"no\"\n").unwrap();
        assert!(read(&file).unwrap_err().to_string().contains("true or false"));
        std::fs::write(&file, "uh-extras = \n").unwrap();
        assert!(set(&file, &UH_EXTRAS, false).is_err());
        assert_eq!(std::fs::read_to_string(&file).unwrap(), "uh-extras = \n");
        assert!(named("calls_panel").is_ok());
        assert!(named("nothing").unwrap_err().to_string().contains("uh-extras"));
    }
}
