//! Which functions stand in for which: the methods that fill a trait's or an
//! interface's, or take the place of a class's own, and the one that runs
//! for a function declared several ways.

use std::collections::{HashMap, HashSet};

use crate::model::*;
use crate::resolve::{Resolver, Ty};
use crate::{Gd, Index, Lang};

/// The most methods to say stand in for one. `String()` has them all over a
/// Go checkout, and a list that long says nothing.
const MOST: usize = 24;

impl Facts {
    /// Keeps one of each function written several times over to declare the
    /// ways it can be called: the one with something in it.
    pub fn settle(&mut self) {
        let mut same: HashMap<(&[String], Sym), Vec<usize>> = HashMap::new();
        for (i, item) in self.items.iter().enumerate() {
            let def = &self.defs[item.def as usize];
            if def.kind == Kind::Function && item.of.is_empty() {
                same.entry((&item.owners, def.name)).or_default().push(i);
            }
        }
        let mut gone = HashSet::new();
        let mut runs = Vec::new();
        for all in same.into_values().filter(|all| all.len() > 1) {
            let only_said = |i: &usize| matches!(self.items[*i].word, "declaration" | "overload");
            let kept = all.iter().copied().find(|i| !only_said(i)).unwrap_or(all[0]);
            for i in all.into_iter().filter(|i| *i != kept && only_said(i)) {
                gone.insert(self.items[i].def);
                runs.push((self.items[i].def, self.items[kept].def));
            }
        }
        self.stands_for.extend(runs);
        self.items.retain(|item| !gone.contains(&item.def));
        for item in &mut self.items {
            if item.word == "overload" {
                item.word = "declaration";
            }
        }
    }
}

impl Index {
    /// What stands in for each method that others do, in the files' order.
    pub fn fills(&self) -> HashMap<Gd, Vec<Gd>> {
        let mut all: HashMap<Gd, Vec<Gd>> = HashMap::new();
        for (i, file) in self.files.iter().enumerate() {
            let at = i as u32;
            let facts = &file.facts;
            let resolver = Resolver::new(self);
            let none = Default::default();
            let mut fill = |of: &Ty, members: &HashMap<Sym, Vec<DefId>>| {
                for (&name, defs) in members {
                    let Some(&def) = defs.iter().find(|&&d| facts.defs[d as usize].kind == Kind::Function) else {
                        continue;
                    };
                    let text = facts.str(name);
                    if matches!(text, "constructor" | "__init__") {
                        continue;
                    }
                    let Some((of, _)) = resolver.member(of, text) else {
                        continue;
                    };
                    let mine = Gd { file: at, def };
                    if of != mine && self.def(of).kind == Kind::Function {
                        all.entry(self.stands_for(of)).or_default().push(self.stands_for(mine));
                    }
                }
            };
            for this in facts.impls.iter().filter(|i| i.of_trait != NONE) {
                fill(&resolver.ty(at, this.of_trait, &none), &this.members);
            }
            // A Go type's bases are the ones put in it, not ones it is.
            for this in facts.types.iter().filter(|_| file.lang != Lang::Go) {
                for &base in &this.bases {
                    fill(&resolver.ty(at, base, &none), &this.members);
                }
            }
        }
        self.fill_go(&mut all);
        all.retain(|_, by| {
            by.sort();
            by.dedup();
            by.len() <= MOST
        });
        all
    }

    /// Go's types say nothing of the interfaces they are: having the methods
    /// makes them one.
    fn fill_go(&self, all: &mut HashMap<Gd, Vec<Gd>>) {
        let go = || (0..self.files.len() as u32).filter(|&f| self.files[f as usize].lang == Lang::Go);
        let mut by_type: HashMap<Gd, HashMap<&str, Gd>> = HashMap::new();
        let mut with: HashMap<&str, HashSet<Gd>> = HashMap::new();
        for (&ty, places) in &self.impls {
            if self.files[ty.file as usize].lang != Lang::Go {
                continue;
            }
            for &(file, at) in places {
                let facts = &self.files[file as usize].facts;
                for (&name, defs) in &facts.impls[at as usize].members {
                    let name = facts.str(name);
                    by_type.entry(ty).or_default().insert(name, Gd { file, def: defs[0] });
                    with.entry(name).or_default().insert(ty);
                }
            }
        }
        for file in go() {
            let resolver = Resolver::new(self);
            let facts = &self.files[file as usize].facts;
            for this in &facts.types {
                if facts.defs[this.def as usize].kind != Kind::Interface {
                    continue;
                }
                // Its own methods, and those of the interfaces in it.
                let mut asks: HashMap<&str, Gd> = HashMap::new();
                let mut todo = vec![(file, this)];
                let mut whole = true;
                while let Some((file, this)) = todo.pop() {
                    let facts = &self.files[file as usize].facts;
                    for (&name, defs) in &this.members {
                        asks.insert(facts.str(name), Gd { file, def: defs[0] });
                    }
                    for &base in &this.bases {
                        match resolver.ty(file, base, &Default::default()) {
                            Ty::Def { d, .. } if asks.len() < 200 && todo.len() < 50 => {
                                let facts = &self.files[d.file as usize].facts;
                                match facts.defs[d.def as usize].bind {
                                    Bind::Type(id) => todo.push((d.file, &facts.types[id as usize])),
                                    _ => whole = false,
                                }
                            }
                            _ => whole = false,
                        }
                    }
                }
                let Some(rarest) = asks.keys().min_by_key(|n| with.get(*n).map_or(0, HashSet::len)) else {
                    continue;
                };
                // One that also asks for what isn't here can't be told.
                if !whole {
                    continue;
                }
                for ty in with.get(rarest).into_iter().flatten() {
                    let has = &by_type[ty];
                    let same =
                        |(name, d): (&&str, &Gd)| has.get(*name).is_some_and(|h| self.takes(*h) == self.takes(*d));
                    if asks.iter().all(same) {
                        for (name, &d) in &asks {
                            if d.file == file && facts.defs[this.def as usize].line <= self.def(d).line {
                                all.entry(d).or_default().push(has[name]);
                            }
                        }
                    }
                }
            }
        }
    }

    fn def(&self, d: Gd) -> &Def {
        &self.files[d.file as usize].facts.defs[d.def as usize]
    }

    /// How many parameters a function has.
    fn takes(&self, d: Gd) -> usize {
        match self.def(d).bind {
            Bind::Func(at) => self.files[d.file as usize].facts.fns[at as usize].params.len(),
            _ => 0,
        }
    }

    /// The function that runs for one declared several ways.
    pub fn stands_for(&self, d: Gd) -> Gd {
        let own = self.files[d.file as usize].facts.stands_for.get(&d.def);
        own.map_or(d, |&def| Gd { file: d.file, def })
    }
}
