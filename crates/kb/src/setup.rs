//! `kb memory`, `kb memory on` and `off`, and `kb memory save-to`: how
//! memory is set up on this computer. The app's Memory sheet does the same.

use std::path::{Path, PathBuf};

use kb_core::Error;
use kb_core::global::{self, Global, Location};
use kb_core::layers::{Layer, Reach, VaultMemory};
use kb_core::memory;
use serde_json::json;

use crate::cli::{Cli, Command, HistoryArgs, MemoryCommand};
use crate::output;
use crate::run::{CliError, Target};

pub(crate) fn command(cli: &Cli) -> Result<(), CliError> {
    let here = std::env::current_dir().map_err(CliError::CurrentDir)?;
    let global = Global::open()?;
    let Command::Memory { command } = &cli.command else {
        return Ok(());
    };
    if let Some(MemoryCommand::SaveTo {
        vault,
        folder,
        any,
        forget,
    }) = command
    {
        let folder = if *any {
            None
        } else {
            Some(folder.as_ref().unwrap_or(&here))
        };
        let vault = if *forget { None } else { vault.as_deref() };
        return save_to(cli, &global, folder.map(PathBuf::as_path), vault);
    }
    let Some(location) = crate::memory::locate(cli, &global, &here)? else {
        if cli.json {
            output::json(&json!({ "vault": null }));
        } else {
            output::line(format_args!("Agents in {} save nothing.", short(&here)));
            output::line("`kb memory save-to <vault>` picks a vault for them.");
        }
        return Ok(());
    };
    let vault = named(&global, location)?;
    match command {
        Some(MemoryCommand::On { layer, yes }) => turn_on(cli, &global, &vault, layer.unwrap_or(Layer::Lessons), *yes),
        Some(MemoryCommand::Off { layer }) => turn_off(cli, &global, &vault, *layer),
        _ => status(cli, &global, &vault, &here),
    }
}

/// A vault with its name on this computer.
struct Named {
    location: Location,
    name: String,
}

fn named(global: &Global, location: Location) -> Result<Named, CliError> {
    // Adds it if it isn't known yet, as opening it does.
    let known = match &location {
        Location::Folder { root } if root.join(kb_core::KB_DIR).is_dir() => global.add(root, None)?,
        Location::Folder { root } => return Err(Error::NotAVault { path: root.clone() }.into()),
        Location::Http { url, .. } => global.add_http(url, None, None)?,
    };
    Ok(Named {
        location: known.location,
        name: known.name,
    })
}

/// `~/notes` rather than the whole of it.
fn short(path: &Path) -> String {
    let home = ["HOME", "USERPROFILE"]
        .iter()
        .find_map(std::env::var_os)
        .map(PathBuf::from);
    let inside = home.filter(|h| !h.as_os_str().is_empty());
    let inside = inside.and_then(|h| path.strip_prefix(&h).ok().map(Path::to_path_buf));
    match inside {
        Some(rest) if rest.as_os_str().is_empty() => "~".into(),
        Some(rest) => format!("~/{}", rest.display()),
        None => path.display().to_string(),
    }
}

fn reaches(reach: &Reach) -> String {
    match reach {
        Reach::Here => "no remote".into(),
        Reach::Remote(to) => format!("syncs to {to}"),
        Reach::Server(_) => "through its kb serve".into(),
    }
}

fn status(cli: &Cli, global: &Global, vault: &Named, here: &Path) -> Result<(), CliError> {
    let now = global.vault_memory(&vault.location, &vault.name)?;
    if cli.json {
        output::json(&json!({ "vault": now, "folders": global.save_folders()? }));
        return Ok(());
    }
    output::line(format_args!(
        "Vault: {} ({}, {})",
        now.name,
        short(Path::new(&now.place)),
        reaches(&now.reach)
    ));
    for layer in Layer::ALL {
        let on = now.switches.is_on(layer);
        let word = if on { "on" } else { "off" };
        let more = if on { held(&now, layer) } else { String::new() };
        let line = format!("  {:<10}{word:<5}{more}", layer.name().to_lowercase());
        output::line(line.trim_end());
    }
    let own = global.save_folders()?;
    if own.iter().any(|f| f.folder.is_some()) {
        output::line(format_args!("Agents in {} save to this one. Others:", short(here)));
        for saves in own {
            let to = match &saves.vault {
                Some(vault) => named(global, global.at(vault)).map_or_else(|_| vault.clone(), |v| v.name),
                None => "nothing".into(),
            };
            let folder = saves.folder.map_or("any other folder".into(), |f| short(Path::new(&f)));
            output::line(format_args!("  {folder} -> {to}"));
        }
    }
    let off: Vec<&str> = [Layer::Lessons, Layer::History]
        .into_iter()
        .filter(|l| !now.switches.is_on(*l))
        .map(Layer::id)
        .collect();
    if let Some(first) = off.first() {
        output::line(format_args!("`kb memory on {first}` turns {first} on for this vault."));
    }
    Ok(())
}

