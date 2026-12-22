//! How memory is set up on this computer, gathered for the app's Memory
//! sheet and `kb memory`, and changed from there.

use std::path::Path;

use super::{Global, KnownVault, Location, layers::place};
use crate::Error;
use crate::layers::{AgentMemory, Reach, SavesTo, Setup, SetupChange, VaultMemory, short_path};
use crate::memory::{Index, MEMORY_DIR, State};
use crate::sessions::SESSIONS_DIR;
use crate::skills::{self, Agent, Home, Outcome};

impl Global {
    /// Everything there is to show. Vaults whose folders are gone are left
    /// out.
    pub fn memory_setup(&self, open: Option<&Path>, home: &Home) -> Result<Setup, Error> {
        let near = home.dir.canonicalize().unwrap_or_else(|_| home.dir.clone());
        let known: Vec<KnownVault> = self.vaults()?.into_iter().filter(|v| !v.missing).collect();
        let vaults = known
            .iter()
            .map(|v| {
                let mut memory = self.vault_memory(&v.location, &v.name)?;
                if v.location.root().is_some() {
                    memory.shown = short_path(Path::new(&memory.place), &near);
                }
                Ok(memory)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let mut folders = self.save_folders()?;
        if folders.last().is_none_or(|f| f.folder.is_some()) {
            // What kb would use there: the vault set as the default.
            let vault = known.iter().find(|v| v.default).map(|v| place(&v.location));
            folders.push(SavesTo {
                folder: None,
                shown: String::new(),
                unset: vault.is_none(),
                vault,
            });
        }
        for saves in &mut folders {
            saves.shown = short_path(Path::new(&saves.shown), &near);
        }
        Ok(Setup {
            open: open.map(|root| place(&Location::Folder { root: root.into() })),
            vaults,
            folders,
            agents: agents(home),
        })
    }

    /// One vault's switches and what it holds.
    pub fn vault_memory(&self, vault: &Location, name: &str) -> Result<VaultMemory, Error> {
        let switches = self.switches(vault)?;
        let (mut facts, mut waiting, mut sessions) = (None, 0, None);
        let reach = match vault {
            Location::Http { url, .. } => Reach::Server(url.clone()),
            Location::Folder { root } => {
                if switches.lessons {
                    let all = Index::open(root)?.all()?;
                    waiting = all.iter().filter(|f| f.state == State::Suggested).count();
                    facts = Some(all.iter().filter(|f| f.state == State::Current).count());
                } else {
                    // Nothing is made in a vault whose lessons are off.
                    facts = Some(files(&root.join(MEMORY_DIR)));
                }
                sessions = Some(files(&root.join(SESSIONS_DIR)));
                crate::history::remote_of(root).map_or(Reach::Here, Reach::Remote)
            }
        };
        Ok(VaultMemory {
            name: name.to_string(),
            place: place(vault),
            shown: place(vault),
            reach,
            switches,
            facts,
            waiting,
            sessions,
        })
    }

    /// Makes a change from the Memory sheet.
    pub fn change_memory(&self, change: &SetupChange, home: &Home) -> Result<(), Error> {
        match change {
            SetupChange::Turn { vault, layer, on } => {
                self.switch(&self.at(vault), *layer, *on)?;
            }
            SetupChange::SaveTo { folder, vault } => {
                let vault = vault.as_ref().map(|v| self.at(v));
                self.save_to(folder.as_deref().map(Path::new), vault.as_ref())?;
            }
            SetupChange::Forget { folder } => {
                self.forget_folder(Some(Path::new(folder)))?;
            }
            SetupChange::Connect { agent } => {
                let agent = Agent::ALL
                    .into_iter()
                    .find(|a| a.id() == agent)
                    .ok_or_else(|| Error::Invalid(format!("kb doesn't know the agent {agent}.")))?;
                let steps =
                    skills::install_at(home, &[agent], false, false).map_err(|e| Error::Invalid(e.to_string()))?;
                // Its files are there, but it may still need its own command
                // to turn them on, and the steps say how.
                if !agents(home).iter().any(|a| a.id == agent.id() && a.connected) {
                    let notes: Vec<String> = steps.into_iter().flat_map(|s| s.notes).collect();
                    return Err(Error::Invalid(format!(
                        "{agent} isn't connected yet. {}",
                        notes.join(" ")
                    )));
                }
            }
        }
        Ok(())
    }
}

/// How many markdown files a folder has.
fn files(folder: &Path) -> usize {
    std::fs::read_dir(folder)
        .into_iter()
        .flatten()
        .flatten()
        .filter(|e| e.path().extension().is_some_and(|x| x == "md"))
        .count()
}

/// The agents set up on this computer, and whether kb is in each.
fn agents(home: &Home) -> Vec<AgentMemory> {
    let Ok(steps) = skills::status_at(&home.dir) else {
        return Vec::new();
    };
    Agent::ALL
        .into_iter()
        .filter(|a| a.is_here(&home.dir))
        .map(|agent| {
            let own: Vec<_> = steps.iter().filter(|s| s.agents.contains(&agent)).collect();
            AgentMemory {
                id: agent.id().into(),
                name: agent.to_string(),
                outdated: own.iter().any(|s| s.outcome == Outcome::Outdated),
                connected: own.iter().any(|s| {
                    s.outcome != Outcome::NotInstalled && s.notes.iter().all(|n| !n.starts_with("Not turned on"))
                }),
                records: agent == Agent::Claude,
            }
        })
        .collect()
}