/// What a vault has of a part that's on.
fn held(now: &VaultMemory, layer: Layer) -> String {
    match layer {
        Layer::Lessons => {
            let mut out = now.facts.map(|n| format!("{n} saved")).unwrap_or_default();
            if now.waiting > 0 {
                out.push_str(&format!(", {} waiting for you", now.waiting));
            }
            out
        }
        Layer::History => {
            let since = now.switches.history_since;
            let since = since.map(|at| at.to_zoned(kb_core::clock::time_zone()).date());
            let since = since.map(|d| format!("on since {}", crate::history::day(d)));
            let sessions = now.sessions.map(|n| crate::history::count(n, "session"));
            sessions.into_iter().chain(since).collect::<Vec<_>>().join(", ")
        }
        Layer::Speak => String::new(),
    }
}

fn turn_on(cli: &Cli, global: &Global, vault: &Named, layer: Layer, yes: bool) -> Result<(), CliError> {
    let name = &vault.name;
    let now = global.vault_memory(&vault.location, name)?;
    if layer == Layer::Speak && !now.switches.history {
        let why = format!("speaking up needs history, which is off for {name}. `kb memory on history` turns it on.");
        return Err(Error::Refused(why).into());
    }
    // Records leave this computer: say where to, and let them decide.
    if layer == Layer::History && !now.switches.history && !yes {
        let again = "To turn it on: kb memory on history --yes";
        let why = match &now.reach {
            Reach::Here => None,
            Reach::Remote(to) => Some(format!(
                "{name} syncs to {to}.\nRecords go there too, and git keeps old copies.\nAnyone who can read it can read them.\n{again}"
            )),
            Reach::Server(url) => Some(format!(
                "{name} is on another computer, at {url}.\nRecords go there, and git keeps old copies.\nAnyone who can use that vault can read them.\n{again}"
            )),
        };
        if let Some(why) = why {
            return Err(Error::Refused(why).into());
        }
    }
    if let Location::Http { .. } = &vault.location {
        // Its computer has a switch of its own, and says so when it's off.
        let ask = match layer {
            Layer::Lessons => Command::Memory {
                command: Some(MemoryCommand::Ls {
                    state: None,
                    repo: None,
                }),
            },
            _ => Command::History(HistoryArgs {
                limit: 1,
                ..HistoryArgs::default()
            }),
        };
        let actor = crate::memory::actor(cli);
        if let Target::Http(client) = crate::run::open_at(vault.location.clone(), Some(global), false, actor)? {
            client.ask::<serde_json::Value>(ask)?;
        }
    }
    if !cli.dry_run {
        global.switch(&vault.location, layer, true)?;
    }
    if cli.json {
        output::json(&json!({ "vault": global.vault_memory(&vault.location, name)? }));
        return Ok(());
    }
    if cli.dry_run {
        output::line(format_args!("Would turn {layer} on for {name}."));
        return Ok(());
    }
    match layer {
        Layer::Lessons => {
            output::line(format_args!("Lessons are on for {name}."));
            output::line(
                "`kb remember` saves a fact and `kb recall` finds one. Agents get both from their next session.",
            );
        }
        Layer::History => {
            output::line(format_args!("History is on for {name}."));
            output::line(match &now.reach {
                Reach::Here => "Records stay in this vault, on this computer.".to_string(),
                Reach::Remote(to) => format!("Records go wherever it's pushed: {to}."),
                Reach::Server(url) => format!("Records go to {url}."),
            });
            output::line("Claude Code saves one after a session's first turn, and brings it up to date as it goes.");
            output::line("Past sessions: `kb history import` says what there is to add.");
        }
        Layer::Speak => {
            output::line(format_args!("Speak up is on for {name}."));
            output::line(
                "When your prompt picks up an earlier session, kb points the agent to it. Most often it says nothing.",
            );
        }
    }
    hint_plugin();
    Ok(())
}

/// History and speaking up go through the plugin's hooks.
fn hint_plugin() {
    if !global::settings().plugin {
        output::line("The kb plugin is off on this computer, so agents won't use it until `kb plugin on`.");
    }
}

fn turn_off(cli: &Cli, global: &Global, vault: &Named, layer: Option<Layer>) -> Result<(), CliError> {
    let name = &vault.name;
    let now = global.vault_memory(&vault.location, name)?;
    let layers = layer.map_or(Layer::ALL.to_vec(), |l| vec![l]);
    if !cli.dry_run {
        for layer in &layers {
            global.switch(&vault.location, *layer, false)?;
            // What's saved stays where it is; what's made from it goes.
            match (layer, &vault.location) {
                (Layer::Lessons, Location::Folder { root }) => memory::drop_index(root),
                (Layer::History, location) => crate::history::drop_drafts(&global::place(location)),
                _ => {}
            }
        }
    }
    if cli.json {
        output::json(&json!({ "vault": global.vault_memory(&vault.location, name)? }));
        return Ok(());
    }
    if cli.dry_run {
        let what: Vec<String> = layers.iter().map(ToString::to_string).collect();
        output::line(format_args!("Would turn {} off for {name}.", what.join(", ")));
        return Ok(());
    }
    match layer {
        None => {
            output::line(format_args!("Lessons and history are off for {name}."));
            output::line("Everything saved stays in the vault.");
        }
        Some(Layer::Lessons) => {
            let kept = now
                .facts
                .map(|n| format!(" {} there.", stays(n, "fact")))
                .unwrap_or_default();
            output::line(format_args!("Lessons are off for {name}.{kept}"));
        }
        Some(Layer::History) => {
            let kept = now
                .sessions
                .map(|n| format!(" {}.", stays(n, "record")))
                .unwrap_or_default();
            output::line(format_args!("History is off for {name}.{kept}"));
            output::line("Nothing new is saved, and agents no longer look in it.");
        }
        Some(Layer::Speak) => output::line(format_args!("Speak up is off for {name}.")),
    }
    Ok(())
}

fn stays(n: usize, what: &str) -> String {
    let verb = if n == 1 { "stays" } else { "stay" };
    format!("{} {verb}", crate::history::count(n, what))
}

/// `kb memory save-to`.
fn save_to(cli: &Cli, global: &Global, folder: Option<&Path>, vault: Option<&str>) -> Result<(), CliError> {
    if let Some(folder) = folder.filter(|f| !f.is_dir()) {
        let why = format!("there's no folder {}.", folder.display());
        return Err(Error::Invalid(why).into());
    }
    let whole = folder.map(|f| f.canonicalize().unwrap_or_else(|_| f.to_path_buf()));
    let who = whole
        .as_deref()
        .map_or("in any other folder".into(), |f| format!("in {}", short(f)));
    let Some(vault) = vault else {
        let had = cli.dry_run || global.forget_folder(folder)?;
        if cli.json {
            output::json(&json!({ "folders": global.save_folders()? }));
        } else if had {
            output::line(format_args!("Agents {who} save where kb would by itself again."));
        } else {
            output::line(format_args!("Nothing was chosen for agents {who}."));
        }
        return Ok(());
    };
    let to = if vault.eq_ignore_ascii_case("none") {
        None
    } else if global::is_url(vault) {
        Some(named(global, global.at(vault))?)
    } else {
        Some(named(global, global.get(vault)?.location)?)
    };
    if !cli.dry_run {
        global.save_to(folder, to.as_ref().map(|v| &v.location))?;
    }
    if cli.json {
        output::json(&json!({ "folders": global.save_folders()? }));
        return Ok(());
    }
    let Some(to) = to else {
        output::line(format_args!("Agents {who} now save nothing."));
        return Ok(());
    };
    output::line(format_args!("Agents {who} now save to {}.", to.name));
    let on = global.switches(&to.location)?;
    if !on.lessons && !on.history {
        output::line(format_args!(
            "Nothing is on for {name} yet: `kb --vault {name} memory on` and `kb --vault {name} memory on history` turn it on.",
            name = to.name
        ));
    }
    Ok(())
}
